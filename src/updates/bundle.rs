//! Strict, allocation-bounded parser for publisher-authenticated v2 update
//! metadata and packages. No filesystem access or extraction happens here.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};

pub(super) const MAX_BUNDLE: usize = 64 * 1024 * 1024;
pub(super) const MAX_MANIFEST: usize = 256 * 1024;
pub(super) const MAX_FILES: usize = 512;
const MAX_FILE: usize = 32 * 1024 * 1024;
const MAX_PATH: usize = 240;
const MAX_COMPONENT: usize = 127;
const MAX_DEPTH: usize = 8;
const MAGIC: &[u8; 8] = b"ALPKG2\0\0";
const HEADER_SIZE: usize = 12;
const PLATFORM: &str = "windows-x64";
const ROOT_FILES: &[&str] = &[
    "axiom-lightning.exe",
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
];
const REQUIRED_ASSETS: &[&str] = &[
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
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub path: String,
    pub size: usize,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallManifest {
    pub format: u32,
    pub platform: String,
    pub version: String,
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Digest {
    pub size: usize,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub name: String,
    pub size: usize,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifacts {
    pub portable: Artifact,
    pub msi: Artifact,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    pub format: u32,
    pub platform: String,
    pub version: String,
    pub install_manifest: Digest,
    pub files: Vec<FileEntry>,
    pub artifacts: Artifacts,
}

#[derive(Debug)]
pub struct ParsedBundle<'a> {
    pub manifest: InstallManifest,
    pub raw_manifest: &'a [u8],
    /// Verified slices in the exact order specified by the manifest.
    pub data: Vec<&'a [u8]>,
}

fn hash_format(hash: &str) -> Result<()> {
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "Некорректный SHA-256 комплекта"
    );
    Ok(())
}

pub(super) fn verify_digest(bytes: &[u8], size: usize, sha256: &str) -> Result<()> {
    hash_format(sha256)?;
    ensure!(bytes.len() == size, "Размер файла комплекта не совпадает");
    ensure!(
        format!("{:x}", Sha256::digest(bytes)) == sha256,
        "SHA-256 файла комплекта не совпадает"
    );
    Ok(())
}

fn is_device(component: &str) -> bool {
    // Win32 device aliases remain reserved even with a filename extension.
    // The ASCII allowlist also excludes Unicode device aliases and '$'.
    let base = component
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit())
}

/// An ordinal, bounded relative path in the distributed application payload.
/// This intentionally excludes profiles, foreign plugins, ADS, short-name
/// aliases, Windows devices, path traversal and all non-ASCII spellings.
/// Filesystem-level hard links/reparse points must be checked separately.
pub(super) fn validate_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty() && path.len() <= MAX_PATH && path.is_ascii(),
        "Некорректная длина или кодировка пути комплекта"
    );
    if !ROOT_FILES.contains(&path) && path != "plugins/lightning-adblock.json" {
        ensure!(
            ["sdk/", "licenses/", "resources/"]
                .iter()
                .any(|prefix| path.starts_with(prefix)),
            "Путь вне разрешённого состава комплекта"
        );
    }
    ensure!(
        !path.starts_with("licenses/") || path.matches('/').count() == 1,
        "Уведомления о лицензиях должны находиться в одном каталоге"
    );
    let mut depth = 0;
    for part in path.split('/') {
        depth += 1;
        ensure!(
            depth <= MAX_DEPTH
                && !part.is_empty()
                && part.len() <= MAX_COMPONENT
                && part != "."
                && part != ".."
                && !part.ends_with('.')
                && part.bytes().all(|b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+')
                })
                && !is_device(part),
            "Некорректный компонент пути комплекта"
        );
    }
    Ok(())
}

fn identity(format: u32, platform: &str, version: &str, expected: &str) -> Result<()> {
    ensure!(format == 2, "Неподдерживаемый формат комплекта");
    ensure!(platform == PLATFORM, "Платформа комплекта не совпадает");
    ensure!(
        super::parse_version(version).is_some()
            && super::parse_version(expected).is_some()
            && version == expected,
        "Версия комплекта не совпадает"
    );
    Ok(())
}

fn validate_files(files: &[FileEntry]) -> Result<usize> {
    ensure!(
        !files.is_empty() && files.len() <= MAX_FILES,
        "Некорректное число файлов комплекта"
    );
    let mut previous: Option<&str> = None;
    let mut total = 0usize;
    let mut names = HashSet::with_capacity(files.len());
    let mut exact = HashSet::with_capacity(files.len());
    let mut dirs = HashMap::<String, &str>::new();

    for file in files {
        let path = file.path.as_str();
        validate_path(path)?;
        ensure!(
            previous.is_none_or(|prev| prev.as_bytes() < path.as_bytes()),
            "Файлы комплекта не упорядочены по ASCII или повторяются"
        );
        previous = Some(path);

        // Windows is normally case-insensitive. Reject both duplicate paths and
        // file/directory ambiguities, including aliases in ancestor spellings.
        let key = path.to_ascii_lowercase();
        ensure!(
            !dirs.contains_key(&key) && names.insert(key),
            "Повторяющийся или конфликтующий путь комплекта"
        );
        exact.insert(path);
        for (index, _) in path.match_indices('/') {
            let dir = &path[..index];
            let dir_key = dir.to_ascii_lowercase();
            ensure!(
                !names.contains(&dir_key),
                "Путь файла совпадает с каталогом комплекта"
            );
            let previous = dirs.entry(dir_key).or_insert(dir);
            ensure!(*previous == dir, "Разное написание каталога комплекта");
        }

        hash_format(&file.sha256)?;
        ensure!(
            (1..=MAX_FILE).contains(&file.size),
            "Некорректный размер файла комплекта"
        );
        total = total
            .checked_add(file.size)
            .context("Переполнение размера комплекта")?;
        ensure!(total <= MAX_BUNDLE, "Комплект слишком велик");
    }
    ensure!(
        ROOT_FILES
            .iter()
            .chain(REQUIRED_ASSETS)
            .all(|path| exact.contains(path)),
        "Отсутствуют обязательные файлы комплекта"
    );
    ensure!(
        files.iter().any(|file| {
            file.size > 0
                && file.path.starts_with("licenses/")
                && file.path != "licenses/DEPENDENCIES.txt"
        }),
        "Отсутствуют уведомления о лицензиях"
    );
    Ok(total)
}

fn package_size(manifest_size: usize, payload_size: usize) -> Result<usize> {
    ensure!(
        (1..=MAX_MANIFEST).contains(&manifest_size),
        "Некорректный размер манифеста установки"
    );
    let size = HEADER_SIZE
        .checked_add(manifest_size)
        .and_then(|n| n.checked_add(payload_size))
        .context("Переполнение размера комплекта")?;
    ensure!(size <= MAX_BUNDLE, "Комплект слишком велик");
    Ok(size)
}

pub(super) fn parse_install_manifest(raw: &[u8], version: &str) -> Result<InstallManifest> {
    ensure!(
        (1..=MAX_MANIFEST).contains(&raw.len()),
        "Некорректный размер манифеста установки"
    );
    let manifest: InstallManifest =
        serde_json::from_slice(raw).context("Некорректный JSON манифеста установки")?;
    identity(
        manifest.format,
        &manifest.platform,
        &manifest.version,
        version,
    )?;
    let total = validate_files(&manifest.files)?;
    package_size(raw.len(), total)?;
    Ok(manifest)
}

pub(super) fn parse_release_manifest(raw: &[u8], version: &str) -> Result<ReleaseManifest> {
    ensure!(
        (1..=MAX_MANIFEST).contains(&raw.len()),
        "Некорректный размер манифеста выпуска"
    );
    let manifest: ReleaseManifest =
        serde_json::from_slice(raw).context("Некорректный JSON манифеста выпуска")?;
    identity(
        manifest.format,
        &manifest.platform,
        &manifest.version,
        version,
    )?;
    let total = validate_files(&manifest.files)?;

    let install = &manifest.install_manifest;
    hash_format(&install.sha256)?;
    let portable = &manifest.artifacts.portable;
    let msi = &manifest.artifacts.msi;
    hash_format(&portable.sha256)?;
    hash_format(&msi.sha256)?;
    ensure!(
        portable.name == format!("Axiom-Lightning-Update-{version}-x64.lpkg")
            && msi.name == format!("Axiom-Lightning-Setup-{version}-x64.msi"),
        "Некорректное имя файла выпуска"
    );
    ensure!(
        portable.size == package_size(install.size, total)?,
        "Размер переносимого обновления не совпадает с манифестом"
    );
    // Retain the existing 32 MiB signed MSI download limit.
    ensure!(
        (1..=MAX_FILE).contains(&msi.size),
        "Некорректный размер MSI"
    );
    Ok(manifest)
}

pub(super) fn parse_bundle<'a>(raw: &'a [u8], version: &str) -> Result<ParsedBundle<'a>> {
    ensure!(
        (HEADER_SIZE..=MAX_BUNDLE).contains(&raw.len()),
        "Некорректный размер переносимого обновления"
    );
    ensure!(&raw[..MAGIC.len()] == MAGIC, "Неверный заголовок комплекта");
    let len = u32::from_le_bytes(raw[8..HEADER_SIZE].try_into()?) as usize;
    ensure!(
        (1..=MAX_MANIFEST).contains(&len),
        "Некорректный размер манифеста установки"
    );
    let mut offset = HEADER_SIZE + len;
    let raw_manifest = raw
        .get(HEADER_SIZE..offset)
        .context("Манифест установки обрезан")?;
    let manifest = parse_install_manifest(raw_manifest, version)?;
    let mut data = Vec::with_capacity(manifest.files.len());
    for file in &manifest.files {
        let end = offset
            .checked_add(file.size)
            .context("Переполнение размера файла комплекта")?;
        let bytes = raw.get(offset..end).context("Файл комплекта обрезан")?;
        verify_digest(bytes, file.size, &file.sha256)
            .with_context(|| format!("Проверка файла {}", file.path))?;
        data.push(bytes);
        offset = end;
    }
    ensure!(offset == raw.len(), "Лишние байты в конце комплекта");
    Ok(ParsedBundle {
        manifest,
        raw_manifest,
        data,
    })
}

impl ParsedBundle<'_> {
    pub(super) fn match_release(&self, release: &ReleaseManifest) -> Result<()> {
        verify_digest(
            self.raw_manifest,
            release.install_manifest.size,
            &release.install_manifest.sha256,
        )?;
        ensure!(
            self.manifest.format == release.format
                && self.manifest.platform == release.platform
                && self.manifest.version == release.version
                && self.manifest.files == release.files,
            "Манифесты установки и выпуска не совпадают"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = "0.3.0-beta.2";

    fn digest(data: &[u8]) -> Digest {
        Digest {
            size: data.len(),
            sha256: format!("{:x}", Sha256::digest(data)),
        }
    }

    fn entry(path: &str, data: &[u8]) -> FileEntry {
        let Digest { size, sha256 } = digest(data);
        FileEntry {
            path: path.to_owned(),
            size,
            sha256,
        }
    }

    fn fixture() -> (InstallManifest, Vec<Vec<u8>>) {
        let mut entries: Vec<_> = ROOT_FILES
            .iter()
            .chain(REQUIRED_ASSETS)
            .copied()
            .chain(["licenses/crate-1.0.0-LICENSE"])
            .map(|path| (entry(path, path.as_bytes()), path.as_bytes().to_vec()))
            .collect();
        entries.sort_unstable_by(|a, b| a.0.path.as_bytes().cmp(b.0.path.as_bytes()));
        let (files, data) = entries.into_iter().unzip();
        (
            InstallManifest {
                format: 2,
                platform: PLATFORM.to_owned(),
                version: VERSION.to_owned(),
                files,
            },
            data,
        )
    }

    fn json(manifest: &InstallManifest) -> Vec<u8> {
        serde_json::to_vec(manifest).unwrap()
    }

    fn encode(manifest: &InstallManifest, data: &[Vec<u8>]) -> Vec<u8> {
        let raw_manifest = json(manifest);
        let mut raw = Vec::new();
        raw.extend_from_slice(MAGIC);
        raw.extend_from_slice(&(raw_manifest.len() as u32).to_le_bytes());
        raw.extend_from_slice(&raw_manifest);
        for bytes in data {
            raw.extend_from_slice(bytes);
        }
        raw
    }

    fn release(manifest: &InstallManifest, data: &[Vec<u8>]) -> ReleaseManifest {
        let raw_manifest = json(manifest);
        let portable = digest(&encode(manifest, data));
        let msi = digest(b"msi");
        ReleaseManifest {
            format: manifest.format,
            platform: manifest.platform.clone(),
            version: manifest.version.clone(),
            install_manifest: digest(&raw_manifest),
            files: manifest.files.clone(),
            artifacts: Artifacts {
                portable: Artifact {
                    name: format!("Axiom-Lightning-Update-{VERSION}-x64.lpkg"),
                    size: portable.size,
                    sha256: portable.sha256,
                },
                msi: Artifact {
                    name: format!("Axiom-Lightning-Setup-{VERSION}-x64.msi"),
                    size: msi.size,
                    sha256: msi.sha256,
                },
            },
        }
    }

    fn add(manifest: &mut InstallManifest, path: &str) {
        manifest.files.push(entry(path, b"data"));
        manifest
            .files
            .sort_unstable_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    }

    #[test]
    fn bundle_and_release_roundtrip_exact_data_and_manifest() -> Result<()> {
        let (manifest, data) = fixture();
        let raw = encode(&manifest, &data);
        let parsed = parse_bundle(&raw, VERSION)?;
        assert_eq!(parsed.manifest, manifest);
        assert_eq!(parsed.raw_manifest, json(&manifest));
        assert_eq!(
            parsed.data,
            data.iter().map(Vec::as_slice).collect::<Vec<_>>()
        );
        let release = release(&manifest, &data);
        let parsed_release = parse_release_manifest(&serde_json::to_vec(&release)?, VERSION)?;
        assert_eq!(parsed_release, release);
        parsed.match_release(&parsed_release)?;
        verify_digest(
            &raw,
            release.artifacts.portable.size,
            &release.artifacts.portable.sha256,
        )?;
        Ok(())
    }

    #[test]
    fn paths_are_relative_ascii_and_confined_to_package() {
        for valid in [
            "axiom-lightning.exe",
            "README.md",
            "plugins/lightning-adblock.json",
            "sdk/examples/sample.json",
            "licenses/toml-1.4.2+spec-1.0.0-LICENSE",
            "resources/img/skip.png",
        ] {
            assert!(validate_path(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            ".",
            "/axiom-lightning.exe",
            "C:/sdk/file",
            "AXIOM-LIGHTNING.EXE",
            "sdk",
            "sdk/",
            "sdk//file",
            "sdk/./file",
            "sdk/../file",
            "sdk/..",
            "sdk/dir\\file",
            "sdk/file:stream",
            "sdk/aux.json",
            "sdk/CON/asset",
            "sdk/nul",
            "sdk/lpt9.md",
            "sdk/COM1",
            "sdk/com0",
            "sdk/file.",
            "sdk/file ",
            "sdk/my file",
            "sdk/file~1.json",
            "sdk/\u{00e9}",
            "sdk/a\0b",
            "sdk/a\nb",
            "plugins/foreign.json",
            "profile/settings.json",
            "release-manifest.json",
            "install-manifest.json",
            "resources/a/b/c/d/e/f/g/h",
            "licenses/nested/LICENSE",
        ] {
            assert!(validate_path(invalid).is_err(), "{invalid}");
        }
        assert!(validate_path(&format!("sdk/{}", "a".repeat(MAX_COMPONENT + 1))).is_err());
        assert!(validate_path(&format!("sdk/{}/{}", "a".repeat(127), "b".repeat(127))).is_err());
    }

    #[test]
    fn rejects_duplicates_collisions_and_unsorted_files() {
        let (manifest, _) = fixture();
        for (a, b) in [
            ("sdk/item.json", "sdk/item.json"),
            ("sdk/Item.json", "sdk/item.json"),
            ("sdk/dir", "sdk/DIR/file"),
            ("sdk/dir/file", "sdk/DIR"),
            ("sdk/Dir/a", "sdk/dir/b"),
        ] {
            let mut changed = manifest.clone();
            add(&mut changed, a);
            add(&mut changed, b);
            assert!(
                parse_install_manifest(&json(&changed), VERSION).is_err(),
                "{a} {b}"
            );
        }
        let mut changed = manifest;
        changed.files.swap(0, 1);
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
    }

    #[test]
    fn rejects_incomplete_payload_and_size_overflows_without_large_allocations() {
        let (manifest, _) = fixture();
        for required in ROOT_FILES
            .iter()
            .chain(REQUIRED_ASSETS)
            .copied()
            .chain(["licenses/crate-1.0.0-LICENSE"])
        {
            let mut changed = manifest.clone();
            changed.files.retain(|f| f.path != required);
            assert!(
                parse_install_manifest(&json(&changed), VERSION).is_err(),
                "{required}"
            );
        }
        let mut changed = manifest.clone();
        changed
            .files
            .iter_mut()
            .find(|f| f.path == "axiom-lightning.exe")
            .unwrap()
            .size = 0;
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());

        let mut changed = manifest.clone();
        changed.files[0].size = 0;
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
        changed.files[0].size = MAX_FILE + 1;
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
        changed.files[0].size = MAX_FILE;
        changed.files[1].size = MAX_FILE;
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());

        let mut changed = manifest;
        for n in changed.files.len()..=MAX_FILES {
            add(&mut changed, &format!("sdk/extra-{n:04}.txt"));
        }
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
    }

    #[test]
    fn rejects_bad_schema_format_and_noncanonical_hashes() {
        let (manifest, _) = fixture();
        let mut value = serde_json::to_value(&manifest).unwrap();
        value["extra"] = serde_json::Value::Bool(true);
        assert!(parse_install_manifest(&serde_json::to_vec(&value).unwrap(), VERSION).is_err());
        let mut value = serde_json::to_value(&manifest).unwrap();
        value["files"][0]["extra"] = serde_json::Value::Bool(true);
        assert!(parse_install_manifest(&serde_json::to_vec(&value).unwrap(), VERSION).is_err());
        for bytes in [
            b"{}".as_slice(),
            b"\xff",
            b"{\"format\":2,\"format\":2}",
            b"",
        ] {
            assert!(parse_install_manifest(bytes, VERSION).is_err());
        }
        assert!(parse_install_manifest(&vec![b' '; MAX_MANIFEST + 1], VERSION).is_err());
        for hash in ["A".repeat(64), "x".repeat(64), "f".repeat(63)] {
            let mut changed = manifest.clone();
            changed.files[0].sha256 = hash;
            assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
        }
    }

    #[test]
    fn rejects_cross_version_platform_and_format() {
        let (manifest, data) = fixture();
        let raw = encode(&manifest, &data);
        assert!(parse_bundle(&raw, "0.3.0-beta.1").is_err());
        let mut changed = manifest.clone();
        changed.version = "00.3.0-beta.2".to_owned();
        assert!(parse_install_manifest(&json(&changed), &changed.version).is_err());
        changed = manifest.clone();
        changed.platform = "linux-x64".to_owned();
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
        changed = manifest;
        changed.format = 1;
        assert!(parse_install_manifest(&json(&changed), VERSION).is_err());
    }

    #[test]
    fn rejects_tampering_trailing_bytes_and_bad_header_lengths() {
        let (manifest, data) = fixture();
        let raw = encode(&manifest, &data);
        for len in [0, 7, 11, 12, raw.len() - 1] {
            assert!(parse_bundle(&raw[..len], VERSION).is_err(), "{len}");
        }
        for len in [0, 1, MAX_MANIFEST as u32 + 1, u32::MAX] {
            let mut changed = raw.clone();
            changed[8..12].copy_from_slice(&len.to_le_bytes());
            assert!(parse_bundle(&changed, VERSION).is_err(), "{len}");
        }
        let mut changed = raw.clone();
        changed[0] ^= 1;
        assert!(parse_bundle(&changed, VERSION).is_err());
        let mut changed = raw.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(parse_bundle(&changed, VERSION).is_err());
        let mut changed = raw;
        changed.push(0);
        assert!(parse_bundle(&changed, VERSION).is_err());
    }

    #[test]
    fn release_checks_artifact_names_bounds_and_identity() {
        let (manifest, data) = fixture();
        let release = release(&manifest, &data);
        let parse = |value: &ReleaseManifest| {
            parse_release_manifest(&serde_json::to_vec(value).unwrap(), VERSION)
        };
        let mut changed = release.clone();
        changed.artifacts.portable.name = "foreign.lpkg".to_owned();
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.artifacts.msi.name = "Axiom-Lightning-Setup-0.3.0-beta.1-x64.msi".to_owned();
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.artifacts.portable.size += 1;
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.artifacts.msi.size = MAX_FILE + 1;
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.install_manifest.size = MAX_MANIFEST + 1;
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.artifacts.msi.sha256 = "F".repeat(64);
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.platform = "windows-arm64".to_owned();
        assert!(parse(&changed).is_err());
        changed = release.clone();
        changed.version = "0.3.0-beta.1".to_owned();
        assert!(parse(&changed).is_err());
        let mut value = serde_json::to_value(&release).unwrap();
        value["artifacts"]["portable"]["extra"] = serde_json::Value::Bool(true);
        assert!(parse_release_manifest(&serde_json::to_vec(&value).unwrap(), VERSION).is_err());
    }

    #[test]
    fn bundle_matches_release_raw_manifest_identity_and_file_entries() {
        let (manifest, data) = fixture();
        let raw = encode(&manifest, &data);
        let parsed = parse_bundle(&raw, VERSION).unwrap();
        let release = release(&manifest, &data);
        let mut changed = release.clone();
        changed.install_manifest.sha256 = "0".repeat(64);
        assert!(parsed.match_release(&changed).is_err());
        changed = release.clone();
        changed.install_manifest.size += 1;
        assert!(parsed.match_release(&changed).is_err());
        changed = release.clone();
        changed.files[0].sha256 = "0".repeat(64);
        assert!(parsed.match_release(&changed).is_err());
        changed = release;
        changed.version = "0.3.0-beta.1".to_owned();
        assert!(parsed.match_release(&changed).is_err());
    }
}
