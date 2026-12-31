//! Update source and publisher identity are part of the binary, never supplied by a site.
mod cache;
pub(crate) mod companions;
mod http;
pub mod install;
mod msi;
mod signature;

use crate::view::{Message, Proxy};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};
use tao::window::WindowId;

pub const MAX_EXE: usize = 32 * 1024 * 1024;
const REPO: &str = "REALLY-beep/Axiom-Lightning";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 86_400;
const EXE: &str = "axiom-lightning.exe";
const SIG: &str = "axiom-lightning.exe.sig";

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Preferences {
    pub auto_updates: bool,
    last_check: u64,
    offered_tag: Option<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto_updates: true,
            last_check: 0,
            offered_tag: None,
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let field = parts.next()?;
        if field.is_empty()
            || !field.bytes().all(|b| b.is_ascii_digit())
            || (field.len() > 1 && field.starts_with('0'))
        {
            return None;
        }
        *n = field.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}
pub fn newer(s: &str) -> bool {
    matches!((version(s),version(CURRENT)), (Some(a),Some(b)) if a>b)
}
fn number(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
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

pub struct Package {
    pub bytes: Vec<u8>,
    pub msi: bool,
    pub signature: Vec<u8>,
    pub version: String,
}
pub enum Outcome {
    Empty,
    Current,
    Available(String),
    Ready(Package),
    Error(&'static str),
}

fn names(v: &str, msi: bool) -> (String, String) {
    if msi {
        let file = format!("Axiom-Lightning-Setup-{v}-x64.msi");
        let sig = format!("{file}.sig");
        (file, sig)
    } else {
        (EXE.into(), SIG.into())
    }
}
fn inspect(raw: &[u8], msi: bool) -> Result<Outcome> {
    let item: Release = serde_json::from_slice(raw)?;
    let v = number(&item.tag_name);
    ensure!(
        !item.draft && !item.prerelease && version(v).is_some(),
        "Invalid stable release"
    );
    if !newer(v) {
        return Ok(Outcome::Current);
    }
    let size = |name: &str| {
        item.assets
            .iter()
            .find(|a| a.name == name && a.state == "uploaded")
            .map(|a| a.size)
    };
    let (file, sig) = names(v, msi);
    if size(&sig) != Some(64) || !matches!(size(&file), Some(1..=MAX_EXE)) {
        return Ok(Outcome::Error(
            "В релизе нет полного комплекта обновления для Windows x64.",
        ));
    }
    Ok(Outcome::Available(item.tag_name))
}
fn check(msi: bool) -> Result<Outcome> {
    match http::get(&format!("/repos/{REPO}/releases/latest"), 1024 * 1024, true)? {
        Some(bytes) => inspect(&bytes, msi),
        None => Ok(Outcome::Empty),
    }
}
fn download(tag: &str, msi: bool) -> Result<Outcome> {
    let v = number(tag);
    ensure!(newer(v), "Invalid update version");
    let asset = |file: &str, limit| {
        http::get(
            &format!("/{REPO}/releases/download/{tag}/{file}"),
            limit,
            false,
        )?
        .context("Missing asset")
    };
    let (file, sig) = names(v, msi);
    let signature = asset(&sig, 64)?;
    let bytes = asset(&file, MAX_EXE)?;
    if install::validate(&bytes, v, &signature, msi).is_err() {
        return Ok(Outcome::Error(
            "Подпись не прошла проверку. Установка заблокирована.",
        ));
    }
    Ok(Outcome::Ready(Package {
        bytes,
        msi,
        signature,
        version: v.to_owned(),
    }))
}

// This runs outside the windows event loop. Never install as a side effect of
// recovering a cache entry, a daily check or an explicit retry.
fn prepare(
    root: &std::path::Path,
    retry: Option<String>,
    previous: Option<String>,
    send: impl Fn(Outcome) -> bool,
) -> Outcome {
    let msi = msi::installed_here();
    let tag = match retry {
        Some(tag) => tag,
        None => match check(msi) {
            Ok(Outcome::Available(tag)) => {
                if !send(Outcome::Available(tag.clone())) {
                    return Outcome::Error("Проверка остановлена.");
                }
                tag
            }
            Ok(result) => return result,
            Err(_) => {
                if let Some(tag) = previous
                    && let Some(pkg) = cache::load(root, number(&tag), msi)
                {
                    return Outcome::Ready(pkg);
                }
                return Outcome::Error(
                    "Не удалось проверить GitHub. Проверьте подключение и повторите попытку.",
                );
            }
        },
    };
    if let Some(pkg) = cache::load(root, number(&tag), msi) {
        return Outcome::Ready(pkg);
    }
    let result = download(&tag, msi).unwrap_or(Outcome::Error(
        "Не удалось скачать обновление. Попробуйте ещё раз.",
    ));
    if let Outcome::Ready(pkg) = &result {
        // A full disk should not invalidate a signed in-memory download.
        let _ = cache::store(root, pkg);
    }
    result
}

pub struct Updater {
    pub prefs: Preferences,
    pub package: Option<Package>,
    status: &'static str,
    error: Option<&'static str>,
    busy: bool,
    enabled: bool,
    resume: bool,
    root: std::path::PathBuf,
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
        // Only after the old host persisted the accepted version. No file
        // scans on normal startup, in private windows or for other sites.
        let synchronized = !updated
            || std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|root| companions::sync(root).is_ok()))
                .unwrap_or(false);
        if !prefs
            .offered_tag
            .as_deref()
            .is_some_and(|t| newer(number(t)))
        {
            if enabled && prefs.offered_tag.is_some() {
                cache::clear(&profile.root);
            }
            prefs.offered_tag = None;
        }
        let resume = enabled && prefs.offered_tag.is_some();
        let status = if !enabled {
            "В этой сборке или среде обновления отключены."
        } else if !synchronized {
            "Браузер обновлён. Не все дополнительные файлы записаны. Проверьте доступ к папке."
        } else if updated {
            "Обновление установлено."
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
            "last":self.prefs.last_check, "status":self.status, "enabled":self.enabled,
            "version":self.prefs.offered_tag.as_deref().map(number), "busy":self.busy,
            "ready":self.package.is_some(),"error":self.error})
    }
    pub fn automatic(&mut self, id: WindowId, proxy: Proxy) {
        let resume = self.resume && delay(self.prefs.last_check, now()) > 0;
        self.start(id, proxy, resume);
    }
    pub fn start(&mut self, id: WindowId, proxy: Proxy, fetch: bool) {
        if !self.enabled || self.busy || (fetch && self.package.is_some()) {
            return;
        }
        let tag = if fetch {
            let Some(t) = self.prefs.offered_tag.clone() else {
                return;
            };
            self.status = "Проверяем пакет обновления…";
            Some(t)
        } else {
            self.status = "Проверяем GitHub Releases…";
            self.prefs.last_check = now();
            None
        };
        self.package = None;
        self.resume = false;
        self.error = None;
        self.busy = true;
        let root = self.root.clone();
        let previous_offer = self.prefs.offered_tag.clone();
        let result = std::thread::Builder::new()
            .name("lightning-update".into())
            .spawn(move || {
                let send = |event| proxy.send_event((id, Message::Update(event))).is_ok();
                let result = prepare(&root, tag, previous_offer, send);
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
        self.busy = matches!(result, Outcome::Available(_));
        self.error = None;
        if matches!(result, Outcome::Empty | Outcome::Current) {
            self.prefs.offered_tag = None;
            cache::clear(&self.root);
        }
        self.status = match result {
            Outcome::Empty => "Публичных релизов пока нет.",
            Outcome::Current => "Установлена актуальная версия.",
            Outcome::Available(tag) => {
                self.prefs.offered_tag = Some(tag);
                "Скачиваем обновление и проверяем подпись…"
            }
            Outcome::Ready(pkg) => {
                self.package = Some(pkg);
                "Подпись проверена. Можно перезапустить браузер."
            }
            Outcome::Error(text) => {
                self.error = Some(if self.prefs.offered_tag.is_some() {
                    "download"
                } else {
                    "check"
                });
                text
            }
        };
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
    #[test]
    fn only_plain_stable_versions() {
        assert!(newer("10.0.0"));
        for bad in [
            CURRENT,
            "0.0.1",
            "9.9",
            "v9.0.2",
            "9.00.1",
            "2.0.0-beta",
            "2.3.4/../",
            "1.2.3.4",
            "+9.2.2",
        ] {
            assert!(!newer(bad), "{bad}");
        }
    }
    #[test]
    fn strict_release_assets() {
        let mut item = json!({"tag_name":"v8.0.0","draft":false,"prerelease":false,"assets":[
            {"name":EXE,"size":20000,"state":"uploaded"},{"name":SIG,"size":64,"state":"uploaded"}]});
        let read = |x: &serde_json::Value| inspect(x.to_string().as_bytes(), false);
        assert!(matches!(read(&item), Ok(Outcome::Available(_))));
        assert!(matches!(
            inspect(item.to_string().as_bytes(), true),
            Ok(Outcome::Error(_))
        ));
        let mut setup = item.clone();
        setup["assets"][0]["name"] = json!("Axiom-Lightning-Setup-8.0.0-x64.msi");
        setup["assets"][1]["name"] = json!("Axiom-Lightning-Setup-8.0.0-x64.msi.sig");
        assert!(matches!(
            inspect(setup.to_string().as_bytes(), true),
            Ok(Outcome::Available(_))
        ));
        assert!(matches!(read(&setup), Ok(Outcome::Error(_))));
        item["prerelease"] = json!(true);
        assert!(read(&item).is_err());
        item["prerelease"] = json!(false);
        item["assets"][1]["size"] = json!(63);
        assert!(matches!(read(&item), Ok(Outcome::Error(_))));
        item["tag_name"] = json!(CURRENT);
        assert!(matches!(read(&item), Ok(Outcome::Current)));
        item["tag_name"] = json!("v8.0.0/other");
        assert!(read(&item).is_err());
    }
    #[test]
    fn automatic_schedule_survives_restart() {
        let session: crate::profile::Session = serde_json::from_str("{}").unwrap();
        assert!(session.updates.auto_updates);
        assert_eq!(delay(0, 1000), 0);
        assert_eq!(delay(1000, 1000 + DAY - 1), 1);
        assert_eq!(delay(1000, 1000 + DAY), 0);
        assert_eq!(delay(3000, 2000), 0);
    }
}
