//! Резервная копия текущей версии служит и помощником установки.
//! Аргументы не задают ни целевой файл, ни источник обновления.
use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    process::{self, Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, GetFileInformationByHandle,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
        },
    },
};
use windows_core::{Owned, PWSTR};

use super::{MAX_EXE, Package, PackageKind, msi, transaction};

const APPLY: &str = "--lightning-apply-update";
const RESTART_ID: &str = "LIGHTNING_RESTART_PROFILE_ID";

// Preserve the catalog root as well as the profile. Treating profiles/<id>
// as a new default would hide the user's other profiles after an upgrade.
fn restart_id<'a>(base: &Path, selected: &'a Path) -> Result<Option<&'a str>> {
    if selected == base {
        return Ok(None);
    }
    let id = selected
        .strip_prefix(base.join("profiles"))?
        .to_str()
        .filter(|s| crate::library::valid_id(s))
        .context("Недопустимый профиль перезапуска")?;
    Ok(Some(id))
}

fn safe_directory(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "Перенаправленная папка комплекта"
    );
    Ok(())
}

pub(crate) fn read_managed(root: &Path, relative: &str, limit: usize) -> Result<Vec<u8>> {
    safe_directory(root)?;
    if relative != super::MANIFEST_FILE {
        super::bundle::validate_path(relative)?;
    }
    let parts: Vec<_> = relative.split('/').collect();
    let mut path = root.to_owned();
    for (index, p) in parts.iter().enumerate() {
        path.push(p);
        if index + 1 != parts.len() {
            safe_directory(&path)?;
        }
    }
    let file = pinned(&path)?;
    ensure!(
        file.metadata()?.len() <= limit as u64,
        "Файл комплекта слишком большой"
    );
    let mut data = Vec::new();
    (&file).take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "Файл комплекта слишком большой");
    Ok(data)
}

fn verify_files(root: &Path, manifest: &super::bundle::InstallManifest) -> Result<()> {
    for file in &manifest.files {
        let bytes = read_managed(root, &file.path, file.size)?;
        super::bundle::verify_digest(&bytes, file.size, &file.sha256)
            .with_context(|| format!("Файл комплекта не совпадает: {}", file.path))?;
    }
    Ok(())
}

pub(super) fn verify_installed(
    root: &Path,
    expected: &super::bundle::ReleaseManifest,
) -> Result<()> {
    let raw = read_managed(root, super::MANIFEST_FILE, super::bundle::MAX_MANIFEST)?;
    super::bundle::verify_digest(
        &raw,
        expected.install_manifest.size,
        &expected.install_manifest.sha256,
    )?;
    let manifest = super::bundle::parse_install_manifest(&raw, &expected.version)?;
    ensure!(
        manifest.files == expected.files,
        "Установленный манифест не совпадает"
    );
    verify_files(root, &manifest)
}

/// Only used after a version has actually changed or a repair is pending.
/// Normal startup does not scan the package or read the personal profile.
pub(super) fn installed_manifest_current(root: &Path) -> bool {
    let checked = || -> Result<()> {
        let raw = read_managed(root, super::MANIFEST_FILE, super::bundle::MAX_MANIFEST)?;
        let manifest = super::bundle::parse_install_manifest(&raw, super::CURRENT)?;
        verify_files(root, &manifest)
    };
    checked().is_ok()
}

// A native MSI may return after its transaction commits but before a usable
// browser is verified (or require a reboot). Keep that version-specific
// receipt until the exact installed files and isolated WebView both pass.
fn msi_pending_path(root: &Path, version: &str) -> Result<PathBuf> {
    ensure!(
        super::parse_version(version).is_some(),
        "Неверная версия восстановления MSI"
    );
    safe_directory(root)?;
    Ok(root.join(format!(".lightning-msi-health-pending-{version}")))
}

pub(super) fn msi_repair_pending(root: &Path) -> bool {
    msi_pending_path(root, super::CURRENT)
        .and_then(|path| match path.symlink_metadata() {
            Ok(_) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err.into()),
        })
        .unwrap_or(true)
}

fn mark_msi_pending(root: &Path, version: &str) -> Result<PathBuf> {
    let path = msi_pending_path(root, version)?;
    let marker = b"pending-msi-health-v2";
    if let Err(err) = write_new(&path, marker)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    let _marker = checked(&path, marker)?;
    Ok(path)
}
fn verify_repair_target(
    pkg: &super::Package,
    release: &super::bundle::ReleaseManifest,
    current: &[u8],
) -> Result<()> {
    if pkg.repair {
        let entry = release
            .files
            .iter()
            .find(|f| f.path == "axiom-lightning.exe")
            .context("Нет EXE в манифесте")?;
        super::bundle::verify_digest(current, entry.size, &entry.sha256).context(
            "Восстановление той же версии требует именно подписанного EXE этого выпуска",
        )?;
    }
    Ok(())
}

pub(super) fn is_x64_exe(bytes: &[u8]) -> bool {
    let Some(offset) = bytes.get(60..64) else {
        return false;
    };
    let pe = u32::from_le_bytes(offset.try_into().unwrap()) as usize;
    let Some(header) = bytes.get(pe..).and_then(|part| part.get(..26)) else {
        return false;
    };
    let flags = u16::from_le_bytes([header[22], header[23]]);
    bytes.starts_with(b"MZ") && pe >= 64 && header.starts_with(b"PE\0\0\x64\x86")
        && flags & 0x2002 == 2 // IMAGE_FILE_EXECUTABLE_IMAGE, без IMAGE_FILE_DLL
        && header[24..26] == [0x0b, 0x02] // PE32+
}

fn backup_path(target: &Path) -> Result<PathBuf> {
    let local = matches!(target.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
    let name = target.file_name().context("Не найдено имя приложения")?;
    ensure!(
        target.is_absolute()
            && local
            && target
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && !name.to_string_lossy().contains(':')
            && !name
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains(".previous-"),
        "Запустите основной EXE с локального диска"
    );
    let mut backup = name.to_owned();
    backup.push(concat!(".previous-", env!("CARGO_PKG_VERSION"), ".exe"));
    Ok(target.with_file_name(backup))
}

/// Запрещаем запись и переименование до окончания проверки/запуска.
pub(super) fn pinned(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: дескриптор заимствован у file, буфер принадлежит этой функции.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
    ensure!(
        file.metadata()?.is_file()
            && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && info.nNumberOfLinks == 1,
        "Обновление файлов по ссылкам запрещено"
    );
    Ok(file)
}

pub(super) fn contents(file: &File) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    file.take(MAX_EXE as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_EXE, "Слишком большой файл приложения");
    Ok(data)
}

pub(super) fn checked(path: &Path, expected: &[u8]) -> Result<File> {
    let file = pinned(path)?;
    ensure!(contents(&file)? == expected, "Файл приложения изменён");
    Ok(file)
}

/// Не открываем существующие временные файлы на запись даже при повторной попытке.
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    result
}

fn backup(target: &Path, bytes: &[u8]) -> Result<(PathBuf, File)> {
    let path = backup_path(target)?;
    if let Err(err) = write_new(&path, bytes)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    let guard = checked(&path, bytes).context("Не удалось проверить резервную копию")?;
    Ok((path, guard))
}

/// Вызывается после подтверждения и сохранения сессии. После успеха хост должен выйти.
pub fn launch(pkg: &Package, profile: &Path) -> Result<()> {
    let release = pkg.validate()?;
    ensure!(
        (pkg.kind == PackageKind::Msi) == msi::installed_here()?,
        "Место установки изменилось, перезапустите приложение"
    );
    let base = crate::profile::Profile::location()?;
    let id = restart_id(&base, profile)?;
    let target = env::current_exe()?;
    ensure_single_instance(&target)?;
    let host = pinned(&target)?;
    let old = contents(&host)?;
    verify_repair_target(pkg, &release, &old)?;
    let (helper, _guard) = backup(&target, &old)?;
    let mut child = Command::new(helper)
        .arg(APPLY)
        .env("LIGHTNING_PROFILE", std::path::absolute(base)?)
        .env(RESTART_ID, id.unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("Не удалось запустить помощник обновления")?;

    // Only authenticated signed bytes cross the closed local channel. The
    // helper checks them again and prepares the entire payload before exit.
    let mut input = child.stdin.take().context("Нет канала обновления")?;
    pkg.write_frame(&mut input)?;
    drop(input);
    let mut ready = [0];
    child
        .stdout
        .take()
        .context("Нет ответа помощника")?
        .read_exact(&mut ready)?;
    ensure!(ready == [1], "Помощник не смог подготовить полный комплект");
    Ok(())
}

// A separate profile, an app window or an agent may still own this EXE.
// Check before the current profile exits. Never ask MSI to close other apps.
fn ensure_single_instance(target: &Path) -> Result<()> {
    let name = target.file_name().context("Не найдено имя браузера")?;
    let target = target.canonicalize()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: snapshot and process handles are owned, all buffers stay
    // in scope, and lengths passed to Windows are in UTF-16 code units.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        Process32FirstW(*snapshot, &mut entry)?;
        loop {
            let n = entry
                .szExeFile
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(entry.szExeFile.len());
            if entry.th32ProcessID != process::id()
                && OsString::from_wide(&entry.szExeFile[..n]).eq_ignore_ascii_case(name)
                && let Ok(handle) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                )
            {
                let process = Owned::new(handle);
                let mut buf = vec![0u16; 32768];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    *process,
                    Default::default(),
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                {
                    let other = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                    ensure!(
                        !other.canonicalize().is_ok_and(|path| path == target),
                        "Закройте другие профили и окна приложений Lightning, затем повторите установку"
                    );
                }
            }
            if Process32NextW(*snapshot, &mut entry).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn parent() -> Result<(Owned<HANDLE>, PathBuf)> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut name = [0u16; 32768];
    let mut len = name.len() as u32;
    // SAFETY: Owned получает новые дескрипторы, размеры буферов заданы в единицах Win32.
    let process = unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        Process32FirstW(*snapshot, &mut entry)?;
        while entry.th32ProcessID != process::id() {
            Process32NextW(*snapshot, &mut entry)?;
        }
        let process = Owned::new(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            entry.th32ParentProcessID,
        )?);
        QueryFullProcessImageNameW(
            *process,
            Default::default(),
            PWSTR(name.as_mut_ptr()),
            &mut len,
        )?;
        process
    };
    Ok((
        process,
        PathBuf::from(OsString::from_wide(&name[..len as usize])),
    ))
}

fn wait_for_shutdown(process: HANDLE) -> Result<()> {
    let mut code = 1;
    // SAFETY: открытый дескриптор родителя жив до конца ожидания.
    unsafe {
        ensure!(
            WaitForSingleObject(process, 60_000) == WAIT_OBJECT_0,
            "Браузер ещё работает"
        );
        GetExitCodeProcess(process, &mut code)?;
    }
    ensure!(code == 0, "Браузер завершился с ошибкой");
    Ok(())
}

pub(super) struct Staged(PathBuf);

impl Staged {
    #[cfg(test)]
    pub(super) fn new(target: &Path, bytes: &[u8]) -> Result<Self> {
        let path = target.with_extension(format!("exe.update-{}.tmp", process::id()));
        write_new(&path, bytes)?;
        Ok(Self(path))
    }

    #[cfg(test)]
    pub(super) fn replace(mut self, target: &Path, old: &[u8], new: &[u8]) -> Result<()> {
        // Оба файла находятся на одном томе. При отказе переименования (например,
        // запущена другая копия браузера) исходный EXE остаётся на месте.
        checked(&self.0, new)?;
        checked(target, old)?;
        fs::rename(&self.0, target)?;
        self.0.clear();
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

#[cfg(test)]
fn apply(
    target: &Path,
    staged: Staged,
    old: &[u8],
    new: &[u8],
    start: impl Fn(&Path) -> io::Result<()>,
) -> Result<()> {
    let restart = |bytes: &[u8]| -> Result<()> {
        let _guard = checked(target, bytes)?;
        start(target)?;
        Ok(())
    };
    if let Err(err) = staged.replace(target, old, new) {
        let _ = restart(old);
        return Err(err.context("Не удалось заменить EXE. Закройте другие экземпляры браузера"));
    }
    if let Err(err) = restart(new) {
        Staged::new(target, old)?
            .replace(target, new, old)
            .context("Не удалось вернуть EXE. Запустите резервную копию")?;
        restart(old).context("Не удалось запустить восстановленный EXE")?;
        return Err(err.context("Новая версия не запустилась, восстановлена предыдущая"));
    }
    Ok(())
}

const HEALTH: &str = "--lightning-update-health";
const HEALTH_ENV: &str = "LIGHTNING_UPDATE_HEALTH_PROFILE";
const HEALTH_OK: &str = "update-health.ok";
const HEALTH_PREFIX: &str = ".lightning-health-probe-";

fn probe_id(path: &Path) -> Option<&str> {
    let id = path.file_name()?.to_str()?.strip_prefix(HEALTH_PREFIX)?;
    (id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
    .then_some(id)
}

fn probe_marker(profile: &Path) -> Result<Vec<u8>> {
    let id = probe_id(profile).context("Недопустимая папка проверки")?;
    Ok(format!("ready-v2:{id}").into_bytes())
}

fn fresh_probe(root: &Path) -> Result<PathBuf> {
    let time = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos(),
    )?;
    Ok(root.join(format!(
        "{HEALTH_PREFIX}{time:016x}{:016x}",
        u64::from(process::id())
    )))
}

/// Health mode runs the new executable using an isolated, fresh profile.
pub(crate) fn health_profile_requested() -> Result<Option<PathBuf>> {
    let mut args = env::args_os().skip(1);
    if !args.next().is_some_and(|a| a == HEALTH) {
        return Ok(None);
    }
    ensure!(args.next().is_none(), "Лишние аргументы проверки");
    let exe = env::current_exe()?;
    let root = exe
        .parent()
        .context("Нет папки приложения")?
        .canonicalize()?;
    let (_parent, helper) = parent()?;
    let name = exe
        .file_name()
        .context("Нет имени приложения")?
        .to_string_lossy();
    ensure!(
        helper.parent().and_then(|p| p.canonicalize().ok()).as_ref() == Some(&root)
            && helper.file_name().is_some_and(|n| n
                .to_string_lossy()
                .starts_with(&format!("{name}.previous-"))),
        "Проверка разрешена только помощнику обновления"
    );
    let path = PathBuf::from(env::var_os(HEALTH_ENV).context("Нет временного профиля проверки")?);
    let p = path
        .parent()
        .context("Нет папки временного профиля")?
        .canonicalize()?;
    // The disposable probe must be a direct, uniquely named sibling, not
    // a journal subtree: WebView may retain files after the host exits.
    ensure!(
        p == root && probe_id(&path).is_some(),
        "Недопустимая папка проверки"
    );
    ensure!(
        matches!(path.symlink_metadata(), Err(err) if err.kind() == io::ErrorKind::NotFound),
        "Временный профиль уже существует"
    );
    safe_directory(&p)?;
    ensure!(
        installed_manifest_current(&root),
        "Полный комплект новой версии не прошёл проверку"
    );
    Ok(Some(path))
}

pub(crate) fn mark_health_ready(profile: &Path) -> Result<()> {
    write_new(&profile.join(HEALTH_OK), &probe_marker(profile)?)?;
    Ok(())
}

pub(crate) fn recover_startup() -> Result<()> {
    let target = env::current_exe()?;
    if target
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("axiom-lightning.exe"))
    {
        transaction::recover_pending(&target)?;
    }
    Ok(())
}

fn remove_health_tree(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    ensure!(
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "Перенаправленный файл во временной папке проверки"
    );
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_health_tree(&entry?.path())?;
        }
        fs::remove_dir(path)?;
    } else {
        ensure!(meta.is_file(), "Неизвестный файл проверки");
        fs::remove_file(path)?;
    }
    Ok(())
}

// Never mark a healthy candidate failed merely because an already-exited
// WebView runtime still holds a file open. This only retries the specific
// fresh probe folder and never follows a reparse point or touches the journal.
fn cleanup_probe(profile: &Path, attempts: usize, delay: std::time::Duration) -> bool {
    if probe_id(profile).is_none() {
        return false;
    }
    for _ in 0..attempts {
        if remove_health_tree(profile).is_ok() {
            return true;
        }
        std::thread::sleep(delay);
    }
    false
}

fn candidate_health(target: &Path, profile: &Path) -> Result<()> {
    let expected = probe_marker(profile)?;
    ensure!(
        matches!(profile.symlink_metadata(), Err(err) if err.kind() == io::ErrorKind::NotFound),
        "Папка проверки уже существует"
    );
    let parent = profile.parent().context("Нет папки проверки")?;
    safe_directory(parent)?;
    let mut child = Command::new(target)
        .arg(HEALTH)
        .env(HEALTH_ENV, profile)
        .env("LIGHTNING_PROFILE", profile)
        .env("LIGHTNING_NO_UPDATES", "1")
        .env_remove(RESTART_ID)
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .context("Не удалось запустить изолированную проверку новой сборки")?;
    let started = std::time::Instant::now();
    let success = loop {
        if let Some(status) = child.try_wait()? {
            break status.success();
        }
        if started.elapsed() >= std::time::Duration::from_secs(35) {
            // Only this newly launched child in the disposable profile may
            // be stopped; never close the user's real browser.
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let marker = profile.join(HEALTH_OK);
    // Fresh probe id, exact marker length and successful candidate exit all
    // have to match before the helper can commit the transaction.
    let ready = pinned(&marker)
        .and_then(|file| {
            ensure!(
                file.metadata()?.len() == expected.len() as u64,
                "Неверная отметка проверки"
            );
            contents(&file)
        })
        .is_ok_and(|data| data == expected);
    // Even if cleanup is delayed by an external lifetime of WebView2, the
    // probe lives outside the transaction and cannot prevent its archive.
    // Preservation of this isolated residue is safer than deleting arbitrary
    // data or declaring a verified launch failed. Each retry gets a new id.
    if !cleanup_probe(profile, 25, std::time::Duration::from_millis(200)) {
        eprintln!("Временный профиль проверки занят; оставлен отдельно от журнала");
    }
    ensure!(
        success && ready,
        "Новая версия не завершила изолированную проверку WebView2"
    );
    Ok(())
}

enum Prepared {
    Portable(transaction::Transaction),
    Msi(Staged),
}

/// Launch before opening a regular profile. The old executable acts as a
/// local helper; it independently authenticates the full package.
pub fn run_if_helper() -> Result<bool> {
    let mut args = env::args_os().skip(1);
    if !args.next().is_some_and(|a| a == APPLY) {
        return Ok(false);
    }
    ensure!(args.next().is_none(), "Лишние аргументы обновления");
    let prepare = || -> Result<_> {
        let (parent, target) = parent()?;
        let helper = env::current_exe()?;
        ensure!(
            helper == backup_path(&target)?,
            "Недопустимый вызов помощника"
        );
        let current = pinned(&target)?;
        let old = contents(&current)?;
        let guard = checked(&helper, &old)?;
        let pkg = Package::read_frame(io::stdin().lock())?;
        let release = pkg.validate()?;
        verify_repair_target(&pkg, &release, &old)?;
        ensure!(
            (pkg.kind == PackageKind::Msi) == msi::manages(&target)?,
            "Место установки изменилось"
        );
        let prepared = match pkg.kind {
            PackageKind::Portable => {
                let bundle = super::bundle::parse_bundle(&pkg.bytes, &pkg.version)?;
                Prepared::Portable(transaction::prepare_authenticated(
                    &target,
                    &bundle,
                    &pkg.manifest,
                    &pkg.manifest_signature,
                )?)
            }
            PackageKind::Msi => {
                let path = target.with_extension(format!("update-{}.msi", process::id()));
                write_new(&path, &pkg.bytes)?;
                let staged = Staged(path);
                let _guard = checked(&staged.0, &pkg.bytes)?;
                msi::validate_package(&staged.0, &pkg.version)?;
                Prepared::Msi(staged)
            }
        };
        Ok((parent, target, current, guard, old, pkg, release, prepared))
    };
    let (parent, target, current, _guard, old, pkg, release, prepared) = match prepare() {
        Ok(data) => data,
        Err(err) => {
            eprintln!("{err:#}");
            let _ = io::stdout().write_all(&[0]);
            return Ok(true);
        }
    };
    io::stdout().write_all(&[1])?;
    io::stdout().flush()?;
    wait_for_shutdown(*parent)?;
    drop(current);
    let start = |exe: &Path| {
        let mut restart = Command::new(exe);
        if let Ok(id) = env::var(RESTART_ID)
            && crate::library::valid_id(&id)
        {
            restart.args(["--profile-id", &id]);
        } else {
            restart.arg("--profile-default");
        }
        restart
            .env_remove(RESTART_ID)
            .env_remove(HEALTH_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map(|_| ())
    };
    let root = target.parent().context("Нет папки приложения")?;
    match prepared {
        Prepared::Portable(mut txn) => {
            let applied = (|| -> Result<()> {
                txn.apply()?;
                verify_installed(root, &release)?;
                candidate_health(&target, &txn.health_profile())?;
                txn.mark_healthy()?;
                Ok(())
            })();
            if let Err(error) = applied {
                let rollback = txn.rollback();
                drop(txn);
                rollback.with_context(|| format!("Сбой обновления: {error:#}; не удалось завершить восстановление предыдущего комплекта"))?;
                let _guard = checked(&target, &old)?;
                start(&target).context("Не удалось запустить восстановленный комплект")?;
                return Err(
                    error.context("Новый комплект не прошёл проверку, предыдущий восстановлен")
                );
            }
            txn.commit()?;
            start(&target).context("Новый комплект проверен, откройте Lightning")?;
        }
        Prepared::Msi(staged) => {
            let _package = checked(&staged.0, &pkg.bytes)?;
            checked(&target, &old)?;
            let pending = mark_msi_pending(root, &pkg.version)?;
            let state = match msi::install(&target, &staged.0, &pkg.version, pkg.repair) {
                Ok(state) => state,
                Err(err) => {
                    if let Ok(_original) = checked(&target, &old) {
                        if !pkg.repair {
                            let _ = fs::remove_file(&pending);
                        }
                        let _ = start(&target);
                    }
                    return Err(err);
                }
            };
            if matches!(state, msi::InstallStatus::RestartRequired) {
                use windows::Win32::UI::WindowsAndMessaging::{
                    MB_ICONINFORMATION, MB_OK, MessageBoxW,
                };
                let msg = windows_core::HSTRING::from(
                    "Windows Installer требует перезапустить компьютер. Lightning не будет открыт автоматически; после перезапуска запустите браузер для проверки комплекта.",
                );
                let title = windows_core::HSTRING::from("Обновление Axiom Lightning");
                unsafe {
                    let _ = MessageBoxW(None, &msg, &title, MB_ICONINFORMATION | MB_OK);
                }
                return Ok(true);
            }
            // MSI owns the registered files; never manually replace its EXE.
            // Windows Installer rolls back failures before commit. If the
            // registered update cannot be verified afterward, use explicit
            // same-version repair; do not claim a successful rollout.
            verify_installed(root, &release)
                .context("MSI завершился, но полный комплект не совпадает. Запустите подписанное восстановление, не удаляя профиль")?;
            candidate_health(&target, &fresh_probe(root)?)
                .context("Комплект MSI установлен, но изолированный запуск не прошёл. Повторите подписанное восстановление")?;
            fs::remove_file(&pending)
                .context("Не удалось закрыть отметку проверки MSI; повторите восстановление")?;
            start(&target).context("Запустите проверенный Lightning из меню Пуск")?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_probe_cleanup_is_bounded_and_retries_only_the_disposable_path() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let profile = fresh_probe(root)?;
        fs::create_dir(&profile)?;
        let marker = probe_marker(&profile)?;
        mark_health_ready(&profile)?;
        assert_eq!(fs::read(profile.join(HEALTH_OK))?, marker);
        let other = root.join("personal-profile");
        fs::create_dir(&other)?;
        fs::write(other.join("keep"), b"unrelated")?;
        assert!(!cleanup_probe(&other, 1, std::time::Duration::ZERO));
        let locked = profile.join("busy-webview");
        fs::write(&locked, b"temporary")?;
        let pin = pinned(&locked)?;
        assert!(!cleanup_probe(&profile, 2, std::time::Duration::ZERO));
        assert_eq!(fs::read(&locked)?, b"temporary");
        let next = fresh_probe(root)?;
        assert_ne!(next, profile);
        assert_ne!(probe_marker(&next)?, marker);
        assert!(!next.exists());
        drop(pin);
        assert!(cleanup_probe(&profile, 2, std::time::Duration::ZERO));
        assert_eq!(fs::read(other.join("keep"))?, b"unrelated");
        Ok(())
    }
    #[test]
    fn msi_post_install_health_marker_is_version_specific_and_persistent() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        assert!(!msi_repair_pending(root));
        let old = mark_msi_pending(root, "0.0.0")?;
        assert!(!msi_repair_pending(root));
        let pending = mark_msi_pending(root, super::super::CURRENT)?;
        assert!(msi_repair_pending(root));
        assert_eq!(mark_msi_pending(root, super::super::CURRENT)?, pending);
        fs::remove_file(pending)?;
        assert!(!msi_repair_pending(root));
        assert!(old.exists());
        Ok(())
    }
    #[test]
    fn restart_retains_catalog_and_selected_profile() -> Result<()> {
        let base = Path::new("test-profile");
        let id = "1234567890abcdef1234567890abcdef";
        assert_eq!(restart_id(base, base)?, None);
        assert_eq!(restart_id(base, &base.join("profiles").join(id))?, Some(id));
        assert!(restart_id(base, &base.join("private").join(id)).is_err());
        assert!(restart_id(base, &base.join("profiles/other")).is_err());
        Ok(())
    }
    #[test]
    fn failed_start_restores_original_and_restarts_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.exe");
        fs::write(&path, b"original")?;
        let staged = Staged::new(&path, b"candidate")?;
        let started = std::cell::Cell::new(false);
        let result = apply(&path, staged, b"original", b"candidate", |path| {
            if fs::read(path)? == b"candidate" {
                return Err(io::Error::other("Test failure"));
            }
            started.set(true);
            Ok(())
        });
        assert!(result.is_err() && started.get());
        assert_eq!(fs::read(path)?, b"original");
        Ok(())
    }
    #[test]
    fn different_backup_or_target_is_never_overwritten() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.exe");
        let previous = backup_path(&path)?;
        fs::write(&previous, b"other")?;
        assert!(backup(&path, b"old").is_err());
        assert_eq!(fs::read(previous)?, b"other");
        fs::write(&path, b"changed")?;
        let staged = Staged::new(&path, b"new")?;
        assert!(staged.replace(&path, b"old", b"new").is_err());
        assert_eq!(fs::read(&path)?, b"changed");
        Ok(())
    }
}
