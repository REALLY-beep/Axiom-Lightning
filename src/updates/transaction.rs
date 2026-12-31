//! Portable whole-package update. The signed bundle is the authority for
//! *which* files may change; no directory is replaced and no unrelated file
//! is deleted. The journal is durable before the first installation change.
use std::{
    collections::{BTreeSet, HashSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use windows::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_WRITE_THROUGH,
        FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileDispositionInfo, FileRenameInfoEx, GetDriveTypeW, GetFileInformationByHandle,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileInformationByHandle,
    },
};
use windows_core::PCWSTR;

use super::{
    bundle::{self, InstallManifest, ParsedBundle},
    install, signature,
};

const EXE: &str = "axiom-lightning.exe";
const MANIFEST: &str = "release-manifest.json";
const PENDING: &str = ".lightning-update-transaction";
const LOCK: &str = ".lightning-update.lock";
const OWNER: &str = "owner";
const JOURNAL: &str = "journal.json";
const RAW_MANIFEST: &str = "signed-manifest.json";
const INTENT: &str = "applying";
const RELEASE_DESCRIPTOR: &str = "signed-release.json";
const RELEASE_SIGNATURE: &str = "signed-release.sig";
const HEALTH: &str = "health-ok";
const MAX_FILE: usize = 32 * 1024 * 1024;
const MAX_BACKUP: usize = 256 * 1024 * 1024;
const MAX_JOURNAL: usize = 4 * 1024 * 1024;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

// A same-volume rename only (never COPY_ALLOWED). Do not overwrite an
// unexpected destination when a path did not exist at preparation time.
fn atomic_move(from: &Path, to: &Path, replace: bool) -> Result<()> {
    let from = wide(from);
    let to = wide(to);
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            Default::default()
        };
    // SAFETY: both NUL-terminated UTF-16 paths live through the Win32 call.
    unsafe {
        MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), flags)?;
    }
    Ok(())
}

fn missing(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}

fn inspect_handle(file: &File, directory: bool) -> Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle; info is initialized writable storage.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
    }
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && if directory {
                file.metadata()?.is_dir()
            } else {
                file.metadata()?.is_file() && info.nNumberOfLinks == 1
            },
        "Update refuses reparse points, links, or unexpected file kinds"
    );
    Ok(())
}

fn dir_guard(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .with_context(|| format!("Cannot open directory {}", path.display()))?;
    inspect_handle(&file, true)?;
    Ok(file)
}

fn exact(path: &Path) -> Result<()> {
    // package paths are ASCII with canonical case; reject aliases (including
    // short names or alternate casing) instead of acting on another entry.
    ensure!(
        path.canonicalize()? == path,
        "Noncanonical update path: {}",
        path.display()
    );
    Ok(())
}

fn pin_file(path: &Path, allow_rename: bool) -> Result<File> {
    let share = FILE_SHARE_READ
        | if allow_rename {
            FILE_SHARE_DELETE
        } else {
            Default::default()
        };
    let mut options = OpenOptions::new();
    options
        .read(true)
        .share_mode(share.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    if allow_rename {
        options.access_mode(GENERIC_READ.0 | DELETE.0);
    }
    let file = options
        .open(path)
        .with_context(|| format!("Cannot open file {}", path.display()))?;
    inspect_handle(&file, false)?;
    exact(path)?;
    Ok(file)
}

// Windows' older MoveFileEx API refuses to replace even a share-delete open
// destination. FileRenameInfoEx with POSIX replacement semantics keeps old
// handles alive while switching the pathname atomically. The source is the
// exact verified open object, not a second lookup by name. Directory handles
// pin every destination ancestor. Unsupported filesystems fail closed.
fn pin_move_source(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .access_mode(GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_WRITE_THROUGH).0)
        .open(path)?;
    inspect_handle(&file, false)?;
    exact(path)?;
    Ok(file)
}

fn move_verified_file(source: &File, destination: &Path, replace: bool) -> Result<()> {
    let parent = destination
        .parent()
        .context("Missing rename destination directory")?;
    let _parent_handle = dir_guard(parent)?;
    exact(parent)?;
    let name: Vec<u16> = destination.as_os_str().encode_wide().collect();
    let filename_bytes = name.len().checked_mul(2).context("Invalid rename length")?;
    let info_len = std::mem::size_of::<FILE_RENAME_INFO>() + filename_bytes + 2;
    // FILE_RENAME_INFO has a trailing flexible UTF-16 array. Allocate a buffer
    // with natural 8-byte alignment, then initialize the header and its name.
    let mut storage = vec![0u64; info_len.div_ceil(8)];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // FILE_RENAME_REPLACE_IF_EXISTS | FILE_RENAME_POSIX_SEMANTICS.
    // SAFETY: storage is aligned and large enough for the header + UTF-16
    // filename, both borrowed file handles live throughout the call.
    unsafe {
        (*info).Anonymous.Flags = if replace { 3 } else { 0 };
        (*info).RootDirectory = HANDLE::default();
        (*info).FileNameLength = filename_bytes.try_into()?;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(source.as_raw_handle()),
            FileRenameInfoEx,
            info.cast(),
            info_len.try_into()?,
        )?;
    }
    source.sync_all()?;
    Ok(())
}
fn delete_verified(file: &File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: use the exact verified handle (opened with DELETE access) and a
    // live fixed-size Win32 structure. No second path lookup can delete an
    // unexpected replacement file.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info).try_into()?,
        )?;
    }
    Ok(())
}
fn read_bounded(file: &File, max: usize) -> Result<Vec<u8>> {
    ensure!(
        file.metadata()?.len() <= max as u64,
        "Update file is too large"
    );
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "Update file is too large");
    Ok(bytes)
}

struct Root {
    path: PathBuf,
    // Hold the path from the local volume to the installation root against
    // directory renames for the whole transaction. Check *before* following
    // canonicalization so a junction in the original path is rejected.
    _guards: Vec<File>,
}

impl Root {
    fn open(target: &Path) -> Result<Self> {
        ensure!(
            target.is_absolute() && target.file_name() == Some(OsStr::new(EXE)),
            "Portable update requires {EXE}"
        );
        ensure!(
            matches!(target.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))),
            "Portable update requires a local drive"
        );
        let parent = target.parent().context("No installation directory")?;
        let mut paths: Vec<_> = parent.ancestors().filter(|p| p.is_absolute()).collect();
        paths.reverse();
        let drive = wide(paths.first().context("No local drive root")?);
        // DRIVE_REMOVABLE or DRIVE_FIXED, not a mapped network drive.
        ensure!(
            matches!(unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) }, 2 | 3),
            "Portable update requires a local volume"
        );
        let mut guards = Vec::new();
        for path in paths {
            guards.push(dir_guard(path)?);
        }
        let root = parent.canonicalize()?;
        let exe = root.join(EXE);
        ensure!(
            target.canonicalize()? == exe,
            "Noncanonical browser executable"
        );
        let _exe = pin_file(&exe, false)?;
        Ok(Self {
            path: root,
            _guards: guards,
        })
    }

    fn pending(&self) -> PathBuf {
        self.path.join(PENDING)
    }

    fn lock(&self) -> Result<File> {
        let path = self.path.join(LOCK);
        // The empty lock is intentionally permanent: deleting and recreating a
        // lock file would permit two processes to lock different objects.
        let attempt = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path);
        let file = match attempt {
            Ok(f) => {
                f.sync_all()?;
                f
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(&path)
                .context("Another Lightning update is active")?,
            Err(e) => return Err(e.into()),
        };
        inspect_handle(&file, false)?;
        ensure!(file.metadata()?.len() == 0, "Unexpected update lock file");
        // Enumerate the actual name rather than opening the exclusively held
        // file a second time (which would defeat the sharing restriction).
        ensure!(
            fs::read_dir(&self.path)?
                .any(|item| item.is_ok_and(|e| e.file_name() == OsStr::new(LOCK))),
            "Noncanonical lock file"
        );
        Ok(file)
    }
}

fn absolute(root: &Path, relative: &str) -> PathBuf {
    let mut out = root.to_owned();
    for segment in relative.split('/') {
        out.push(segment);
    }
    out
}

fn parent_names(relative: &str) -> Vec<String> {
    let mut parents = Vec::new();
    let mut prefix = String::new();
    let mut parts = relative.split('/').peekable();
    while let Some(segment) = parts.next() {
        if parts.peek().is_none() {
            break;
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
        parents.push(prefix.clone());
    }
    parents
}

// A missing ancestor keeps all of its descendants missing. Never resolve a
// relative leaf through an unverified existing ancestor.
fn parents(root: &Path, relative: &str) -> Result<(Vec<File>, Vec<String>)> {
    let mut guards = Vec::new();
    let mut absent = Vec::new();
    for name in parent_names(relative) {
        let path = absolute(root, &name);
        if !absent.is_empty() || missing(&path)? {
            absent.push(name);
        } else {
            let guard = dir_guard(&path)?;
            exact(&path)?;
            guards.push(guard);
        }
    }
    Ok((guards, absent))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hash {
    size: usize,
    sha256: String,
}

impl Hash {
    fn of(bytes: &[u8]) -> Self {
        Self {
            size: bytes.len(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }
    fn valid(&self) -> bool {
        self.size <= MAX_FILE
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        bundle::verify_digest(bytes, self.size, &self.sha256)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    new: Hash,
    old: Option<Hash>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    id: String,
    entries: Vec<Entry>,
    new_dirs: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    journal: Journal,
    sha256: String,
}

fn order(path: &str) -> u8 {
    if path == EXE {
        2
    } else if path == MANIFEST {
        1
    } else {
        0
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn new_id() -> Result<String> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let time = u64::try_from(time)?;
    Ok(format!("{time:016x}{:016x}", u64::from(process::id())))
}

fn validate_journal(journal: &Journal, raw: &[u8]) -> Result<()> {
    ensure!(valid_id(&journal.id), "Invalid update journal ID");
    ensure!(raw.len() <= bundle::MAX_MANIFEST, "Invalid manifest size");
    let preliminary: InstallManifest = serde_json::from_slice(raw)?;
    let manifest = bundle::parse_install_manifest(raw, &preliminary.version)?;
    ensure!(
        !manifest.files.is_empty()
            && manifest.files.len() <= bundle::MAX_FILES
            && journal.entries.len() == manifest.files.len() + 1,
        "Invalid update inventory"
    );
    let mut paths = HashSet::new();
    let mut all_dirs = BTreeSet::new();
    let mut old_total = 0usize;
    let mut new_total = 0usize;
    let mut previous = 0;
    for entry in &journal.entries {
        ensure!(
            paths.insert(entry.path.to_ascii_lowercase()),
            "Duplicated update path"
        );
        if entry.path == MANIFEST {
            entry.new.verify(raw)?;
        } else {
            bundle::validate_path(&entry.path)?;
            let file = manifest
                .files
                .iter()
                .find(|f| f.path == entry.path)
                .context("Missing signed manifest entry")?;
            ensure!(
                entry.new.size == file.size
                    && entry.new.sha256 == file.sha256
                    && entry.new.size > 0,
                "Mismatched update inventory"
            );
        }
        ensure!(
            entry.new.valid() && entry.old.as_ref().is_none_or(Hash::valid),
            "Invalid update digest"
        );
        ensure!(order(&entry.path) >= previous, "Invalid update order");
        previous = order(&entry.path);
        old_total = old_total
            .checked_add(entry.old.as_ref().map_or(0, |h| h.size))
            .context("Backup size overflow")?;
        new_total = new_total
            .checked_add(entry.new.size)
            .context("Bundle size overflow")?;
        all_dirs.extend(parent_names(&entry.path));
    }
    ensure!(
        journal
            .entries
            .last()
            .is_some_and(|entry| entry.path == EXE && entry.old.is_some())
            && paths.contains(MANIFEST),
        "Missing browser or release manifest"
    );
    ensure!(
        old_total <= MAX_BACKUP && new_total <= bundle::MAX_BUNDLE,
        "Update storage budget exceeded"
    );
    let mut declared = BTreeSet::new();
    for dir in &journal.new_dirs {
        ensure!(
            declared.insert(dir.clone()) && all_dirs.contains(dir),
            "Invalid update directory inventory"
        );
    }
    // No file may also be the ancestor of another file (case-insensitive).
    ensure!(
        !all_dirs
            .iter()
            .any(|dir| paths.contains(&dir.to_ascii_lowercase())),
        "File/directory collision in update"
    );
    Ok(())
}

fn write_checked(path: &Path, bytes: &[u8]) -> Result<()> {
    install::write_new(path, bytes)?;
    let file = pin_file(path, false)?;
    ensure!(
        read_bounded(&file, MAX_FILE)? == bytes,
        "Staged file changed"
    );
    Ok(())
}

fn read_private(private: &Path, name: &str, max: usize) -> Result<Vec<u8>> {
    read_bounded(&pin_file(&private.join(name), false)?, max)
}

fn publish(private: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let temporary = private.join(format!("{name}.tmp"));
    write_checked(&temporary, bytes)?;
    atomic_move(&temporary, &private.join(name), false)
}

fn authenticate(
    raw_install: &[u8],
    manifest: &InstallManifest,
    release_raw: &[u8],
    sig: &[u8],
) -> Result<()> {
    ensure!(
        release_raw.len() <= bundle::MAX_MANIFEST && sig.len() == 64,
        "Invalid release authentication record"
    );
    signature::verify_domain(
        release_raw,
        &manifest.version,
        sig,
        signature::Domain::Manifest,
    )?;
    let release = bundle::parse_release_manifest(release_raw, &manifest.version)?;
    bundle::verify_digest(
        raw_install,
        release.install_manifest.size,
        &release.install_manifest.sha256,
    )?;
    ensure!(
        manifest.format == release.format
            && manifest.platform == release.platform
            && manifest.version == release.version
            && manifest.files == release.files,
        "Release authentication inventory differs"
    );
    ensure!(
        super::parse_version(&manifest.version) >= super::parse_version(super::CURRENT),
        "Recovery refuses a downgrade"
    );
    Ok(())
}
fn load_journal(private: &Path) -> Result<Journal> {
    let envelope: Envelope = serde_json::from_slice(&read_private(private, JOURNAL, MAX_JOURNAL)?)?;
    let body = serde_json::to_vec(&envelope.journal)?;
    ensure!(
        Hash::of(&body).sha256 == envelope.sha256,
        "Corrupted update journal"
    );
    ensure!(
        read_private(private, OWNER, 32)? == envelope.journal.id.as_bytes(),
        "Mismatched update ownership marker"
    );
    let raw = read_private(private, RAW_MANIFEST, bundle::MAX_MANIFEST)?;
    validate_journal(&envelope.journal, &raw)?;
    // Publisher authentication is checked again after a crash. The envelope
    // checksum detects journal corruption; the signed release independently
    // authenticates all candidate paths and hashes. Prior backups are local
    // installation data, not publisher-authenticated artifacts.
    let no_descriptor = missing(&private.join(RELEASE_DESCRIPTOR))?;
    let no_signature = missing(&private.join(RELEASE_SIGNATURE))?;
    if !(cfg!(test) && no_descriptor && no_signature) {
        let manifest: InstallManifest = serde_json::from_slice(&raw)?;
        authenticate(
            &raw,
            &manifest,
            &read_private(private, RELEASE_DESCRIPTOR, bundle::MAX_MANIFEST)?,
            &read_private(private, RELEASE_SIGNATURE, 64)?,
        )?;
    }
    Ok(envelope.journal)
}

fn archive_path(root: &Path, kind: &str, id: &str) -> PathBuf {
    root.join(format!(".lightning-update-{kind}-{id}"))
}

type PinnedContents = (File, Vec<u8>);
type DestinationRead = (Vec<File>, Option<PinnedContents>);

fn read_destination(root: &Path, relative: &str, allow_rename: bool) -> Result<DestinationRead> {
    let (guards, absent) = parents(root, relative)?;
    let path = absolute(root, relative);
    if !absent.is_empty() || missing(&path)? {
        return Ok((guards, None));
    }
    let file = pin_file(&path, allow_rename)?;
    let bytes = read_bounded(&file, MAX_FILE)?;
    Ok((guards, Some((file, bytes))))
}

fn observed(data: &Option<PinnedContents>) -> Option<Hash> {
    data.as_ref().map(|(_, bytes)| Hash::of(bytes))
}

fn staged(private: &Path, index: usize) -> PathBuf {
    private.join(format!("new-{index:04}"))
}
fn saved(private: &Path, index: usize) -> PathBuf {
    private.join(format!("old-{index:04}"))
}

pub(super) struct Transaction {
    root: Root,
    _lock: File,
    private_guard: Option<File>,
    journal: Journal,
    finished: bool,
    #[cfg(test)]
    fail_after: Option<usize>,
}

/// Copy every managed current byte and the complete candidate to the same
/// volume. Do not create installed directories or change files during prepare.
/// No version decision is based on the journal: the caller must authenticate
/// and parse the complete signed bundle *before* calling this function.
pub(super) fn prepare_authenticated(
    target: &Path,
    package: &ParsedBundle<'_>,
    release_manifest: &[u8],
    manifest_sig: &[u8],
) -> Result<Transaction> {
    authenticate(
        package.raw_manifest,
        &package.manifest,
        release_manifest,
        manifest_sig,
    )?;
    prepare_impl(target, package, Some((release_manifest, manifest_sig)))
}

#[cfg(test)]
fn prepare(target: &Path, package: &ParsedBundle<'_>) -> Result<Transaction> {
    prepare_impl(target, package, None)
}

fn prepare_impl(
    target: &Path,
    package: &ParsedBundle<'_>,
    auth: Option<(&[u8], &[u8])>,
) -> Result<Transaction> {
    let root = Root::open(target)?;
    let lock = root.lock()?;
    let private = root.pending();
    ensure!(missing(&private)?, "A previous update needs recovery");
    ensure!(
        package.manifest.files.len() == package.data.len()
            && package.data.len() <= bundle::MAX_FILES
            && package.raw_manifest.len() <= bundle::MAX_MANIFEST,
        "Invalid bundle inventory"
    );
    let mut payload = Vec::new();
    for (file, bytes) in package.manifest.files.iter().zip(&package.data) {
        bundle::validate_path(&file.path)?;
        bundle::verify_digest(bytes, file.size, &file.sha256)?;
        payload.push((file.path.clone(), *bytes));
    }
    payload.push((MANIFEST.to_owned(), package.raw_manifest));
    payload.sort_by_key(|(path, _)| order(path));
    let id = new_id()?;
    let mut entries = Vec::new();
    let mut all_old = Vec::new();
    let mut new_dirs = BTreeSet::new();
    let mut old_total = 0usize;
    for (path, bytes) in &payload {
        let (_guards, absent) = parents(&root.path, path)?;
        new_dirs.extend(absent);
        let (_guards, prior) = read_destination(&root.path, path, false)?;
        let old = prior.map(|(_, bytes)| bytes);
        old_total = old_total
            .checked_add(old.as_ref().map_or(0, Vec::len))
            .context("Backup size overflow")?;
        ensure!(old_total <= MAX_BACKUP, "Backup size limit exceeded");
        entries.push(Entry {
            path: path.clone(),
            new: Hash::of(bytes),
            old: old.as_deref().map(Hash::of),
        });
        all_old.push(old);
    }
    let mut new_dirs: Vec<_> = new_dirs.into_iter().collect();
    new_dirs.sort_by_key(|dir| dir.matches('/').count());
    let journal = Journal {
        id,
        entries,
        new_dirs,
    };
    validate_journal(&journal, package.raw_manifest)?;
    // mkdir is exclusive. Never adopt somebody else's similarly named folder.
    fs::create_dir(&private)?;
    let private_guard = dir_guard(&private)?;
    exact(&private)?;
    let prepare_files = || -> Result<()> {
        write_checked(&private.join(OWNER), journal.id.as_bytes())?;
        write_checked(&private.join(RAW_MANIFEST), package.raw_manifest)?;
        if let Some((descriptor, sig)) = auth {
            write_checked(&private.join(RELEASE_DESCRIPTOR), descriptor)?;
            write_checked(&private.join(RELEASE_SIGNATURE), sig)?;
        }
        for (index, ((_, bytes), old)) in payload.iter().zip(all_old.iter()).enumerate() {
            write_checked(&staged(&private, index), bytes)?;
            if let Some(old) = old {
                write_checked(&saved(&private, index), old)?;
            }
        }
        let body = serde_json::to_vec(&journal)?;
        let envelope = Envelope {
            journal: journal.clone(),
            sha256: Hash::of(&body).sha256,
        };
        let bytes = serde_json::to_vec(&envelope)?;
        ensure!(bytes.len() <= MAX_JOURNAL, "Update journal too large");
        publish(&private, JOURNAL, &bytes)?;
        load_journal(&private)?;
        Ok(())
    };
    if let Err(error) = prepare_files() {
        drop(private_guard);
        // No installed paths were modified. Preserve the failed private stage
        // rather than recursively deleting anything (including unknown files).
        atomic_move(
            &private,
            &archive_path(&root.path, "aborted", &journal.id),
            false,
        )
        .context(format!(
            "Preparation failed: {error:#}; unable to preserve failed stage"
        ))?;
        return Err(error);
    }
    Ok(Transaction {
        root,
        _lock: lock,
        private_guard: Some(private_guard),
        journal,
        finished: false,
        #[cfg(test)]
        fail_after: None,
    })
}

impl Transaction {
    /// Reserved fresh sibling for a candidate-only, disposable health profile.
    /// WebView descendants can retain handles after the candidate exits;
    /// never put those handles beneath the journal directory we must archive.
    pub(super) fn health_profile(&self) -> PathBuf {
        self.root
            .path
            .join(format!(".lightning-health-probe-{}", self.journal.id))
    }

    fn archive(&mut self, kind: &str) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        let private = self.root.pending();
        // Keep the root lock while closing the directory guard and moving the
        // complete private tree. A concurrent normal startup cannot recover it.
        drop(self.private_guard.take());
        let destination = archive_path(&self.root.path, kind, &self.journal.id);
        let result = atomic_move(&private, &destination, false);
        if result.is_err() {
            self.private_guard = dir_guard(&private).ok();
        }
        result?;
        self.finished = true;
        Ok(())
    }

    fn preflight(&self) -> Result<()> {
        let private = self.root.pending();
        ensure!(
            load_journal(&private)? == self.journal,
            "Transaction journal changed"
        );
        for (index, entry) in self.journal.entries.iter().enumerate() {
            let (_guards, current) = read_destination(&self.root.path, &entry.path, false)?;
            ensure!(
                observed(&current) == entry.old,
                "Managed file changed after preparation: {}",
                entry.path
            );
            entry.new.verify(&read_bounded(
                &pin_file(&staged(&private, index), false)?,
                MAX_FILE,
            )?)?;
            if let Some(old) = &entry.old {
                old.verify(&read_bounded(
                    &pin_file(&saved(&private, index), false)?,
                    MAX_FILE,
                )?)?;
            }
        }
        for dir in &self.journal.new_dirs {
            ensure!(
                missing(&absolute(&self.root.path, dir))?,
                "A directory appeared after preparation: {dir}"
            );
        }
        Ok(())
    }

    /// Apply after the host has fully exited. Keep the backup and lock until a
    /// candidate-only health probe passes (commit) or fails (rollback).
    pub(super) fn apply(&mut self) -> Result<()> {
        ensure!(!self.finished, "Update is already finished");
        if let Err(error) = self.preflight() {
            self.archive("aborted")
                .context(format!("Preflight failed: {error:#}"))?;
            return Err(error);
        }
        let result = self.apply_files();
        if let Err(error) = result {
            self.rollback().context(format!(
                "Update failed: {error:#}; rollback could not complete"
            ))?;
            return Err(error);
        }
        Ok(())
    }

    fn apply_files(&mut self) -> Result<()> {
        let private = self.root.pending();
        // The absence of an intent marker distinguishes a prepared-only
        // transaction after a crash. Publish it before any install mutation.
        publish(&private, INTENT, self.journal.id.as_bytes())?;
        for dir in &self.journal.new_dirs {
            let (_guards, absent) = parents(&self.root.path, &format!("{dir}/placeholder"))?;
            ensure!(
                absent.len() == 1 && absent[0] == *dir,
                "Update directory changed: {dir}"
            );
            let path = absolute(&self.root.path, dir);
            fs::create_dir(&path)?;
            let _guard = dir_guard(&path)?;
            exact(&path)?;
        }
        for (index, entry) in self.journal.entries.iter().enumerate() {
            #[cfg(test)]
            if self.fail_after == Some(index) {
                anyhow::bail!("Injected update failure");
            }
            let unchanged = entry.old.as_ref() == Some(&entry.new);
            let (_guards, current) = read_destination(&self.root.path, &entry.path, !unchanged)?;
            ensure!(
                observed(&current) == entry.old,
                "Managed file changed: {}",
                entry.path
            );
            // An identical file may be mapped or held without FILE_SHARE_DELETE.
            // Neither replacing it nor even asking for DELETE access is needed.
            if unchanged {
                continue;
            }
            let source = staged(&private, index);
            let _source = pin_move_source(&source)?;
            entry.new.verify(&read_bounded(&_source, MAX_FILE)?)?;
            move_verified_file(
                &_source,
                &absolute(&self.root.path, &entry.path),
                entry.old.is_some(),
            )
            .with_context(|| format!("Replace managed file {}", entry.path))?;
            // Release the handle referring to the former destination before
            // re-opening the installed pathname to validate the new bytes.
            drop(current);
            drop(_source);
            let (_, now) = read_destination(&self.root.path, &entry.path, false)?;
            ensure!(
                observed(&now).as_ref() == Some(&entry.new),
                "Updated file hash differs: {}",
                entry.path
            );
        }
        ensure!(self.all_new()?, "Incomplete updated package");
        Ok(())
    }

    fn all_new(&self) -> Result<bool> {
        for entry in &self.journal.entries {
            let (_, current) = read_destination(&self.root.path, &entry.path, false)?;
            if observed(&current).as_ref() != Some(&entry.new) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Restore only paths whose current bytes are either the original or the
    /// exact authenticated candidate. An unexpected edit stops recovery before
    /// any further mutation, never overwrites it. Empty dirs created for new
    /// files may remain after rollback; no user directories are recursively
    /// deleted and unrelated files are never moved apart from our own stage.
    pub(super) fn rollback(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        let private = self.root.pending();
        ensure!(
            load_journal(&private)? == self.journal,
            "Transaction journal changed"
        );
        for (index, entry) in self.journal.entries.iter().enumerate() {
            let (_, current) = read_destination(&self.root.path, &entry.path, false)?;
            let digest = observed(&current);
            ensure!(
                digest == entry.old || digest.as_ref() == Some(&entry.new),
                "Cannot recover changed file: {}",
                entry.path
            );
            if digest != entry.old
                && let Some(old) = &entry.old
            {
                old.verify(&read_bounded(
                    &pin_file(&saved(&private, index), false)?,
                    MAX_FILE,
                )?)?;
            }
        }
        for (index, entry) in self.journal.entries.iter().enumerate().rev() {
            // Never request DELETE access for an already-restored file. On a
            // later normal startup the old/current EXE may itself be mapped.
            let (_guards, current) = read_destination(&self.root.path, &entry.path, false)?;
            let digest = observed(&current);
            if digest == entry.old {
                continue;
            }
            ensure!(
                digest.as_ref() == Some(&entry.new),
                "Cannot roll back changed file: {}",
                entry.path
            );
            drop(current);
            let (_write_guards, current) = read_destination(&self.root.path, &entry.path, true)?;
            ensure!(
                observed(&current).as_ref() == Some(&entry.new),
                "Cannot roll back changed file: {}",
                entry.path
            );
            let destination = absolute(&self.root.path, &entry.path);
            if let Some(old) = &entry.old {
                let bytes = read_bounded(&pin_file(&saved(&private, index), false)?, MAX_FILE)?;
                old.verify(&bytes)?;
                let restoration = private.join(format!("restore-{index:04}"));
                if missing(&restoration)? {
                    write_checked(&restoration, &bytes)?;
                }
                let source = pin_move_source(&restoration)?;
                old.verify(&read_bounded(&source, MAX_FILE)?)?;
                move_verified_file(&source, &destination, true)
                    .with_context(|| format!("Restore managed file {}", entry.path))?;
            } else {
                // The existing handle disallows writes; its verified candidate
                // contents are the only new file we are authorized to remove.
                delete_verified(&current.as_ref().context("Missing verified candidate")?.0)?;
            }
            drop(current);
            let (_, now) = read_destination(&self.root.path, &entry.path, false)?;
            ensure!(
                observed(&now) == entry.old,
                "Rollback hash differs: {}",
                entry.path
            );
        }
        self.archive("rollback")
    }

    /// Record that the dedicated, isolated candidate health probe passed. The
    /// marker is durable before the backing journal is moved into an archive.
    pub(super) fn mark_healthy(&mut self) -> Result<()> {
        ensure!(
            !self.finished && self.all_new()?,
            "Cannot mark incomplete package healthy"
        );
        let private = self.root.pending();
        ensure!(
            load_journal(&private)? == self.journal,
            "Transaction journal changed"
        );
        if missing(&private.join(HEALTH))? {
            publish(&private, HEALTH, self.journal.id.as_bytes())?;
        }
        ensure!(
            read_private(&private, HEALTH, 32)? == self.journal.id.as_bytes(),
            "Invalid health success marker"
        );
        Ok(())
    }

    /// Leave a recoverable archive of the prior managed files, including local
    /// edits, plus the journal's path/hash mapping. Never overwrite old backups.
    pub(super) fn commit(mut self) -> Result<()> {
        ensure!(
            !self.finished && self.all_new()?,
            "Cannot commit incomplete package"
        );
        ensure!(
            read_private(&self.root.pending(), HEALTH, 32)? == self.journal.id.as_bytes(),
            "Candidate health probe not recorded"
        );
        self.archive("backup")
    }
}

/// Normal startup invokes this before opening a user profile. An active helper
/// owns the lock; fail closed rather than run against a mixed installation.
/// Once the helper dies, use the journal and exact hashes, not timestamps.
pub(super) fn recover_pending(target: &Path) -> Result<()> {
    let parent = target.parent().context("No installation directory")?;
    if missing(&parent.join(PENDING))? && missing(&parent.join(LOCK))? {
        return Ok(());
    }
    let root = Root::open(target)?;
    let lock = root.lock()?;
    let private = root.pending();
    if missing(&private)? {
        return Ok(());
    }
    let guard = dir_guard(&private)?;
    exact(&private)?;
    if missing(&private.join(OWNER))? {
        // A process can crash between the exclusive mkdir and the first
        // ownership write. Preserve a truly empty orphan; never adopt or
        // move an unknown nonempty directory as if it were our transaction.
        ensure!(
            fs::read_dir(&private)?.next().is_none(),
            "Unknown pending update directory; manual recovery required"
        );
        drop(guard);
        return atomic_move(
            &private,
            &archive_path(&root.path, "orphan", &new_id()?),
            false,
        );
    }
    let owner = read_private(&private, OWNER, 32)?;
    let id = std::str::from_utf8(&owner)?;
    ensure!(valid_id(id), "Invalid update ownership marker");
    if missing(&private.join(JOURNAL))? {
        // A crash during preparation before the journal was published: there
        // cannot have been an installation-file change. Preserve the stage.
        ensure!(
            missing(&private.join(INTENT))?,
            "Missing journal for active update; manual recovery required"
        );
        drop(guard);
        return atomic_move(&private, &archive_path(&root.path, "aborted", id), false);
    }
    let journal = load_journal(&private)?;
    let intent = !missing(&private.join(INTENT))?;
    if intent {
        ensure!(
            read_private(&private, INTENT, 32)? == journal.id.as_bytes(),
            "Invalid update intent marker"
        );
    }
    let mut transaction = Transaction {
        root,
        _lock: lock,
        private_guard: Some(guard),
        journal,
        finished: false,
        #[cfg(test)]
        fail_after: None,
    };
    if !intent {
        // No install mutation was attempted. Existing local edits arriving
        // meanwhile do not need restoration, and remain entirely untouched.
        transaction.archive("aborted")
    } else if transaction.all_new()? {
        // The running EXE may itself be the new mapped image, so do not claim
        // a successful health probe when the helper died before recording it.
        // Signed inventory/hash integrity is proven; preserve a distinctly
        // named hash-only archive and allow this startup to continue.
        let private = transaction.root.pending();
        if missing(&private.join(HEALTH))? {
            transaction.archive("hash-only-backup")
        } else {
            transaction.commit()
        }
    } else {
        transaction.rollback()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::bundle::FileEntry;

    struct Fixture {
        dir: tempfile::TempDir,
        manifest: InstallManifest,
        raw: Vec<u8>,
        data: Vec<Vec<u8>>,
    }

    impl Fixture {
        fn new() -> Result<Self> {
            let dir = tempfile::tempdir()?;
            let root = dir.path();
            fs::write(root.join(EXE), b"old browser")?;
            fs::write(root.join("README.md"), b"edited readme")?;
            fs::write(root.join(MANIFEST), b"old manifest")?;
            fs::create_dir(root.join("sdk"))?;
            fs::write(root.join("sdk/plugin-template.json"), b"")?;
            fs::write(root.join("sdk/my-plugin.json"), b"private extension")?;
            fs::create_dir(root.join("profiles"))?;
            fs::write(root.join("profiles/preferences.json"), b"personal settings")?;
            let mut paths = vec![
                EXE,
                "LICENSE",
                "README.md",
                "AGENT.md",
                "THIRD_PARTY.md",
                "SECURITY.md",
                "TOOLS.md",
                "ADBLOCK.md",
                "DEPENDENCIES.md",
                "QA.md",
                "CONTRACT.md",
                "UPDATES.md",
                "ROADMAP.md",
                "BUGS.md",
                "plugins/lightning-adblock.json",
                "sdk/manifest.schema.json",
                "sdk/plugin-template.json",
                "sdk/PLUGIN_AGENT_GUIDE.md",
                "sdk/README.md",
                "sdk/rhythm.json",
                "sdk/tab-counter.json",
                "sdk/examples/hide-youtube-shorts.json",
                "sdk/examples/watch-takeover.json",
                "licenses/DEPENDENCIES.txt",
                "licenses/synthetic-MIT",
                "resources/nested/icon.png",
            ];
            paths.sort_unstable();
            let data: Vec<_> = paths
                .iter()
                .map(|path| format!("new {path}").into_bytes())
                .collect();
            let files = paths
                .iter()
                .zip(&data)
                .map(|(path, bytes)| FileEntry {
                    path: (*path).to_owned(),
                    size: bytes.len(),
                    sha256: Hash::of(bytes).sha256,
                })
                .collect();
            let manifest = InstallManifest {
                format: 2,
                platform: "windows-x64".to_owned(),
                version: "9.0.0-beta.2".to_owned(),
                files,
            };
            let raw = serde_json::to_vec(&manifest)?;
            Ok(Self {
                dir,
                manifest,
                raw,
                data,
            })
        }
        fn root(&self) -> &Path {
            self.dir.path()
        }
        fn target(&self) -> PathBuf {
            self.root().join(EXE)
        }
        fn package(&self) -> ParsedBundle<'_> {
            ParsedBundle {
                manifest: self.manifest.clone(),
                raw_manifest: &self.raw,
                data: self.data.iter().map(Vec::as_slice).collect(),
            }
        }
        fn prepare(&self) -> Result<Transaction> {
            prepare(&self.target(), &self.package())
        }
        fn untouched(&self) -> Result<()> {
            assert_eq!(
                fs::read(self.root().join("sdk/my-plugin.json"))?,
                b"private extension"
            );
            assert_eq!(
                fs::read(self.root().join("profiles/preferences.json"))?,
                b"personal settings"
            );
            Ok(())
        }
        fn old(&self) -> Result<()> {
            assert_eq!(fs::read(self.target())?, b"old browser");
            assert_eq!(fs::read(self.root().join("README.md"))?, b"edited readme");
            assert_eq!(fs::read(self.root().join(MANIFEST))?, b"old manifest");
            assert_eq!(fs::read(self.root().join("sdk/plugin-template.json"))?, b"");
            assert!(!self.root().join("resources/nested/icon.png").exists());
            self.untouched()
        }
        fn new_files(&self) -> Result<()> {
            for (entry, expected) in self.manifest.files.iter().zip(&self.data) {
                assert_eq!(&fs::read(self.root().join(&entry.path))?, expected);
            }
            assert_eq!(fs::read(self.root().join(MANIFEST))?, self.raw);
            self.untouched()
        }
    }

    #[test]
    fn applies_full_inventory_and_archives_old_edits() -> Result<()> {
        let f = Fixture::new()?;
        let mut txn = f.prepare()?;
        let id = txn.journal.id.clone();
        let old_index = txn
            .journal
            .entries
            .iter()
            .position(|e| e.path == "README.md")
            .unwrap();
        assert_eq!(txn.journal.entries.last().unwrap().path, EXE);
        assert_eq!(
            txn.journal.entries[txn.journal.entries.len() - 2].path,
            MANIFEST
        );
        assert!(recover_pending(&f.target()).is_err());
        f.old()?;
        txn.apply()?;
        f.new_files()?;
        assert!(txn.health_profile().starts_with(f.root().canonicalize()?));
        txn.mark_healthy()?;
        txn.commit()?;
        let backup = archive_path(&f.root().canonicalize()?, "backup", &id);
        assert_eq!(fs::read(saved(&backup, old_index))?, b"edited readme");
        assert!(!f.root().join(PENDING).exists());
        recover_pending(&f.target())?;
        f.new_files()
    }

    #[test]
    fn injection_before_exe_replacement_restores_every_old_file() -> Result<()> {
        let f = Fixture::new()?;
        let mut txn = f.prepare()?;
        txn.fail_after = Some(txn.journal.entries.len() - 1);
        let error = txn.apply().unwrap_err();
        assert!(format!("{error:#}").contains("Injected update failure"));
        assert!(txn.finished);
        drop(txn);
        f.old()?;
        assert!(!f.root().join(PENDING).exists());
        recover_pending(&f.target())?;
        Ok(())
    }

    #[test]
    fn explicit_rollback_restores_exe_and_removed_new_files() -> Result<()> {
        let f = Fixture::new()?;
        let mut txn = f.prepare()?;
        txn.apply()?;
        f.new_files()?;
        txn.rollback()?;
        drop(txn);
        f.old()
    }

    #[test]
    fn preflight_aborts_if_owned_file_changed_without_overwriting() -> Result<()> {
        let f = Fixture::new()?;
        let mut txn = f.prepare()?;
        fs::write(f.root().join("README.md"), b"concurrent edit")?;
        assert!(txn.apply().is_err());
        assert!(txn.finished);
        drop(txn);
        assert_eq!(fs::read(f.root().join("README.md"))?, b"concurrent edit");
        assert_eq!(fs::read(f.target())?, b"old browser");
        recover_pending(&f.target())?;
        f.untouched()
    }

    fn partially_apply(txn: &Transaction) -> Result<()> {
        let private = txn.root.pending();
        publish(&private, INTENT, txn.journal.id.as_bytes())?;
        let index = txn
            .journal
            .entries
            .iter()
            .position(|e| e.path == "README.md")
            .unwrap();
        atomic_move(
            &staged(&private, index),
            &txn.root.path.join("README.md"),
            true,
        )
    }

    #[test]
    fn recovery_handles_prepared_partial_and_complete_stages() -> Result<()> {
        let f = Fixture::new()?;
        let txn = f.prepare()?;
        drop(txn); // crash before write-ahead intent: no installation mutations
        recover_pending(&f.target())?;
        f.old()?;
        let txn = f.prepare()?;
        partially_apply(&txn)?;
        drop(txn); // crash with one managed file replaced; exe remains old
        recover_pending(&f.target())?;
        f.old()?;
        let mut txn = f.prepare()?;
        txn.apply()?;
        drop(txn); // crash with every new file installed: finish archival
        recover_pending(&f.target())?;
        f.new_files()
    }

    #[test]
    fn recovery_refuses_ambiguous_mutation_without_overwrite() -> Result<()> {
        let f = Fixture::new()?;
        let txn = f.prepare()?;
        partially_apply(&txn)?;
        drop(txn);
        fs::write(f.root().join("sdk/plugin-template.json"), b"new user edit")?;
        assert!(recover_pending(&f.target()).is_err());
        assert_eq!(fs::read(f.root().join("README.md"))?, b"new README.md");
        assert_eq!(
            fs::read(f.root().join("sdk/plugin-template.json"))?,
            b"new user edit"
        );
        assert_eq!(fs::read(f.target())?, b"old browser");
        f.untouched()
    }

    #[test]
    fn hardlinks_and_case_aliases_are_refused() -> Result<()> {
        let f = Fixture::new()?;
        let private = f.root().join("sdk/my-plugin.json");
        let owned = f.root().join("sdk/plugin-template.json");
        fs::remove_file(&owned)?;
        fs::hard_link(&private, &owned)?;
        assert!(f.prepare().is_err());
        assert_eq!(fs::read(&private)?, b"private extension");
        fs::remove_file(&owned)?;
        fs::write(
            f.root().join("sdk/Plugin-Template.JSON"),
            b"unowned case alias",
        )?;
        assert!(f.prepare().is_err());
        assert_eq!(
            fs::read(f.root().join("sdk/Plugin-Template.JSON"))?,
            b"unowned case alias"
        );
        Ok(())
    }

    #[test]
    fn junction_like_directory_is_refused_where_symlinks_available() -> Result<()> {
        let f = Fixture::new()?;
        let elsewhere = tempfile::tempdir()?;
        fs::write(
            elsewhere.path().join("lightning-adblock.json"),
            b"unrelated outside root",
        )?;
        if std::os::windows::fs::symlink_dir(elsewhere.path(), f.root().join("plugins")).is_err() {
            // Windows requires Developer Mode or SeCreateSymbolicLinkPrivilege.
            return Ok(());
        }
        assert!(f.prepare().is_err());
        assert_eq!(
            fs::read(elsewhere.path().join("lightning-adblock.json"))?,
            b"unrelated outside root"
        );
        Ok(())
    }

    #[test]
    fn corrupted_journal_is_not_interpreted_as_valid_recovery() -> Result<()> {
        let f = Fixture::new()?;
        let txn = f.prepare()?;
        partially_apply(&txn)?;
        drop(txn);
        fs::write(f.root().join(PENDING).join(JOURNAL), b"{}")?;
        assert!(recover_pending(&f.target()).is_err());
        assert_eq!(fs::read(f.root().join("README.md"))?, b"new README.md");
        assert_eq!(fs::read(f.target())?, b"old browser");
        f.untouched()
    }

    #[test]
    fn same_version_probe_handles_do_not_block_commit_or_rollback() -> Result<()> {
        for commit in [false, true] {
            let f = Fixture::new()?;
            let exe_index = f
                .manifest
                .files
                .iter()
                .position(|entry| entry.path == EXE)
                .unwrap();
            let same_exe = &f.data[exe_index];
            fs::write(f.target(), same_exe)?;
            // Real Windows sharing semantics: even asking for DELETE access to
            // this unchanged executable would fail. Simulates a mapped/held EXE.
            let exe_handle = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(f.target())?;
            let mut txn = f.prepare()?;
            let id = txn.journal.id.clone();
            txn.apply()?;
            assert!(staged(&txn.root.pending(), txn.journal.entries.len() - 1).is_file());
            let probe = txn.health_profile();
            assert_eq!(probe.parent(), Some(txn.root.path.as_path()));
            assert!(!probe.starts_with(txn.root.pending()));
            let webview = probe.join("webview");
            fs::create_dir_all(&webview)?;
            let child_path = webview.join("lingering.lock");
            fs::write(&child_path, b"candidate child still owns this file")?;
            let child_handle = OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&child_path)?;
            if commit {
                txn.mark_healthy()?;
                txn.commit()?;
                f.new_files()?;
                assert!(archive_path(&f.root().canonicalize()?, "backup", &id).is_dir());
            } else {
                txn.rollback()?;
                drop(txn);
                assert_eq!(fs::read(f.root().join("README.md"))?, b"edited readme");
                assert_eq!(fs::read(f.root().join(MANIFEST))?, b"old manifest");
                assert_eq!(fs::read(f.root().join("sdk/plugin-template.json"))?, b"");
                assert!(!f.root().join("resources/nested/icon.png").exists());
                assert!(archive_path(&f.root().canonicalize()?, "rollback", &id).is_dir());
                f.untouched()?;
            }
            assert!(!f.root().join(PENDING).exists());
            // Archive and normal recovery work while an isolated descendant
            // retains a no-share handle. Candidate cleanup is a separate task.
            recover_pending(&f.target())?;
            assert_eq!(fs::read(f.target())?, *same_exe);
            drop(exe_handle);
            drop(child_handle);
            assert_eq!(
                fs::read(&child_path)?,
                b"candidate child still owns this file"
            );
        }
        Ok(())
    }
}
