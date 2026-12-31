//! One verified candidate per profile. A partial download is never an installer.
use super::{MAX_EXE, Package, install};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

const NAME: &str = "pending-update.bin";

pub(super) fn load(root: &Path, version: &str, msi: bool) -> Option<Package> {
    let path = root.join(NAME);
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || !(65..=(MAX_EXE + 64) as u64).contains(&meta.len()) {
        return None;
    }
    let mut input = File::open(path).ok()?.take((MAX_EXE + 65) as u64);
    let mut signature = vec![0; 64];
    input.read_exact(&mut signature).ok()?;
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes).ok()?;
    install::validate(&bytes, version, &signature, msi).ok()?;
    Some(Package {
        bytes,
        signature,
        version: version.to_owned(),
        msi,
    })
}

pub(super) fn store(root: &Path, pkg: &Package) -> std::io::Result<()> {
    let tmp = root.join("pending-update.part");
    let _ = fs::remove_file(&tmp);
    let mut writer = File::create_new(&tmp)?;
    writer.write_all(&pkg.signature)?;
    writer.write_all(&pkg.bytes)?;
    writer.sync_all()?;
    drop(writer);
    fs::rename(tmp, root.join(NAME))
}

pub(super) fn clear(root: &Path) {
    for name in [NAME, "pending-update.part"] {
        let _ = fs::remove_file(root.join(name));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn corrupted_cache_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(super::NAME), [0; 512]).unwrap();
        assert!(super::load(root.path(), "9.9.9", false).is_none());
        assert!(super::load(root.path(), "9.9.9", true).is_none());
        super::clear(root.path());
        assert!(!root.path().join(super::NAME).exists());
    }
}
