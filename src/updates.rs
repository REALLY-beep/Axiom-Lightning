//! Update source and publisher identity are part of the binary, never supplied by a site.
mod http;
pub mod install;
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
    pub exe: Vec<u8>,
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

fn inspect(raw: &[u8]) -> Result<Outcome> {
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
    if size(SIG) != Some(64) || !matches!(size(EXE), Some(1..=MAX_EXE)) {
        return Ok(Outcome::Error(
            "В релизе нет полного комплекта обновления для Windows x64.",
        ));
    }
    Ok(Outcome::Available(item.tag_name))
}
fn check() -> Result<Outcome> {
    match http::get(&format!("/repos/{REPO}/releases/latest"), 1024 * 1024, true)? {
        Some(bytes) => inspect(&bytes),
        None => Ok(Outcome::Empty),
    }
}
fn download(tag: &str) -> Result<Outcome> {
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
    let signature = asset(SIG, 64)?;
    let exe = asset(EXE, MAX_EXE)?;
    if signature::verify(&exe, v, &signature).is_err() {
        return Ok(Outcome::Error(
            "Подпись не прошла проверку. Установка заблокирована.",
        ));
    }
    Ok(Outcome::Ready(Package {
        exe,
        signature,
        version: v.to_owned(),
    }))
}

pub struct Updater {
    pub prefs: Preferences,
    pub package: Option<Package>,
    status: &'static str,
    busy: bool,
    enabled: bool,
}
impl Updater {
    pub fn new(mut prefs: Preferences) -> Self {
        if !prefs
            .offered_tag
            .as_deref()
            .is_some_and(|t| newer(number(t)))
        {
            prefs.offered_tag = None;
        }
        let enabled = signature::configured() && std::env::var_os("LIGHTNING_NO_UPDATES").is_none();
        let status = if !enabled {
            "В этой сборке или среде обновления отключены."
        } else if prefs.offered_tag.is_some() {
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
            busy: false,
            enabled,
        }
    }
    pub fn automatic_in(&self) -> Option<u64> {
        if !self.enabled || !self.prefs.auto_updates || self.package.is_some() || self.busy {
            return None;
        }
        Some(delay(self.prefs.last_check, now()))
    }
    pub fn state(&self) -> serde_json::Value {
        json!({"type":"updates","current":CURRENT,"automatic":self.prefs.auto_updates,
            "last":self.prefs.last_check, "status":self.status, "enabled":self.enabled,
            "version":self.prefs.offered_tag.as_deref().map(number), "busy":self.busy,
            "ready":self.package.is_some()})
    }
    pub fn start(&mut self, id: WindowId, proxy: Proxy, fetch: bool) {
        if !self.enabled || self.busy || self.package.is_some() {
            return;
        }
        let tag = if fetch {
            let Some(t) = self.prefs.offered_tag.clone() else {
                return;
            };
            self.status = "Скачиваем и проверяем подпись…";
            Some(t)
        } else {
            self.status = "Проверяем GitHub Releases…";
            self.prefs.last_check = now();
            None
        };
        self.busy = true;
        let result = std::thread::Builder::new()
            .name("lightning-update".into())
            .spawn(move || {
                let response = match tag {
                    Some(tag) => download(&tag).unwrap_or(Outcome::Error(
                        "Не удалось скачать обновление. Попробуйте ещё раз.",
                    )),
                    None => check().unwrap_or(Outcome::Error(
                        "Не удалось проверить GitHub. Проверьте подключение и повторите попытку.",
                    )),
                };
                let _ = proxy.send_event((id, Message::Update(response)));
            });
        if result.is_err() {
            self.finish(Outcome::Error("Не удалось начать проверку."));
        }
    }
    pub fn finish(&mut self, result: Outcome) {
        self.busy = false;
        if !matches!(result, Outcome::Error(_) | Outcome::Ready(_)) {
            self.prefs.offered_tag = None;
        }
        self.status = match result {
            Outcome::Empty => "Публичных релизов пока нет.",
            Outcome::Current => "Установлена актуальная версия.",
            Outcome::Available(tag) => {
                self.prefs.offered_tag = Some(tag);
                "Есть новая версия."
            }
            Outcome::Ready(pkg) => {
                self.package = Some(pkg);
                "Подпись проверена. Обновление готово к установке."
            }
            Outcome::Error(text) => text,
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
        let read = |x: &serde_json::Value| inspect(x.to_string().as_bytes());
        assert!(matches!(read(&item), Ok(Outcome::Available(_))));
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
