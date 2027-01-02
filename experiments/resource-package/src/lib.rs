//! Unintegrated prototype for local CSS resource packages.
//! Validation returns owned bytes. It never executes CSS or decodes images.
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_MANIFEST: usize = 16 * 1024;
const MAX_CSS: usize = 32 * 1024;
const MAX_ASSET: usize = 512 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
const MAX_ASSETS: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: u32,
    stylesheet: FileSpec,
    assets: Vec<AssetSpec>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSpec {
    path: String,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetSpec {
    id: String,
    path: String,
    sha256: String,
    media_type: String,
}

pub struct Package {
    pub stylesheet: String,
    pub assets: BTreeMap<String, Asset>,
}
pub struct Asset {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

fn relative_path(s: &str) -> Result<PathBuf, String> {
    if s.is_empty() || s.len() > 160 || !s.is_ascii() {
        return Err("Invalid package path".into());
    }
    let mut path = PathBuf::new();
    for part in s.split('/') {
        if part.is_empty()
            || part.len() > 64
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("Invalid package path".into());
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let numbered = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered {
            return Err("Reserved Windows filename".into());
        }
        path.push(part);
    }
    Ok(path)
}

fn valid_id(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(windows)]
mod handles {
    use std::{
        ffi::c_void,
        fs::{File, OpenOptions},
        io,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Path, PathBuf},
    };
    #[repr(C)]
    #[derive(Default)]
    struct FileInfo {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            handle: *mut c_void,
            path: *mut u16,
            size: u32,
            flags: u32,
        ) -> u32;
        fn GetFileInformationByHandle(handle: *mut c_void, info: *mut FileInfo) -> i32;
    }
    pub fn open(path: &Path, directory: bool) -> Result<(File, PathBuf), String> {
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const REPARSE: u32 = 0x400;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_REPARSE_POINT | if directory { BACKUP_SEMANTICS } else { 0 })
            .open(path)
            .map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if meta.file_attributes() & REPARSE != 0
            || meta.is_dir() != directory
            || (!directory && !meta.is_file())
        {
            return Err("Reparse point or unexpected file type".into());
        }
        let mut info = FileInfo::default();
        // SAFETY: file owns a live handle and info points to a correctly sized structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        if !directory && info.links != 1 {
            return Err("Hardlinked package files are not allowed".into());
        }
        let mut buffer = vec![0u16; 32768];
        // SAFETY: buffer is writable for the supplied number of UTF-16 code units.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                0,
            )
        } as usize;
        if n == 0 || n >= buffer.len() {
            return Err("Cannot resolve opened package handle".into());
        }
        let path =
            PathBuf::from(String::from_utf16(&buffer[..n]).map_err(|_| "Invalid Windows path")?);
        Ok((file, path))
    }
}

#[cfg(target_os = "linux")]
mod handles {
    use std::{
        fs::File,
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::{Path, PathBuf},
    };
    pub fn open(path: &Path, directory: bool) -> Result<(File, PathBuf), String> {
        let before = path.symlink_metadata().map_err(|e| e.to_string())?;
        if before.file_type().is_symlink() {
            return Err("Symlink rejected".into());
        }
        let file = File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if before.dev() != meta.dev()
            || before.ino() != meta.ino()
            || meta.is_dir() != directory
            || (!directory && (!meta.is_file() || meta.nlink() != 1))
        {
            return Err("Unexpected file identity".into());
        }
        let resolved = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .map_err(|e| e.to_string())?;
        Ok((file, resolved))
    }
}
#[cfg(not(any(windows, target_os = "linux")))]
mod handles {
    use std::{
        fs::File,
        path::{Path, PathBuf},
    };
    pub fn open(_: &Path, _: bool) -> Result<(File, PathBuf), String> {
        Err("Secure handle validation is unavailable on this platform".into())
    }
}

struct Root {
    _handle: File,
    final_path: PathBuf,
    path: PathBuf,
}
impl Root {
    fn open(path: &Path) -> Result<Self, String> {
        let (handle, final_path) = handles::open(path, true)?;
        Ok(Self {
            _handle: handle,
            final_path,
            path: path.to_owned(),
        })
    }
    fn read(&self, name: &str, max: usize) -> Result<Vec<u8>, String> {
        let relative = relative_path(name)?;
        // Reject intermediate reparse points as well. The opened handle's final
        // path below is checked independently to catch directory swaps.
        let mut parent = self.path.clone();
        if let Some(dir) = relative.parent() {
            for part in dir.components() {
                parent.push(part.as_os_str());
                let _ = handles::open(&parent, true)?;
            }
        }
        let (file, resolved) = handles::open(&self.path.join(relative), false)?;
        if !resolved.starts_with(&self.final_path) || resolved == self.final_path {
            return Err("File is outside package root".into());
        }
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if meta.len() > max as u64 {
            return Err("Package file too large".into());
        }
        let mut bytes = Vec::new();
        file.take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > max {
            return Err("Package file too large".into());
        }
        Ok(bytes)
    }
}
fn verify(bytes: &[u8], expected: &str) -> Result<(), String> {
    if !valid_hash(expected) || format!("{:x}", Sha256::digest(bytes)) != expected {
        return Err("SHA-256 mismatch".into());
    }
    Ok(())
}
fn image_type(bytes: &[u8], media: &str, path: &str) -> bool {
    match media {
        "image/png" => {
            path.to_ascii_lowercase().ends_with(".png") && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        }
        "image/jpeg" => {
            (path.to_ascii_lowercase().ends_with(".jpg")
                || path.to_ascii_lowercase().ends_with(".jpeg"))
                && bytes.starts_with(&[0xff, 0xd8, 0xff])
                && bytes.ends_with(&[0xff, 0xd9])
        }
        "image/webp" => {
            path.to_ascii_lowercase().ends_with(".webp")
                && bytes.len() >= 12
                && &bytes[..4] == b"RIFF"
                && &bytes[8..12] == b"WEBP"
                && (u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize).checked_add(8)
                    == Some(bytes.len())
        }
        _ => false,
    }
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    // Parse the original bytes first: a Value alone would collapse duplicate keys.
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|_| "Invalid package manifest")?;
    if manifest.format_version != 1 || manifest.assets.len() > MAX_ASSETS {
        return Err("Unsupported package format or asset count".into());
    }
    // Derived struct deserializers also accept positional arrays. Format 1
    // requires named fields for the root, stylesheet and every asset.
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid package manifest")?;
    if !raw.is_object()
        || !raw["stylesheet"].is_object()
        || !raw["assets"]
            .as_array()
            .is_some_and(|assets| assets.iter().all(Value::is_object))
    {
        return Err("Expected JSON objects in package manifest".into());
    }
    Ok(manifest)
}

pub fn validate(root: &Path) -> Result<Package, String> {
    let root = Root::open(root)?;
    let manifest_bytes = root.read("manifest.json", MAX_MANIFEST)?;
    let manifest = parse_manifest(&manifest_bytes)?;
    relative_path(&manifest.stylesheet.path)?;
    if !manifest
        .stylesheet
        .path
        .to_ascii_lowercase()
        .ends_with(".css")
    {
        return Err("Stylesheet must be a CSS file".into());
    }
    let mut paths = BTreeSet::from(["manifest.json".to_owned()]);
    if !paths.insert(manifest.stylesheet.path.to_ascii_lowercase()) {
        return Err("Duplicate package path".into());
    }
    let css = root.read(&manifest.stylesheet.path, MAX_CSS)?;
    verify(&css, &manifest.stylesheet.sha256)?;
    let mut total = css.len();
    let stylesheet = String::from_utf8(css).map_err(|_| "CSS must be UTF-8")?;
    if stylesheet.contains('\0') {
        return Err("NUL in CSS".into());
    }
    let mut assets = BTreeMap::new();
    for asset in manifest.assets {
        relative_path(&asset.path)?;
        if !valid_id(&asset.id)
            || assets.contains_key(&asset.id)
            || !paths.insert(asset.path.to_ascii_lowercase())
        {
            return Err("Duplicate or invalid asset id/path".into());
        }
        let bytes = root.read(&asset.path, MAX_ASSET)?;
        total = total
            .checked_add(bytes.len())
            .ok_or("Package size overflow")?;
        if total > MAX_TOTAL {
            return Err("Package too large".into());
        }
        verify(&bytes, &asset.sha256)?;
        if !image_type(&bytes, &asset.media_type, &asset.path) {
            return Err("Asset type mismatch".into());
        }
        assets.insert(
            asset.id,
            Asset {
                media_type: asset.media_type,
                bytes,
            },
        );
    }
    Ok(Package { stylesheet, assets })
}
