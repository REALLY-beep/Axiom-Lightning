//! Persist one fully verified v2 candidate per profile. A partial download is
//! never an installer, and the exact GitHub tag plus kind survive a restart.
use super::{MAX_FRAME, Package, PackageKind, install, parse_tag};
use std::{
    fs::{self, File},
    path::Path,
};

const NAME: &str = "pending-update.bin";

pub(super) fn load(root: &Path, tag: &str, kind: PackageKind, repair: bool) -> Option<Package> {
    let path = root.join(NAME);
    let file = install::pinned(&path).ok()?;
    if file.metadata().ok()?.len() > MAX_FRAME as u64 {
        return None;
    }
    let pkg = Package::read_frame(&file).ok()?;
    let (version, _) = parse_tag(tag)?;
    if pkg.tag != tag
        || pkg.kind != kind
        || pkg.version != version
        || pkg.repair != (repair && version == super::CURRENT)
    {
        return None;
    }
    Some(pkg)
}

pub(super) fn store(root: &Path, pkg: &Package) -> anyhow::Result<()> {
    let tmp = root.join("pending-update.part");
    let _ = fs::remove_file(&tmp);
    let mut writer = File::create_new(&tmp)?;
    pkg.write_frame(&mut writer)?;
    writer.sync_all()?;
    drop(writer);
    fs::rename(tmp, root.join(NAME))?;
    Ok(())
}

pub(super) fn clear(root: &Path) {
    for name in [NAME, "pending-update.part"] {
        let _ = fs::remove_file(root.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupted_or_legacy_cache_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(NAME), [0; 512]).unwrap();
        assert!(load(root.path(), "v9.9.9", PackageKind::Portable, false).is_none());
        assert!(load(root.path(), "v9.9.9", PackageKind::Msi, false).is_none());
        clear(root.path());
        assert!(!root.path().join(NAME).exists());
    }
}
