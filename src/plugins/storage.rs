//! One writer per profile. Only the fixed registry file names installed plugins.
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use super::{Entry, MAX_PLUGINS, manifest};

const INDEX: &str = "index.json";
const SAVE_ERROR: &str = "Не удалось сохранить изменения плагинов";
const MAX_INDEX: usize = 64 * 1024;

fn ordinary(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
    #[cfg(not(windows))]
    {
        !metadata.is_symlink()
    }
}

pub(super) fn prepare(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory).map_err(|_| SAVE_ERROR)?;
    let meta = directory.symlink_metadata().map_err(|_| SAVE_ERROR)?;
    if !ordinary(&meta) || !meta.is_dir() {
        return Err(SAVE_ERROR.into());
    }
    Ok(())
}

pub(super) fn read(path: &Path, max: usize) -> io::Result<String> {
    let meta = path.symlink_metadata()?;
    if !ordinary(&meta) || !meta.is_file() || meta.len() > max as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = String::new();
    File::open(path)?
        .take(max as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}

pub(super) fn catalog(directory: &Path) -> io::Result<Vec<Entry>> {
    match directory.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(meta) if meta.is_dir() && ordinary(&meta) => (),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    let raw = match read(&directory.join(INDEX), MAX_INDEX) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let entries: Vec<Entry> = serde_json::from_str(&raw)?;
    if entries.len() > MAX_PLUGINS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    for (i, entry) in entries.iter().enumerate() {
        if !manifest::valid_metadata(&entry.id, &entry.name, &entry.version, &entry.permissions)
            || entries[..i].iter().any(|p| p.id == entry.id)
            || entry.digest.len() != 64
            || !entry.digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(entries)
}

pub(super) fn commit(directory: &Path, entries: &[Entry]) -> Result<(), String> {
    let bytes = serde_json::to_vec(entries).map_err(|_| SAVE_ERROR)?;
    if bytes.len() > MAX_INDEX {
        return Err(SAVE_ERROR.into());
    }
    write(&directory.join(INDEX), &bytes)
}

// Same-directory rename replaces an entire file in a single operation.
pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::create_new(&temp).map_err(|_| SAVE_ERROR)?;
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    if written.and_then(|_| fs::rename(&temp, path)).is_err() {
        discard(&temp);
        return Err(SAVE_ERROR.into());
    }
    Ok(())
}

pub(super) fn discard(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Не удалось очистить файл плагина ({:?})", e.kind());
    }
}
