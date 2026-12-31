//! The original updater accepts one publisher-signed EXE. Carry the runtime
//! assets in that signature, never trust paths or URLs from a release body.
#[cfg(test)]
use super::{CURRENT, install};
#[cfg(test)]
use anyhow::{Result, ensure};
#[cfg(test)]
use std::{fs, io, os::windows::fs::MetadataExt, path::Path};
#[cfg(test)]
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[cfg(feature = "adblock")]
pub(crate) const RULES: &str = include_str!("../../plugins/lightning-adblock.json");

#[cfg(test)]
const ASSETS: &[(&str, &str, &[u8])] = &[
    #[cfg(feature = "adblock")]
    ("plugins", "lightning-adblock.json", RULES.as_bytes()),
    (
        "sdk",
        "manifest.schema.json",
        include_bytes!("../../sdk/manifest.schema.json"),
    ),
    (
        "sdk",
        "plugin-template.json",
        include_bytes!("../../sdk/plugin-template.json"),
    ),
    (
        "sdk",
        "PLUGIN_AGENT_GUIDE.md",
        include_bytes!("../../sdk/PLUGIN_AGENT_GUIDE.md"),
    ),
    ("sdk", "README.md", include_bytes!("../../sdk/README.md")),
    (
        "sdk",
        "rhythm.json",
        include_bytes!("../../sdk/rhythm.json"),
    ),
    (
        "sdk",
        "tab-counter.json",
        include_bytes!("../../sdk/tab-counter.json"),
    ),
    (
        "sdk/examples",
        "hide-youtube-shorts.json",
        include_bytes!("../../sdk/examples/hide-youtube-shorts.json"),
    ),
    (
        "sdk/examples",
        "watch-takeover.json",
        include_bytes!("../../sdk/examples/watch-takeover.json"),
    ),
];

#[cfg(test)]
fn directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "Папка комплекта перенаправлена"
    );
    Ok(())
}

#[cfg(test)]
fn folder(root: &Path, dir: &str) -> Result<std::path::PathBuf> {
    let mut folder = root.to_owned();
    for part in dir.split('/') {
        ensure!(
            !part.is_empty() && part != "." && part != "..",
            "Некорректный путь комплекта"
        );
        folder.push(part);
        if let Err(e) = fs::create_dir(&folder)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        directory(&folder)?;
    }
    Ok(folder)
}

#[cfg(test)]
fn sync_one(root: &Path, dir: &str, name: &str, data: &[u8]) -> Result<()> {
    let folder = folder(root, dir)?;
    let target = folder.join(name);
    match target.symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.len() <= 1024 * 1024, "Неизвестный файл комплекта");
            let previous = install::contents(&install::pinned(&target)?)?;
            if previous == data {
                return Ok(());
            }
            // Retain local edits and allow a manually restored EXE to recover
            // its paired assets. Do not overwrite any earlier backup.
            let backup = folder.join(format!("{name}.before-{CURRENT}.bak"));
            if let Err(e) = install::write_new(&backup, &previous)
                && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(e.into());
            }
            install::checked(&backup, &previous)?;
            let stage = install::Staged::new(&target, data)?;
            directory(&folder)?;
            stage.replace(&target, &previous, data)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            install::write_new(&target, data)?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn sync(root: &Path) -> Result<()> {
    directory(root)?;
    let mut first = None;
    for &(dir, name, data) in ASSETS {
        if let Err(err) = sync_one(root, dir, name, data) {
            first.get_or_insert(err);
        }
    }
    first.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sync_restores_shipped_files_without_touching_extensions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path();
        fs::create_dir(p.join("sdk"))?;
        fs::write(p.join("sdk/plugin-template.json"), b"local edit")?;
        fs::write(p.join("sdk/user.json"), b"custom")?;
        sync(p)?;
        sync(p)?;
        for &(sub, name, expected) in ASSETS {
            assert_eq!(fs::read(p.join(sub).join(name))?, expected);
        }
        assert_eq!(fs::read(p.join("sdk/user.json"))?, b"custom");
        assert_eq!(
            fs::read(p.join(format!("sdk/plugin-template.json.before-{CURRENT}.bak")))?,
            b"local edit"
        );
        Ok(())
    }
    #[test]
    fn refuses_linked_plugin_assets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path();
        fs::create_dir(p.join("sdk"))?;
        fs::write(p.join("original"), b"untouched")?;
        fs::hard_link(p.join("original"), p.join("sdk/plugin-template.json"))?;
        assert!(sync(p).is_err());
        assert_eq!(fs::read(p.join("original"))?, b"untouched");
        Ok(())
    }
}
