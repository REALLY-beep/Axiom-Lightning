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

use super::{MAX_EXE, newer, signature};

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

pub(super) fn validate(exe: &[u8], version: &str, sig: &[u8], msi: bool) -> Result<()> {
    ensure!(
        version.len() <= 64 && newer(version),
        "Ожидается более новая версия"
    );
    ensure!(
        exe.len() <= MAX_EXE && sig.len() == 64,
        "Неверный размер обновления"
    );
    if msi {
        ensure!(
            exe.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
            "Ожидается установщик Windows"
        );
    } else {
        ensure!(is_x64_exe(exe), "Ожидается приложение Windows x64");
    }
    signature::verify(exe, version, sig, msi)
}

fn is_x64_exe(bytes: &[u8]) -> bool {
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
pub fn launch(pkg: &super::Package, profile: &Path) -> Result<()> {
    let (exe, version, signature) = (&pkg.bytes, &pkg.version, &pkg.signature);
    validate(exe, version, signature, pkg.msi)?;
    ensure!(
        pkg.msi == super::msi::installed_here(),
        "Место установки изменилось, перезапустите приложение"
    );
    let base = crate::profile::Profile::location()?;
    let id = restart_id(&base, profile)?;
    let target = env::current_exe()?;
    ensure_single_instance(&target)?;
    let host = pinned(&target)?;
    let (helper, _guard) = backup(&target, &contents(&host)?)?;
    let mut child = Command::new(helper)
        .arg(APPLY)
        .env("LIGHTNING_PROFILE", std::path::absolute(base)?)
        .env(RESTART_ID, id.unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("Не удалось запустить помощник обновления")?;

    // Весь пакет передаётся по закрытому каналу. До подтверждения помощник
    // должен открыть HANDLE родителя, проверить пакет и сбросить его на диск.
    let mut input = child.stdin.take().context("Нет канала обновления")?;
    input.write_all(&[u8::from(pkg.msi), version.len() as u8])?;
    input.write_all(version.as_bytes())?;
    input.write_all(signature)?;
    input.write_all(exe)?;
    drop(input);
    let mut ready = [0];
    child
        .stdout
        .take()
        .context("Нет ответа помощника")?
        .read_exact(&mut ready)?;
    ensure!(ready == [1], "Помощник не смог подготовить обновление");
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
    pub(super) fn new(target: &Path, bytes: &[u8]) -> Result<Self> {
        let path = target.with_extension(format!("exe.update-{}.tmp", process::id()));
        write_new(&path, bytes)?;
        Ok(Self(path))
    }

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

fn receive(mut reader: impl Read, msi: bool) -> Result<Vec<u8>> {
    let mut kind = [0];
    reader.read_exact(&mut kind)?;
    ensure!(kind[0] == u8::from(msi), "Неверный тип обновления");
    let mut len = [0];
    reader.read_exact(&mut len)?;
    let mut version = vec![0; len[0] as usize];
    reader.read_exact(&mut version)?;
    let mut sig = [0; 64];
    reader.read_exact(&mut sig)?;
    let mut exe = Vec::new();
    reader.take(MAX_EXE as u64 + 1).read_to_end(&mut exe)?;
    validate(&exe, std::str::from_utf8(&version)?, &sig, msi)?;
    Ok(exe)
}

/// Запускать до блокировки профиля и создания окон.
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
        let msi = super::msi::manages(&target);
        let new = receive(io::stdin().lock(), msi)?;
        let staged = if msi {
            let path = target.with_extension(format!("update-{}.msi", process::id()));
            write_new(&path, &new)?;
            Staged(path)
        } else {
            Staged::new(&target, &new)?
        };
        Ok((parent, target, current, guard, old, new, staged, msi))
    };
    let (parent, target, current, _guard, old, new, staged, msi) = match prepare() {
        Ok(data) => data,
        Err(err) => {
            // До подтверждения ошибку показывает сам браузер. Не блокируем
            // его запись в канал модальным окном дочернего процесса.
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
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map(|_| ())
    };
    if msi {
        let _package = checked(&staged.0, &new)?;
        checked(&target, &old)?;
        if let Err(err) = super::msi::install(&target, &staged.0) {
            if let Ok(_original) = checked(&target, &old) {
                let _ = start(&target);
            }
            return Err(err);
        }
        let _installed = pinned(&target)?;
        start(&target).context("Запустите обновлённый Lightning из меню Пуск")?;
    } else {
        apply(&target, staged, &old, &new, start)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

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
