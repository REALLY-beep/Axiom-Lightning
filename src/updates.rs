//! Update source and publisher identity are part of the binary, never supplied by a site.
mod bundle;
mod cache;
pub(crate) mod companions;
mod http;
pub mod install;
mod msi;
mod signature;
mod transaction;

use crate::view::{Message, Proxy};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cmp::Ordering;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use tao::window::WindowId;

pub const MAX_EXE: usize = 32 * 1024 * 1024;
const REPO: &str = "REALLY-beep/Axiom-Lightning";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 86_400;
#[cfg(test)]
const EXE: &str = "axiom-lightning.exe";
#[cfg(test)]
const SIG: &str = "axiom-lightning.exe.sig";

// Bounds keep tags, MSI asset names and the helper's 1-byte version length
// well below every limit in the update protocol.
const MAX_VERSION_LEN: usize = 64;
const MAX_PRERELEASE_LEN: usize = 56;
const MAX_IDENTIFIER_LEN: usize = 48;
const MAX_IDENTIFIERS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    core: [u32; 3],
    pre: Vec<String>,
}

impl Version {
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.core[0], self.core[1], self.core[2])?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

fn numeric(id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_digit())
}

fn compare_prerelease(a: &[String], b: &[String]) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left, right) in a.iter().zip(b) {
        let order = match (numeric(left), numeric(right)) {
            // Strict parsing rejects leading zeros, so length decides numeric order.
            (true, true) => left
                .len()
                .cmp(&right.len())
                .then_with(|| left.as_bytes().cmp(right.as_bytes())),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => left.as_bytes().cmp(right.as_bytes()),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| compare_prerelease(&self.pre, &other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Strict SemVer: `MAJOR.MINOR.PATCH[-PRERELEASE]`. Build metadata, a leading
/// `v`, whitespace and any other characters are rejected.
pub fn parse_version(s: &str) -> Option<Version> {
    if s.is_empty() || s.len() > MAX_VERSION_LEN || !s.is_ascii() {
        return None;
    }
    let (core, pre) = match s.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (s, None),
    };
    let mut fields = core.split('.');
    let mut nums = [0u32; 3];
    for n in &mut nums {
        let field = fields.next()?;
        if field.is_empty()
            || !field.bytes().all(|b| b.is_ascii_digit())
            || (field.len() > 1 && field.starts_with('0'))
        {
            return None;
        }
        *n = field.parse().ok()?;
    }
    if fields.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(pre) => {
            if pre.is_empty() || pre.len() > MAX_PRERELEASE_LEN {
                return None;
            }
            let mut ids = Vec::new();
            for id in pre.split('.') {
                if ids.len() >= MAX_IDENTIFIERS
                    || id.is_empty()
                    || id.len() > MAX_IDENTIFIER_LEN
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || (numeric(id) && id.len() > 1 && id.starts_with('0'))
                {
                    return None;
                }
                ids.push(id.to_owned());
            }
            ids
        }
    };
    Some(Version { core: nums, pre })
}

/// Release tags may have one optional leading `v`; the version itself never does.
/// Returns the normalized version without `v` and its parsed form.
pub fn parse_tag(tag: &str) -> Option<(&str, Version)> {
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let parsed = parse_version(version)?;
    Some((version, parsed))
}

#[cfg(test)]
pub fn normalize_tag(tag: &str) -> Option<&str> {
    parse_tag(tag).map(|(version, _)| version)
}

fn is_newer(version: &Version) -> bool {
    parse_version(CURRENT).is_some_and(|current| *version > current)
}

/// `s` is a plain version string, never a tag with a leading `v`.
pub fn newer(s: &str) -> bool {
    parse_version(s).is_some_and(|version| is_newer(&version))
}

fn number(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Stable,
    // До 1.0.0 предварительные сборки доступны по умолчанию.
    #[default]
    Beta,
}

impl UpdateChannel {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "stable" => Some(Self::Stable),
            "beta" => Some(Self::Beta),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }

    fn allows(self, version: &Version) -> bool {
        match self {
            Self::Stable => !version.is_prerelease(),
            Self::Beta => true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Preferences {
    pub auto_updates: bool,
    #[serde(default)]
    pub channel: UpdateChannel,
    last_check: u64,
    offered_tag: Option<String>,
    #[serde(default)]
    repair_needed: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto_updates: true,
            channel: UpdateChannel::default(),
            last_check: 0,
            offered_tag: None,
            repair_needed: false,
        }
    }
}

fn offer_allowed(tag: &str, channel: UpdateChannel) -> bool {
    parse_tag(tag).is_some_and(|(_, version)| channel.allows(&version) && is_newer(&version))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: usize,
    state: String,
}

pub(super) const MANIFEST_FILE: &str = "release-manifest.json";
pub(super) const MAX_FRAME: usize = bundle::MAX_BUNDLE + bundle::MAX_MANIFEST + 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PackageKind {
    Msi = 1,
    Portable = 2,
}
impl PackageKind {
    fn from_msi(msi: bool) -> Self {
        if msi { Self::Msi } else { Self::Portable }
    }
    fn limit(self) -> usize {
        match self {
            Self::Msi => MAX_EXE,
            Self::Portable => bundle::MAX_BUNDLE,
        }
    }
    fn domain(self) -> signature::Domain {
        match self {
            Self::Msi => signature::Domain::Msi,
            Self::Portable => signature::Domain::Portable,
        }
    }
}

pub struct Package {
    pub(super) bytes: Vec<u8>,
    pub(super) kind: PackageKind,
    pub(super) signature: Vec<u8>,
    pub version: String,
    pub(super) tag: String,
    pub(super) manifest: Vec<u8>,
    pub(super) manifest_signature: Vec<u8>,
    pub(super) repair: bool,
}

impl Package {
    pub(super) fn validate(&self) -> Result<bundle::ReleaseManifest> {
        let (number, _) = parse_tag(&self.tag).context("Недопустимый тег")?;
        anyhow::ensure!(
            number == self.version
                && if self.repair {
                    number == CURRENT
                } else {
                    newer(number)
                },
            "Недопустимая версия обновления"
        );
        anyhow::ensure!(
            !self.bytes.is_empty()
                && self.bytes.len() <= self.kind.limit()
                && !self.manifest.is_empty()
                && self.manifest.len() <= bundle::MAX_MANIFEST,
            "Недопустимый размер обновления"
        );
        signature::verify_domain(
            &self.manifest,
            &self.version,
            &self.manifest_signature,
            signature::Domain::Manifest,
        )?;
        let release = bundle::parse_release_manifest(&self.manifest, &self.version)?;
        let artifact = match self.kind {
            PackageKind::Portable => &release.artifacts.portable,
            PackageKind::Msi => &release.artifacts.msi,
        };
        bundle::verify_digest(&self.bytes, artifact.size, &artifact.sha256)?;
        signature::verify_domain(
            &self.bytes,
            &self.version,
            &self.signature,
            self.kind.domain(),
        )?;
        match self.kind {
            PackageKind::Portable => {
                let parsed = bundle::parse_bundle(&self.bytes, &self.version)?;
                parsed.match_release(&release)?;
                let index = parsed
                    .manifest
                    .files
                    .iter()
                    .position(|f| f.path == "axiom-lightning.exe")
                    .context("В комплекте нет EXE")?;
                anyhow::ensure!(
                    install::is_x64_exe(parsed.data[index]),
                    "Ожидается Windows x64 EXE"
                );
            }
            PackageKind::Msi => anyhow::ensure!(
                self.bytes
                    .starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
                "Ожидается установщик Windows"
            ),
        }
        Ok(release)
    }

    /// Persistent cache and local helper use the same bounded, versioned frame.
    /// The exact GitHub tag (including leading v) is retained separately.
    pub(super) fn write_frame(&self, mut out: impl std::io::Write) -> Result<()> {
        anyhow::ensure!(
            self.version.len() <= MAX_VERSION_LEN
                && self.tag.len() <= MAX_VERSION_LEN + 1
                && self.signature.len() == 64
                && self.manifest_signature.len() == 64
                && self.manifest.len() <= bundle::MAX_MANIFEST
                && self.bytes.len() <= self.kind.limit(),
            "Недопустимый пакет"
        );
        out.write_all(&[
            0xA2,
            self.kind as u8,
            u8::from(self.repair),
            self.version.len() as u8,
            self.tag.len() as u8,
        ])?;
        out.write_all(&(self.manifest.len() as u32).to_le_bytes())?;
        out.write_all(&(self.bytes.len() as u64).to_le_bytes())?;
        out.write_all(&self.signature)?;
        out.write_all(&self.manifest_signature)?;
        out.write_all(self.version.as_bytes())?;
        out.write_all(self.tag.as_bytes())?;
        out.write_all(&self.manifest)?;
        out.write_all(&self.bytes)?;
        Ok(())
    }

    pub(super) fn read_frame(mut input: impl std::io::Read) -> Result<Self> {
        let mut header = [0u8; 17];
        input.read_exact(&mut header)?;
        anyhow::ensure!(
            header[0] == 0xA2 && header[2] <= 1,
            "Неверный протокол обновления"
        );
        let kind = match header[1] {
            1 => PackageKind::Msi,
            2 => PackageKind::Portable,
            _ => anyhow::bail!("Неверный тип комплекта"),
        };
        let repair = header[2] == 1;
        let vlen = header[3] as usize;
        let tlen = header[4] as usize;
        let mlen = u32::from_le_bytes(header[5..9].try_into().unwrap()) as usize;
        let plen = usize::try_from(u64::from_le_bytes(header[9..17].try_into().unwrap()))?;
        anyhow::ensure!(
            (1..=MAX_VERSION_LEN).contains(&vlen)
                && (1..=MAX_VERSION_LEN + 1).contains(&tlen)
                && (1..=bundle::MAX_MANIFEST).contains(&mlen)
                && (1..=kind.limit()).contains(&plen),
            "Неверный размер комплекта"
        );
        let mut take = |len| -> Result<Vec<u8>> {
            let mut bytes = vec![0u8; len];
            input.read_exact(&mut bytes)?;
            Ok(bytes)
        };
        let package = Self {
            kind,
            repair,
            signature: take(64)?,
            manifest_signature: take(64)?,
            version: String::from_utf8(take(vlen)?)?,
            tag: String::from_utf8(take(tlen)?)?,
            manifest: take(mlen)?,
            bytes: take(plen)?,
        };
        anyhow::ensure!(input.read(&mut [0u8; 1])? == 0, "Лишние данные комплекта");
        package.validate()?;
        Ok(package)
    }
}

pub enum Outcome {
    Empty,
    Current,
    Available(String),
    Ready(Package),
    Error(&'static str),
}

fn names(v: &str, msi: bool) -> (String, String) {
    let file = if msi {
        format!("Axiom-Lightning-Setup-{v}-x64.msi")
    } else {
        format!("Axiom-Lightning-Update-{v}-x64.lpkg")
    };
    let sig = format!("{file}.sig");
    (file, sig)
}

fn manifest_names(v: &str) -> (String, String) {
    let file = format!("Axiom-Lightning-Update-{v}-x64.manifest.json");
    let sig = format!("{file}.sig");
    (file, sig)
}

fn has_uploaded(item: &Release, name: &str, valid: impl Fn(usize) -> bool) -> bool {
    // Duplicate same-name assets are ambiguous and cannot select a candidate.
    let mut matched = item.assets.iter().filter(|a| a.name == name);
    matched
        .next()
        .is_some_and(|a| a.state == "uploaded" && valid(a.size))
        && matched.next().is_none()
}

fn complete(item: &Release, msi: bool, version: &str) -> bool {
    let (file, sig) = names(version, msi);
    let (manifest, manifest_sig) = manifest_names(version);
    has_uploaded(item, &sig, |size| size == 64)
        && has_uploaded(item, &file, |size| {
            (1..=PackageKind::from_msi(msi).limit()).contains(&size)
        })
        && has_uploaded(item, &manifest_sig, |size| size == 64)
        && has_uploaded(item, &manifest, |size| {
            (1..=bundle::MAX_MANIFEST).contains(&size)
        })
}

/// Select only a complete signed whole-package release. A repair may offer
/// the running exact version even if it is a prerelease on Stable.
fn inspect_version(raw: &[u8], msi: bool, channel: UpdateChannel, repair: bool) -> Result<Outcome> {
    let releases: Vec<Release> = serde_json::from_slice(raw)?;
    if releases.is_empty() {
        return Ok(if repair {
            Outcome::Error("Полный комплект текущей версии пока недоступен.")
        } else {
            Outcome::Empty
        });
    }
    let current = parse_version(CURRENT).context("Некорректная текущая версия")?;
    let mut best: Option<(Version, &str)> = None;
    let mut incomplete = false;
    for item in &releases {
        if item.draft {
            continue;
        }
        let Some((version, parsed)) = parse_tag(&item.tag_name) else {
            continue;
        };
        let same_repair = repair && parsed == current;
        if !same_repair
            && (!channel.allows(&parsed)
                || (channel == UpdateChannel::Stable && item.prerelease)
                || parsed <= current)
        {
            continue;
        }
        if !complete(item, msi, version) {
            incomplete = true;
            continue;
        }
        if best.as_ref().is_none_or(|(top, _)| parsed > *top) {
            best = Some((parsed, item.tag_name.as_str()));
        }
    }
    Ok(match best {
        Some((_, tag)) => Outcome::Available(tag.to_owned()),
        None if repair => {
            Outcome::Error("Полный подписанный комплект текущей версии пока недоступен.")
        }
        None if incomplete => {
            Outcome::Error("Новый выпуск ещё не содержит полный подписанный комплект.")
        }
        None => Outcome::Current,
    })
}

#[cfg(test)]
fn inspect(raw: &[u8], msi: bool, channel: UpdateChannel) -> Result<Outcome> {
    inspect_version(raw, msi, channel, false)
}

fn check(msi: bool, channel: UpdateChannel, repair: bool) -> Result<Outcome> {
    match http::get(
        &format!("/repos/{REPO}/releases?per_page=30"),
        1024 * 1024,
        true,
    )? {
        Some(bytes) => inspect_version(&bytes, msi, channel, repair),
        None if repair => Ok(Outcome::Error(
            "Полный комплект текущей версии пока недоступен.",
        )),
        None => Ok(Outcome::Empty),
    }
}

/// Builds a download path from the re-validated tag and a safe file name.
/// The raw tag never reaches the URL unchecked.
fn download_url(tag: &str, file: &str) -> Result<String> {
    let (normalized, _) = parse_tag(tag).context("Недопустимый тег обновления")?;
    let prefix = if tag.starts_with('v') { "v" } else { "" };
    let safe_file = !file.is_empty()
        && file.len() <= 128
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if !safe_file
        || !normalized
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        anyhow::bail!("Недопустимый путь загрузки обновления");
    }
    Ok(format!(
        "/{REPO}/releases/download/{prefix}{normalized}/{file}"
    ))
}

fn fetch_asset(url: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    match http::get(url, limit, false) {
        Ok(result) => Ok(result),
        // A removed or renamed release asset answers 404 on github.com.
        Err(err) if err.to_string() == "GitHub HTTP 404" => Ok(None),
        Err(err) => Err(err),
    }
}

fn allowed_for(tag: &str, channel: UpdateChannel, repair: bool) -> bool {
    (repair && parse_tag(tag).is_some_and(|(v, _)| v == CURRENT)) || offer_allowed(tag, channel)
}

fn download_kind(tag: &str, msi: bool, channel: UpdateChannel, repair: bool) -> Result<Outcome> {
    let Some((version, _)) = parse_tag(tag) else {
        return Ok(Outcome::Error("Недопустимый тег обновления."));
    };
    if !allowed_for(tag, channel, repair) {
        return Ok(Outcome::Error(
            "Эта версия недоступна для выбранного канала.",
        ));
    }
    let kind = PackageKind::from_msi(msi);
    let (manifest_name, manifest_sig_name) = manifest_names(version);
    let Some(manifest_signature) = fetch_asset(&download_url(tag, &manifest_sig_name)?, 64)? else {
        return Ok(Outcome::Error(
            "В выпуске нет подписи манифеста обновления.",
        ));
    };
    let Some(manifest) = fetch_asset(&download_url(tag, &manifest_name)?, bundle::MAX_MANIFEST)?
    else {
        return Ok(Outcome::Error(
            "В выпуске нет подписанного манифеста комплекта.",
        ));
    };
    if signature::verify_domain(
        &manifest,
        version,
        &manifest_signature,
        signature::Domain::Manifest,
    )
    .is_err()
    {
        return Ok(Outcome::Error(
            "Подпись манифеста не прошла проверку. Установка заблокирована.",
        ));
    }
    let Ok(release) = bundle::parse_release_manifest(&manifest, version) else {
        return Ok(Outcome::Error(
            "Неверный манифест комплекта. Установка заблокирована.",
        ));
    };
    let (file, sig) = names(version, msi);
    let Some(signature) = fetch_asset(&download_url(tag, &sig)?, 64)? else {
        return Ok(Outcome::Error("В выпуске нет подписи полного комплекта."));
    };
    let artifact = match kind {
        PackageKind::Msi => &release.artifacts.msi,
        PackageKind::Portable => &release.artifacts.portable,
    };
    let Some(bytes) = fetch_asset(&download_url(tag, &file)?, artifact.size)? else {
        return Ok(Outcome::Error("В выпуске нет полного пакета обновления."));
    };
    let package = Package {
        kind,
        bytes,
        signature,
        version: version.to_owned(),
        tag: tag.to_owned(),
        manifest,
        manifest_signature,
        repair: version == CURRENT,
    };
    if package.validate().is_err() {
        return Ok(Outcome::Error(
            "Подпись, контрольные суммы или формат комплекта не прошли проверку.",
        ));
    }
    Ok(Outcome::Ready(package))
}

#[cfg(test)]
fn download(tag: &str, msi: bool, channel: UpdateChannel) -> Result<Outcome> {
    download_kind(tag, msi, channel, false)
}

// No installation here: signed manifest and payload must both verify first.
fn prepare(
    root: &std::path::Path,
    retry: Option<String>,
    previous: Option<String>,
    channel: UpdateChannel,
    repair: bool,
    send: impl Fn(Outcome) -> bool,
) -> Outcome {
    let Ok(msi) = msi::installed_here() else {
        return Outcome::Error(msi::LOCATION_ERROR);
    };
    let kind = PackageKind::from_msi(msi);
    // A verified cached package can survive an offline restart. If cache is
    // absent or damaged, re-query the release list, not a guessed plain tag.
    if let Some(tag) = retry.as_deref()
        && allowed_for(tag, channel, repair)
        && let Some(package) = cache::load(root, tag, kind, repair)
    {
        return Outcome::Ready(package);
    }
    let tag = match check(msi, channel, repair) {
        Ok(Outcome::Available(tag)) => {
            if !send(Outcome::Available(tag.clone())) {
                return Outcome::Error("Проверка остановлена.");
            }
            tag
        }
        Ok(result) => return result,
        Err(_) => {
            if let Some(tag) = previous.or(retry)
                && allowed_for(&tag, channel, repair)
                && let Some(pkg) = cache::load(root, &tag, kind, repair)
            {
                return Outcome::Ready(pkg);
            }
            return Outcome::Error(
                "Не удалось проверить GitHub. Проверьте подключение и повторите попытку.",
            );
        }
    };
    if let Some(package) = cache::load(root, &tag, kind, repair) {
        return Outcome::Ready(package);
    }
    let result = download_kind(&tag, msi, channel, repair).unwrap_or(Outcome::Error(
        "Не удалось скачать полный комплект. Повторите попытку.",
    ));
    if let Outcome::Ready(package) = &result {
        let _ = cache::store(root, package);
    }
    result
}

pub struct Updater {
    pub prefs: Preferences,
    pub package: Option<Package>,
    status: &'static str,
    error: Option<&'static str>,
    busy: bool,
    // A channel switch invalidates every result of the current worker,
    // even when its version tag is also valid in the new channel.
    discard_job: bool,
    enabled: bool,
    resume: bool,
    root: std::path::PathBuf,
}

struct Job {
    retry: Option<String>,
    previous: Option<String>,
    channel: UpdateChannel,
    repair: bool,
}

impl Updater {
    pub fn new(mut prefs: Preferences, profile: &crate::profile::Profile) -> Self {
        let enabled = !profile.private
            && signature::configured()
            && std::env::var_os("LIGHTNING_NO_UPDATES").is_none();
        let updated = enabled
            && prefs
                .offered_tag
                .as_deref()
                .is_some_and(|t| number(t) == CURRENT);
        // The v1 EXE bridge cannot install a v2 container itself. Preserve
        // a durable same-version repair requirement and fetch the full
        // signed artifact through the normal confirmed install flow.
        let install_root = std::env::current_exe().ok();
        let install_root = install_root.as_deref().and_then(std::path::Path::parent);
        let health_pending = enabled && install_root.is_some_and(install::msi_repair_pending);
        let check_current_layout = enabled && (updated || prefs.repair_needed || health_pending);
        if check_current_layout {
            let complete =
                !health_pending && install_root.is_some_and(install::installed_manifest_current);
            if complete {
                prefs.repair_needed = false;
                prefs.offered_tag = None;
                cache::clear(&profile.root);
            } else if !prefs.repair_needed {
                prefs.repair_needed = true;
                prefs.offered_tag = None;
                prefs.last_check = 0;
                cache::clear(&profile.root);
            }
        }
        if !prefs
            .offered_tag
            .as_deref()
            .is_some_and(|t| allowed_for(t, prefs.channel, prefs.repair_needed))
        {
            if enabled && prefs.offered_tag.is_some() {
                cache::clear(&profile.root);
            }
            prefs.offered_tag = None;
        }
        let resume = enabled && prefs.offered_tag.is_some();
        let status = if !enabled {
            "В этой сборке или среде обновления отключены."
        } else if prefs.repair_needed && !resume {
            "Нужно завершить обновление полного комплекта. Нажмите «Проверить сейчас»."
        } else if updated && !prefs.repair_needed {
            "Полный комплект обновлён."
        } else if resume {
            "Есть новая версия."
        } else if prefs.last_check == 0 {
            "Проверка ещё не выполнялась."
        } else {
            "Можно проверить наличие обновлений вручную."
        };
        Self {
            prefs,
            package: None,
            status,
            error: None,
            busy: false,
            discard_job: false,
            enabled,
            resume,
            root: profile.root.clone(),
        }
    }

    pub fn automatic_in(&self) -> Option<u64> {
        if !self.enabled || !self.prefs.auto_updates || self.busy {
            return None;
        }
        Some(if self.resume {
            0
        } else {
            delay(self.prefs.last_check, now())
        })
    }
    pub fn state(&self) -> serde_json::Value {
        json!({"type":"updates","current":CURRENT,"automatic":self.prefs.auto_updates,
            "channel":self.prefs.channel.as_str(),
            "last":self.prefs.last_check, "status":self.status, "enabled":self.enabled,
            "version":self.prefs.offered_tag.as_deref().map(number), "busy":self.busy,
            "ready":self.package.is_some(),"error":self.error,"repair":self.prefs.repair_needed})
    }

    /// Switches the channel and drops any offer, package and cache from the
    /// previous channel. Returns true when the channel actually changed.
    pub fn set_channel(&mut self, channel: UpdateChannel) -> bool {
        if self.prefs.channel == channel {
            return false;
        }
        self.prefs.channel = channel;
        self.discard_job = self.busy;
        self.prefs.offered_tag = None;
        self.package = None;
        self.resume = false;
        self.error = None;
        cache::clear(&self.root);
        if self.enabled && !self.busy {
            self.status = "Канал обновлений изменён. Можно проверить наличие обновлений вручную.";
        }
        true
    }

    fn reset_stale(&mut self) {
        self.busy = false;
        self.prefs.offered_tag = None;
        self.package = None;
        self.resume = false;
        cache::clear(&self.root);
        self.status = "Предложение обновления устарело. Проверьте обновления снова.";
    }

    fn begin(&mut self, fetch: bool) -> Option<Job> {
        if !self.enabled || self.busy || (fetch && self.package.is_some()) {
            return None;
        }
        let (retry, previous);
        if fetch {
            let tag = self.prefs.offered_tag.clone()?;
            if !allowed_for(&tag, self.prefs.channel, self.prefs.repair_needed) {
                self.reset_stale();
                return None;
            }
            self.status = "Проверяем пакет обновления…";
            retry = Some(tag);
            previous = None;
        } else {
            // Manual and scheduled checks run immediately, regardless of the
            // 24h automatic delay. The old offer is cleared; the cache remains
            // as a fallback if GitHub cannot be reached.
            previous = self.prefs.offered_tag.take();
            self.status = "Проверяем GitHub Releases…";
            self.prefs.last_check = now();
            retry = None;
        }
        self.package = None;
        self.resume = false;
        self.error = None;
        self.busy = true;
        Some(Job {
            retry,
            previous,
            channel: self.prefs.channel,
            repair: self.prefs.repair_needed,
        })
    }

    pub fn automatic(&mut self, id: WindowId, proxy: Proxy) {
        let resume = self.resume && delay(self.prefs.last_check, now()) > 0;
        self.start(id, proxy, resume);
    }
    pub fn start(&mut self, id: WindowId, proxy: Proxy, fetch: bool) {
        let Some(job) = self.begin(fetch) else {
            return;
        };
        let root = self.root.clone();
        let result = std::thread::Builder::new()
            .name("lightning-update".into())
            .spawn(move || {
                let send = |event| proxy.send_event((id, Message::Update(event))).is_ok();
                let result = prepare(
                    &root,
                    job.retry,
                    job.previous,
                    job.channel,
                    job.repair,
                    send,
                );
                send(result);
            });
        if result.is_err() {
            self.finish(Outcome::Error("Не удалось начать проверку."));
        }
    }
    pub fn install_error(&mut self) {
        self.error = Some("install");
        self.status = "Обновление не установлено. Закройте другие профили и проверьте доступ к папке браузера.";
    }
    pub fn finish(&mut self, result: Outcome) {
        if self.discard_job {
            // Available is an intermediate message; the worker may still
            // write its cache before Ready/Error. Keep busy until that final
            // message, and clear stale data again once it arrives.
            let pending = matches!(result, Outcome::Available(_));
            self.reset_stale();
            self.error = None;
            self.busy = pending;
            self.discard_job = pending;
            return;
        }
        self.busy = matches!(result, Outcome::Available(_));
        self.error = None;
        match result {
            Outcome::Empty => {
                self.prefs.offered_tag = None;
                cache::clear(&self.root);
                self.status = "Публичных релизов пока нет.";
            }
            Outcome::Current => {
                self.prefs.offered_tag = None;
                cache::clear(&self.root);
                self.status = "Установлена актуальная версия.";
            }
            Outcome::Available(tag)
                if allowed_for(&tag, self.prefs.channel, self.prefs.repair_needed) =>
            {
                self.prefs.offered_tag = Some(tag);
                self.status = "Скачиваем обновление и проверяем подпись…";
            }
            Outcome::Available(_) => {
                // Stale offer from a check started before a channel switch.
                // Keep busy: the same worker is still downloading and will
                // send Ready or Error next.
                self.prefs.offered_tag = None;
                cache::clear(&self.root);
                self.status = "Предложение обновления устарело. Проверьте обновления снова.";
            }
            Outcome::Ready(pkg)
                if allowed_for(&pkg.tag, self.prefs.channel, self.prefs.repair_needed) =>
            {
                self.prefs.offered_tag = Some(pkg.tag.clone());
                self.package = Some(pkg);
                self.status = "Подпись проверена. Можно перезапустить браузер.";
            }
            Outcome::Ready(_) => {
                self.reset_stale();
            }
            Outcome::Error(text) => {
                self.error = Some(if self.prefs.offered_tag.is_some() {
                    "download"
                } else {
                    "check"
                });
                self.status = text;
            }
        }
    }
}
fn delay(last: u64, current: u64) -> u64 {
    if last == 0 || last > current {
        0
    } else {
        DAY.saturating_sub(current - last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Construct offers relative to the compiled build, so bumping Cargo's
    // beta number (or reaching a stable release) cannot silently turn an
    // expected upgrade into a stale or equal version. Fixed literal tags
    // below still exercise parsing, wire names and historical compatibility.
    fn future_version(patch_offset: u32, suffix: &str) -> String {
        assert!(patch_offset > 0);
        let [major, minor, patch] = parse_version(CURRENT).unwrap().core;
        let patch = patch
            .checked_add(patch_offset)
            .expect("test version has a next patch");
        format!("{major}.{minor}.{patch}{suffix}")
    }
    fn future_tag(patch_offset: u32, suffix: &str) -> String {
        format!("v{}", future_version(patch_offset, suffix))
    }

    fn dummy_package(version: &str) -> Package {
        Package {
            bytes: vec![1, 2, 3],
            kind: PackageKind::Portable,
            signature: vec![0; 64],
            version: version.into(),
            tag: format!("v{version}"),
            manifest: vec![1],
            manifest_signature: vec![0; 64],
            repair: false,
        }
    }

    fn test_updater(root: &std::path::Path, prefs: Preferences) -> Updater {
        Updater {
            prefs,
            package: None,
            status: "Проверено.",
            error: None,
            busy: false,
            discard_job: false,
            enabled: true,
            resume: false,
            root: root.to_owned(),
        }
    }

    fn uploaded(name: &str, size: usize) -> serde_json::Value {
        json!({"name": name, "size": size, "state": "uploaded"})
    }
    fn exe_assets() -> Vec<serde_json::Value> {
        vec![uploaded(EXE, 20000), uploaded(SIG, 64)]
    }
    fn msi_assets(version: &str) -> Vec<serde_json::Value> {
        let (file, sig) = names(version, true);
        vec![uploaded(&file, 20000), uploaded(&sig, 64)]
    }
    fn release(
        tag: &str,
        prerelease: bool,
        mut assets: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        // Old test helpers name the EXE pair as placeholders; map these to
        // the portable package pair for v2 selection tests.
        let version = number(tag);
        let (file, sig) = names(version, false);
        for asset in &mut assets {
            if asset["name"] == EXE {
                asset["name"] = json!(file);
            } else if asset["name"] == SIG {
                asset["name"] = json!(sig);
            }
        }
        let (file, sig) = manifest_names(version);
        assets.extend([uploaded(&file, 256), uploaded(&sig, 64)]);
        json!({"tag_name": tag, "draft": false, "prerelease": prerelease, "assets": assets})
    }
    fn inspect_list(releases: &[serde_json::Value], msi: bool, channel: UpdateChannel) -> Outcome {
        inspect(&serde_json::to_vec(releases).unwrap(), msi, channel).unwrap()
    }
    fn available(outcome: &Outcome) -> Option<&str> {
        match outcome {
            Outcome::Available(tag) => Some(tag),
            _ => None,
        }
    }

    #[test]
    fn parses_strict_semver_and_rejects_junk() {
        let valid = [
            ("0.0.0", false),
            ("0.2.2", false),
            ("10.20.300", false),
            ("0.3.0-beta", true),
            ("0.3.0-beta.1", true),
            ("0.3.0-beta.2", true),
            ("0.3.0-rc.1", true),
            ("0.3.0-alpha-1.beta-2", true),
            ("1.0.0-0", true),
            ("1.0.0-0a", true),
            ("1.0.0-alpha.1v", true),
            ("1.0.0-x.7.z.92", true),
        ];
        for (text, prerelease) in valid {
            let version = parse_version(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(version.to_string(), text);
            assert_eq!(version.is_prerelease(), prerelease);
            assert_eq!(normalize_tag(text), Some(text));
            assert_eq!(normalize_tag(&format!("v{text}")), Some(text));
            let tag = format!("v{text}");
            let (normalized, tagged) = parse_tag(&tag).unwrap();
            assert_eq!(normalized, text);
            assert_eq!(tagged, version);
        }
        assert!(parse_version("v0.3.0").is_none());
        assert!(parse_tag("v0.3.0").is_some());
        let invalid = [
            "",
            " ",
            "V0.3.0",
            "0.3",
            "0.3.0.1",
            ".0.3.0",
            "0.3.0.",
            "0..3.0",
            "00.3.0",
            "0.03.0",
            "0.3.00",
            "0.3.-1",
            "+0.3.0",
            "0.3.0+meta",
            "0.3.0-beta+1",
            "0.3.0-",
            "0.3.0-.1",
            "0.3.0-beta.",
            "0.3.0-beta..1",
            "0.3.0-01",
            "0.3.0-alpha.01",
            "0.3.0-beta 1",
            " 0.3.0",
            "0.3.0\n",
            "0.3.0-beta/1",
            "0.3.0/../1",
            "0.3.0\\1",
            "0.3.0-beta_1",
            "0.3.0-beta!",
            "vv0.3.0",
            "v",
            "0.3.0-beta.1 ",
            "0.3.0-ä",
            "4294967296.0.0",
        ];
        for bad in invalid {
            assert!(parse_version(bad).is_none(), "{bad}");
            assert!(parse_tag(bad).is_none(), "{bad}");
        }
        assert!(parse_tag("v0.3.0-beta.1/extra").is_none());
        // Length and identifier-count bounds.
        let long_id = format!("1.0.0-{}", "a".repeat(MAX_IDENTIFIER_LEN + 1));
        assert!(parse_version(&long_id).is_none());
        let max_id = format!("1.0.0-{}", "a".repeat(MAX_IDENTIFIER_LEN));
        assert_eq!(parse_version(&max_id).unwrap().to_string(), max_id);
        let long_pre = format!("0.0.0-{}", "a".repeat(MAX_PRERELEASE_LEN + 1));
        assert!(parse_version(&long_pre).is_none());
        let ids = ["a"; MAX_IDENTIFIERS + 1].join(".");
        assert!(parse_version(&format!("0.0.0-{ids}")).is_none());
        let max_ids = ["a"; MAX_IDENTIFIERS].join(".");
        assert!(parse_version(&format!("0.0.0-{max_ids}")).is_some());
    }

    #[test]
    fn semver_ordering_and_newer() {
        let ordered = [
            "0.2.2-alpha",
            "0.2.2",
            "0.2.3-beta.1",
            "0.2.3-beta.2",
            "0.2.3-beta.11",
            "0.2.3-rc.1",
            "0.2.3",
            "0.3.0-1",
            "0.3.0-2",
            "0.3.0-10",
            "0.3.0-alpha",
            "0.3.0-alpha.1",
            "0.3.0-alpha.beta",
            "0.3.0-beta",
            "0.3.0-beta.2",
            "0.3.0-beta.11",
            "0.3.0-rc.1",
            "0.3.0",
            "0.3.1",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            let left = parse_version(pair[0]).unwrap();
            let right = parse_version(pair[1]).unwrap();
            assert!(left < right, "{} < {}", pair[0], pair[1]);
            assert_eq!(left.cmp(&right), Ordering::Less);
        }
        assert_eq!(
            parse_version("0.3.0-beta.1").cmp(&parse_version("0.3.0-beta.1")),
            Ordering::Equal
        );
        for good in [
            future_version(1, "-beta.1"),
            future_version(1, "-rc.1"),
            future_version(1, ""),
            future_version(2, ""),
        ] {
            assert!(newer(&good), "{good}");
        }
        let current = parse_version(CURRENT).unwrap();
        if current.is_prerelease() {
            let [major, minor, patch] = current.core;
            assert!(newer(&format!("{major}.{minor}.{patch}")));
        }
        for bad in [
            CURRENT,
            "0.3.0-beta.1",
            "0.3.0-alpha.1",
            "0.2.2",
            "0.2.1",
            "0.3",
            "0.3.0-01",
            "0.3.0+meta",
            "v0.3.0",
            "0.3.0-beta.1/../../evil",
            "0.3.0 ",
        ] {
            assert!(!newer(bad), "{bad}");
        }
    }

    #[test]
    fn channel_parsing_and_offer_rules() {
        assert_eq!(UpdateChannel::default(), UpdateChannel::Beta);
        assert_eq!(UpdateChannel::parse("stable"), Some(UpdateChannel::Stable));
        assert_eq!(UpdateChannel::parse("beta"), Some(UpdateChannel::Beta));
        assert_eq!(UpdateChannel::Stable.as_str(), "stable");
        assert_eq!(UpdateChannel::Beta.as_str(), "beta");
        for bad in ["", "Stable", "BETA", "nightly", " stable", "beta "] {
            assert!(UpdateChannel::parse(bad).is_none(), "{bad}");
        }
        assert!(offer_allowed(
            &future_tag(1, "-beta.1"),
            UpdateChannel::Beta
        ));
        assert!(offer_allowed(
            &future_version(1, "-beta.1"),
            UpdateChannel::Beta
        ));
        assert!(!offer_allowed(
            &future_tag(1, "-beta.1"),
            UpdateChannel::Stable
        ));
        assert!(!offer_allowed(CURRENT, UpdateChannel::Beta));
        assert!(!offer_allowed(CURRENT, UpdateChannel::Stable));
        assert!(offer_allowed(&future_tag(1, ""), UpdateChannel::Stable));
        assert!(offer_allowed(&future_tag(1, ""), UpdateChannel::Beta));
        assert!(!offer_allowed("v0.2.1", UpdateChannel::Beta));
        assert!(!offer_allowed("v9.9.9/../../evil", UpdateChannel::Beta));
    }

    #[test]
    fn release_list_selects_by_channel_and_version() {
        let beta1 = release(&future_tag(2, "-beta.1"), true, exe_assets());
        let beta2 = release(&future_tag(2, "-beta.2"), true, exe_assets());
        let rc1 = release(&future_tag(2, "-rc.1"), true, exe_assets());
        let stable = release(&future_tag(2, ""), false, exe_assets());

        assert!(matches!(
            inspect_list(&[], false, UpdateChannel::Beta),
            Outcome::Empty
        ));
        assert!(matches!(
            inspect_list(&[], true, UpdateChannel::Stable),
            Outcome::Empty
        ));

        // Beta accepts prereleases and picks the highest SemVer, not list order.
        let list = [beta2.clone(), stable.clone(), beta1.clone(), rc1.clone()];
        assert_eq!(
            available(&inspect_list(&list, false, UpdateChannel::Beta)),
            Some(future_tag(2, "").as_str())
        );
        let list = [rc1.clone(), beta1.clone(), beta2.clone()];
        assert_eq!(
            available(&inspect_list(&list, false, UpdateChannel::Beta)),
            Some(future_tag(2, "-rc.1").as_str())
        );
        // Numeric identifiers compare numerically: beta.10 > beta.2 > beta.1.
        let list = [
            release(&future_tag(2, "-beta.1"), true, exe_assets()),
            release(&future_tag(2, "-beta.10"), true, exe_assets()),
            release(&future_tag(2, "-beta.2"), true, exe_assets()),
        ];
        assert_eq!(
            available(&inspect_list(&list, false, UpdateChannel::Beta)),
            Some(future_tag(2, "-beta.10").as_str())
        );

        // Stable ignores prerelease flags and prerelease version tags alike.
        assert!(matches!(
            inspect_list(&[beta2.clone(), rc1.clone()], false, UpdateChannel::Stable),
            Outcome::Current
        ));
        let disguised = release(&future_tag(2, "-rc.1"), false, exe_assets());
        assert!(matches!(
            inspect_list(&[disguised], false, UpdateChannel::Stable),
            Outcome::Current
        ));
        let flagged = release(&future_tag(2, ""), true, exe_assets());
        assert!(matches!(
            inspect_list(std::slice::from_ref(&flagged), false, UpdateChannel::Stable),
            Outcome::Current
        ));
        assert_eq!(
            available(&inspect_list(
                &[flagged, stable.clone()],
                false,
                UpdateChannel::Stable
            )),
            Some(future_tag(2, "").as_str())
        );
        let patch = release(&future_tag(1, ""), false, exe_assets());
        assert_eq!(
            available(&inspect_list(
                &[beta2.clone(), patch.clone()],
                false,
                UpdateChannel::Stable
            )),
            Some(future_tag(1, "").as_str())
        );
        assert_eq!(
            available(&inspect_list(
                &[patch, beta2.clone()],
                false,
                UpdateChannel::Beta
            )),
            Some(future_tag(2, "-beta.2").as_str())
        );
        // Tags without a leading v are valid, and the original tag is returned.
        let plain = release(&future_version(2, "-rc.2"), true, exe_assets());
        assert_eq!(
            available(&inspect_list(&[plain], false, UpdateChannel::Beta)),
            Some(future_version(2, "-rc.2").as_str())
        );
    }

    #[test]
    fn drafts_invalid_tags_and_old_versions_are_ignored() {
        let mut draft = release(&future_tag(1, ""), false, exe_assets());
        draft["draft"] = json!(true);
        let mut draft_beta = release(&future_tag(1, "-beta.1"), true, exe_assets());
        draft_beta["draft"] = json!(true);
        let invalid_tags = [
            "v9.0.0/../../evil",
            "v9.0.0 ",
            "v9.0.0\n",
            "v9.0.0+build",
            "vv9.0.0",
            "V9.0.0",
            "9.0.0-beta.01",
            "9.0.0-beta/1",
            "release-9.0.0",
            "9.0",
        ];
        let mut list = vec![draft, draft_beta];
        list.extend(
            invalid_tags
                .into_iter()
                .map(|tag| release(tag, true, msi_assets("9.0.0"))),
        );
        list.push(release(CURRENT, false, exe_assets()));
        list.push(release("v0.2.1", false, exe_assets()));
        list.push(release("v0.2.2-rc.1", true, exe_assets()));
        for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
            for msi in [false, true] {
                assert!(matches!(
                    inspect_list(&list, msi, channel),
                    Outcome::Current
                ));
            }
        }
    }

    #[test]
    fn incomplete_newer_releases_are_skipped_for_older_valid_ones() {
        let incomplete_sig = vec![uploaded(EXE, 20000), uploaded(SIG, 63)];
        let mut incomplete_state = exe_assets();
        incomplete_state[0]["state"] = json!("starter");
        let bad_target = vec![uploaded(EXE, 0), uploaded(SIG, 64)];
        let too_big = vec![uploaded(EXE, bundle::MAX_BUNDLE + 1), uploaded(SIG, 64)];
        let list = [
            release(
                &future_tag(2, "-beta.2"),
                true,
                msi_assets(&future_version(2, "-beta.2")),
            ),
            release(&future_tag(2, "-beta.1"), true, incomplete_sig.clone()),
            release(&future_tag(2, "-alpha.1"), true, incomplete_state.clone()),
            release(&future_tag(2, "-rc.1"), true, bad_target.clone()),
            release(&future_tag(3, "-beta.1"), true, too_big.clone()),
            release(&future_tag(1, "-beta.1"), true, exe_assets()),
            release(CURRENT, true, exe_assets()),
        ];
        assert_eq!(
            available(&inspect_list(&list, false, UpdateChannel::Beta)),
            Some(future_tag(1, "-beta.1").as_str())
        );
        assert_eq!(
            available(&inspect_list(&list, true, UpdateChannel::Beta)),
            Some(future_tag(2, "-beta.2").as_str())
        );
        let all_bad_for_exe = [
            release(&future_tag(3, "-beta.1"), true, too_big),
            release(
                &future_tag(2, "-beta.2"),
                true,
                msi_assets(&future_version(2, "-beta.2")),
            ),
            release(&future_tag(2, "-rc.1"), true, bad_target),
            release(&future_tag(2, "-beta.1"), true, incomplete_sig),
        ];
        assert!(matches!(
            inspect_list(&all_bad_for_exe, false, UpdateChannel::Beta),
            Outcome::Error(_)
        ));
        assert!(matches!(
            inspect_list(
                &[release(&future_tag(2, ""), false, vec![])],
                false,
                UpdateChannel::Stable
            ),
            Outcome::Error(_)
        ));
    }

    #[test]
    fn strict_release_assets() {
        // A JSON array is required; a single release object is rejected.
        let single = release(&future_tag(1, ""), false, exe_assets());
        assert!(inspect(single.to_string().as_bytes(), false, UpdateChannel::Stable).is_err());
        assert!(inspect(b"not json", false, UpdateChannel::Beta).is_err());

        let exe_release = [release(&future_tag(1, ""), false, exe_assets())];
        assert_eq!(
            available(&inspect_list(&exe_release, false, UpdateChannel::Stable)),
            Some(future_tag(1, "").as_str())
        );
        assert_eq!(
            available(&inspect_list(&exe_release, false, UpdateChannel::Beta)),
            Some(future_tag(1, "").as_str())
        );
        assert!(matches!(
            inspect_list(&exe_release, true, UpdateChannel::Stable),
            Outcome::Error(_)
        ));
        let setup = [release(
            &future_tag(1, ""),
            false,
            msi_assets(&future_version(1, "")),
        )];
        assert!(matches!(
            inspect_list(&setup, false, UpdateChannel::Stable),
            Outcome::Error(_)
        ));
        assert_eq!(
            available(&inspect_list(&setup, true, UpdateChannel::Stable)),
            Some(future_tag(1, "").as_str())
        );
        let current = [release(CURRENT, false, exe_assets())];
        assert!(matches!(
            inspect_list(&current, false, UpdateChannel::Beta),
            Outcome::Current
        ));
    }

    #[test]
    fn prerelease_asset_names_and_sizes() {
        let (file, sig) = names("0.3.0-beta.1", true);
        assert_eq!(file, "Axiom-Lightning-Setup-0.3.0-beta.1-x64.msi");
        assert_eq!(sig, "Axiom-Lightning-Setup-0.3.0-beta.1-x64.msi.sig");
        assert_eq!(
            names("0.3.0-beta.1", false),
            (
                "Axiom-Lightning-Update-0.3.0-beta.1-x64.lpkg".into(),
                "Axiom-Lightning-Update-0.3.0-beta.1-x64.lpkg.sig".into()
            )
        );

        let msi = [release(
            &future_tag(1, "-beta.1"),
            true,
            msi_assets(&future_version(1, "-beta.1")),
        )];
        assert_eq!(
            available(&inspect_list(&msi, true, UpdateChannel::Beta)),
            Some(future_tag(1, "-beta.1").as_str())
        );
        assert!(matches!(
            inspect_list(&msi, true, UpdateChannel::Stable),
            Outcome::Current
        ));
        assert!(matches!(
            inspect_list(&msi, false, UpdateChannel::Beta),
            Outcome::Error(_)
        ));

        let wrong_sig = vec![
            uploaded(&names(&future_version(1, "-beta.1"), true).0, 20000),
            uploaded(SIG, 64),
        ];
        let bad = [release(&future_tag(1, "-beta.1"), true, wrong_sig)];
        assert!(matches!(
            inspect_list(&bad, true, UpdateChannel::Beta),
            Outcome::Error(_)
        ));

        let exe = [release(&future_tag(1, "-beta.1"), true, exe_assets())];
        assert_eq!(
            available(&inspect_list(&exe, false, UpdateChannel::Beta)),
            Some(future_tag(1, "-beta.1").as_str())
        );

        for (exe_size, sig_size, ok) in [
            (1, 64, true),
            (bundle::MAX_BUNDLE, 64, true),
            (0, 64, false),
            (bundle::MAX_BUNDLE + 1, 64, false),
            (20000, 63, false),
            (20000, 65, false),
            (20000, 0, false),
        ] {
            let assets = vec![uploaded(EXE, exe_size), uploaded(SIG, sig_size)];
            let list = [release(&future_tag(1, ""), false, assets)];
            let outcome = inspect_list(&list, false, UpdateChannel::Stable);
            if ok {
                assert_eq!(
                    available(&outcome),
                    Some(future_tag(1, "").as_str()),
                    "exe={exe_size} sig={sig_size}"
                );
            } else {
                assert!(
                    matches!(outcome, Outcome::Error(_)),
                    "exe={exe_size} sig={sig_size}"
                );
            }
        }
        for state in ["starter", "uploaded ", "UPLOADED", ""] {
            let mut assets = exe_assets();
            assets[1]["state"] = json!(state);
            let list = [release(&future_tag(1, ""), false, assets)];
            assert!(matches!(
                inspect_list(&list, false, UpdateChannel::Stable),
                Outcome::Error(_)
            ));
        }
    }

    #[test]
    fn download_urls_only_use_validated_tags() {
        assert_eq!(
            download_url("v0.3.0-beta.1", EXE).unwrap(),
            "/REALLY-beep/Axiom-Lightning/releases/download/v0.3.0-beta.1/axiom-lightning.exe"
        );
        assert_eq!(
            download_url("0.3.0-beta.1", "Axiom-Lightning-Setup-0.3.0-beta.1-x64.msi").unwrap(),
            "/REALLY-beep/Axiom-Lightning/releases/download/0.3.0-beta.1/Axiom-Lightning-Setup-0.3.0-beta.1-x64.msi"
        );
        for bad in [
            "",
            "../0.3.0",
            "v0.3.0/../../evil",
            "v0.3.0%2f..%2f",
            "v0.3.0?x=1",
            "v0.3.0#frag",
            "v0.3.0 ",
            "v0.3.0\n",
            "0.3.0-beta.1/extra",
            "v0.3.0+meta",
            "vv0.3.0",
        ] {
            assert!(download_url(bad, EXE).is_err(), "{bad}");
        }
        for bad_file in [
            "",
            "../axiom-lightning.exe",
            "a/b",
            "a\\b",
            "file name",
            "file?sig",
            "file%2e",
            "file#x",
        ] {
            assert!(
                download_url("v0.3.0-beta.1", bad_file).is_err(),
                "{bad_file}"
            );
        }
    }

    #[test]
    fn download_rejects_bad_old_or_disallowed_tags_before_network() {
        for channel in [UpdateChannel::Stable, UpdateChannel::Beta] {
            for bad in [
                "v0.3.0/../evil",
                "v0.3.0%2f..",
                "v0.3.0?x=1",
                "not-a-version",
                CURRENT,
                "0.2.1",
                "v0.2.2-rc.1",
                "0.3.0+meta",
            ] {
                assert!(
                    matches!(download(bad, false, channel), Ok(Outcome::Error(_))),
                    "{bad}"
                );
                assert!(
                    matches!(download(bad, true, channel), Ok(Outcome::Error(_))),
                    "{bad}"
                );
            }
        }
        assert!(matches!(
            download(&future_tag(1, "-beta.1"), false, UpdateChannel::Stable),
            Ok(Outcome::Error(_))
        ));
        assert!(matches!(
            download(&future_tag(1, "-rc.1"), true, UpdateChannel::Stable),
            Ok(Outcome::Error(_))
        ));
    }

    #[test]
    fn old_preferences_and_sessions_default_to_beta() {
        let prefs: Preferences = serde_json::from_str(
            r#"{"auto_updates":false,"last_check":123,"offered_tag":"v0.3.0-beta.1"}"#,
        )
        .unwrap();
        assert!(!prefs.auto_updates);
        assert!(!prefs.repair_needed);
        assert_eq!(prefs.channel, UpdateChannel::Beta);
        assert_eq!(prefs.last_check, 123);
        assert_eq!(prefs.offered_tag.as_deref(), Some("v0.3.0-beta.1"));

        let session: crate::profile::Session = serde_json::from_str("{}").unwrap();
        assert!(session.updates.auto_updates);
        assert_eq!(session.updates.channel, UpdateChannel::Beta);
        let old_session: crate::profile::Session =
            serde_json::from_str(r#"{"auto_updates":true,"last_check":100,"layout":"rail"}"#)
                .unwrap();
        assert_eq!(old_session.updates.channel, UpdateChannel::Beta);
        let saved = serde_json::to_value(&old_session).unwrap();
        assert_eq!(saved["channel"], "beta");

        let stable = Preferences {
            channel: UpdateChannel::Stable,
            ..Default::default()
        };
        let saved = serde_json::to_value(&stable).unwrap();
        assert_eq!(saved["channel"], "stable");
        let loaded: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.channel, UpdateChannel::Stable);
        assert!(serde_json::from_str::<Preferences>(r#"{"channel":"nightly"}"#).is_err());
    }

    #[test]
    fn channel_switch_resets_stale_offer_cache_and_package() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            offered_tag: Some(future_tag(1, "-beta.1")),
            ..Default::default()
        };
        let mut updater = test_updater(dir.path(), prefs);
        updater.package = Some(dummy_package(&future_version(1, "-beta.1")));
        updater.resume = true;
        updater.error = Some("download");
        std::fs::write(dir.path().join("pending-update.bin"), [1, 2, 3]).unwrap();

        let state = updater.state();
        assert_eq!(state["channel"], "beta");
        assert_eq!(state["version"], json!(future_version(1, "-beta.1")));
        assert_eq!(state["ready"], json!(true));
        assert_eq!(state["current"], CURRENT);

        assert!(!updater.set_channel(UpdateChannel::Beta));
        assert!(updater.package.is_some());
        assert!(updater.set_channel(UpdateChannel::Stable));
        assert_eq!(updater.prefs.channel, UpdateChannel::Stable);
        assert!(updater.prefs.offered_tag.is_none());
        assert!(updater.package.is_none());
        assert!(!updater.resume);
        assert!(updater.error.is_none());
        assert!(!dir.path().join("pending-update.bin").exists());
        let state = updater.state();
        assert_eq!(state["channel"], "stable");
        assert!(state["version"].is_null());
        assert_eq!(state["ready"], json!(false));
        assert!(
            state["status"]
                .as_str()
                .unwrap()
                .contains("Канал обновлений изменён")
        );
    }

    #[test]
    fn late_results_from_old_channel_are_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            channel: UpdateChannel::Stable,
            ..Default::default()
        };
        let mut updater = test_updater(dir.path(), prefs);
        updater.busy = true;
        updater.finish(Outcome::Available(future_tag(1, "-beta.1")));
        assert!(updater.prefs.offered_tag.is_none());
        assert!(updater.busy, "the old worker is still downloading");
        assert!(updater.error.is_none());
        std::fs::write(dir.path().join("pending-update.bin"), [1, 2, 3]).unwrap();
        updater.finish(Outcome::Ready(dummy_package(&future_version(1, "-beta.1"))));
        assert!(updater.package.is_none());
        assert!(updater.prefs.offered_tag.is_none());
        assert!(!updater.busy);
        assert!(!dir.path().join("pending-update.bin").exists());

        let mut updater = test_updater(dir.path(), Preferences::default());
        updater.busy = true;
        updater.finish(Outcome::Available(future_tag(1, "-beta.2")));
        assert_eq!(
            updater.prefs.offered_tag.as_deref(),
            Some(future_tag(1, "-beta.2").as_str())
        );
        assert!(updater.busy);
        updater.finish(Outcome::Ready(dummy_package(&future_version(1, "-beta.2"))));
        assert!(updater.package.is_some());
        assert_eq!(
            updater.state()["version"],
            json!(future_version(1, "-beta.2"))
        );
        assert_eq!(
            updater.prefs.offered_tag.as_deref(),
            Some(future_tag(1, "-beta.2").as_str())
        );
        assert_eq!(updater.state()["ready"], json!(true));
        assert!(!updater.busy);
        assert!(updater.error.is_none());
    }

    #[test]
    fn switching_channels_mid_check_discards_old_job_even_for_stable_looking_tag() {
        let dir = tempfile::tempdir().unwrap();
        let flagged = release(&future_tag(1, ""), true, exe_assets());
        assert!(matches!(
            inspect_list(std::slice::from_ref(&flagged), false, UpdateChannel::Stable),
            Outcome::Current
        ));
        let mut updater = test_updater(dir.path(), Preferences::default());
        let job = updater.begin(false).unwrap();
        assert_eq!(job.channel, UpdateChannel::Beta);
        assert!(updater.set_channel(UpdateChannel::Stable));
        updater.finish(inspect_list(&[flagged], false, job.channel));
        assert!(updater.prefs.offered_tag.is_none());
        assert!(
            updater.busy,
            "wait for terminal result before allowing a new check"
        );
        std::fs::write(dir.path().join("pending-update.bin"), [1, 2, 3]).unwrap();
        updater.finish(Outcome::Ready(dummy_package(&future_version(1, ""))));
        assert!(updater.prefs.offered_tag.is_none());
        assert!(updater.package.is_none());
        assert!(!updater.busy);
        assert!(!dir.path().join("pending-update.bin").exists());

        let job = updater.begin(false).unwrap();
        assert_eq!(job.channel, UpdateChannel::Stable);
        assert!(updater.set_channel(UpdateChannel::Beta));
        updater.finish(Outcome::Error("Ошибка предыдущего канала."));
        assert!(updater.error.is_none());
        assert!(!updater.busy);
        assert!(updater.prefs.offered_tag.is_none());

        let job = updater.begin(false).unwrap();
        assert_eq!(job.channel, UpdateChannel::Beta);
        updater.finish(Outcome::Available(future_tag(2, "-beta.1")));
        updater.finish(Outcome::Ready(dummy_package(&future_version(2, "-beta.1"))));
        assert!(updater.package.is_some());
        assert!(!updater.busy);
    }

    #[test]
    fn manual_check_is_immediate_and_resets_previous_offer() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            last_check: now().saturating_sub(10),
            offered_tag: Some(future_tag(1, "-beta.1")),
            ..Default::default()
        };
        let mut updater = test_updater(dir.path(), prefs);
        updater.package = Some(dummy_package(&future_version(1, "-beta.1")));
        updater.resume = true;
        updater.error = Some("download");
        updater.status = "Ошибка";

        let before = now();
        let job = updater
            .begin(false)
            .expect("manual check must not be throttled");
        assert!(job.retry.is_none());
        assert_eq!(
            job.previous.as_deref(),
            Some(future_tag(1, "-beta.1").as_str())
        );
        assert_eq!(job.channel, UpdateChannel::Beta);
        assert!(updater.prefs.last_check >= before);
        assert!(updater.prefs.offered_tag.is_none());
        assert!(updater.package.is_none());
        assert!(!updater.resume);
        assert!(updater.error.is_none());
        assert!(updater.busy);
        assert_eq!(updater.status, "Проверяем GitHub Releases…");
        assert!(delay(updater.prefs.last_check, now()) > 0);
        // A second click while busy is ignored.
        assert!(updater.begin(false).is_none());
    }

    #[test]
    fn retry_uses_offered_tag_and_respects_channel() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            offered_tag: Some(future_tag(1, "-beta.1")),
            ..Default::default()
        };
        let mut updater = test_updater(dir.path(), prefs);
        updater.resume = true;
        updater.error = Some("download");
        let job = updater.begin(true).expect("retry allowed on beta");
        assert_eq!(
            job.retry.as_deref(),
            Some(future_tag(1, "-beta.1").as_str())
        );
        assert!(job.previous.is_none());
        assert_eq!(job.channel, UpdateChannel::Beta);
        assert!(updater.prefs.offered_tag.is_some());
        assert!(updater.error.is_none());
        assert!(updater.busy);

        let prefs = Preferences {
            channel: UpdateChannel::Stable,
            offered_tag: Some(future_tag(1, "-beta.1")),
            ..Default::default()
        };
        let mut updater = test_updater(dir.path(), prefs);
        std::fs::write(dir.path().join("pending-update.bin"), [1, 2, 3]).unwrap();
        assert!(updater.begin(true).is_none());
        assert!(updater.prefs.offered_tag.is_none());
        assert!(!updater.busy);
        assert!(updater.package.is_none());
        assert!(!dir.path().join("pending-update.bin").exists());
    }

    #[test]
    fn legacy_assets_are_not_a_full_candidate_but_same_version_repair_is_allowed() {
        let new = json!({"tag_name":future_tag(1, ""),"draft":false,"prerelease":false,
            "assets":[uploaded(EXE,20000),uploaded(SIG,64)]});
        assert!(matches!(
            inspect_list(&[new], false, UpdateChannel::Beta),
            Outcome::Error(_)
        ));
        let tag = format!("v{CURRENT}");
        let current = release(&tag, true, exe_assets());
        let raw = serde_json::to_vec(&[current]).unwrap();
        assert!(matches!(
            inspect_version(&raw, false, UpdateChannel::Stable, false).unwrap(),
            Outcome::Current
        ));
        assert_eq!(
            available(&inspect_version(&raw, false, UpdateChannel::Stable, true).unwrap()),
            Some(tag.as_str())
        );
        assert!(allowed_for(&tag, UpdateChannel::Stable, true));
        assert!(!allowed_for("v0.2.1", UpdateChannel::Stable, true));
    }

    #[test]
    fn package_frame_rejects_legacy_and_oversized_headers_before_allocation() {
        assert!(Package::read_frame(&[0u8; 64][..]).is_err());
        let mut header = [0u8; 17];
        header[0] = 0xA2;
        header[1] = PackageKind::Portable as u8;
        header[3] = 4;
        header[4] = 5;
        header[5..9].copy_from_slice(&1u32.to_le_bytes());
        header[9..17].copy_from_slice(&((bundle::MAX_BUNDLE as u64) + 1).to_le_bytes());
        assert!(Package::read_frame(&header[..]).is_err());
    }

    #[test]
    fn errors_are_classified_for_retry_ui() {
        let dir = tempfile::tempdir().unwrap();
        let mut updater = test_updater(dir.path(), Preferences::default());
        updater.begin(false).unwrap();
        updater.finish(Outcome::Error("Не удалось проверить GitHub."));
        assert_eq!(updater.error, Some("check"));
        assert!(updater.prefs.offered_tag.is_none());
        assert!(!updater.busy);

        let mut updater = test_updater(dir.path(), Preferences::default());
        updater.busy = true;
        updater.finish(Outcome::Available(future_tag(1, "-beta.1")));
        updater.finish(Outcome::Error("Не удалось скачать обновление."));
        assert_eq!(updater.error, Some("download"));
        assert_eq!(
            updater.prefs.offered_tag.as_deref(),
            Some(future_tag(1, "-beta.1").as_str())
        );
        assert!(!updater.busy);

        updater.finish(Outcome::Current);
        assert!(updater.error.is_none());
        assert!(updater.prefs.offered_tag.is_none());
        assert_eq!(updater.status, "Установлена актуальная версия.");
        updater.finish(Outcome::Empty);
        assert_eq!(updater.status, "Публичных релизов пока нет.");
    }

    #[test]
    fn automatic_schedule_survives_restart() {
        let session: crate::profile::Session = serde_json::from_str("{}").unwrap();
        assert!(session.updates.auto_updates);
        assert_eq!(session.updates.channel, UpdateChannel::Beta);
        assert_eq!(delay(0, 1000), 0);
        assert_eq!(delay(1000, 1000 + DAY - 1), 1);
        assert_eq!(delay(1000, 1000 + DAY), 0);
        assert_eq!(delay(3000, 2000), 0);
    }
}
