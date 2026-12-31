//! Experimental native DNR in a fresh, disposable normal WebView2 context.
//! No third-party code, ordinary web IPC, remote extensions or profile migration.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    window::Window,
};
use webview2_com::{
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
    take_pwstr,
};
use windows::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ},
    System::Com::CoCreateGuid,
    UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, TranslateMessage, WM_QUIT,
    },
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR};
use wry::{Rect, WebContext, WebView, WebViewBuilderExtWindows, WebViewExtWindows};

const ROOT: &str = "resources/adblock-dnr/";
const LIMIT: usize = 16 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
const RULE_ALLOW_TOP: u32 = 900_001;
const RULE_ALLOW_ORIGIN: u32 = 900_002;
const RULE_PROBE: u32 = 900_003;
const PRIORITY: u32 = 10000;
const ORDINARY: &[&str] = &[
    "script",
    "stylesheet",
    "image",
    "font",
    "xmlhttprequest",
    "ping",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    manifest_version: u32,
    name: String,
    version: String,
    #[serde(default, rename = "minimum_chrome_version")]
    _minimum_chrome_version: Option<String>,
    #[serde(default, rename = "description")]
    _description: Option<String>,
    permissions: Vec<String>,
    incognito: String,
    options_page: String,
    declarative_net_request: StaticRules,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StaticRules {
    rule_resources: Vec<Ruleset>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ruleset {
    id: String,
    path: String,
    enabled: bool,
}

struct Package {
    name: String,
    files: Vec<(&'static str, Vec<u8>)>,
}
fn verified(root: &Path, path: &str, expected: &str, limit: usize) -> Result<Vec<u8>> {
    let relative = format!("{ROOT}{path}");
    let bytes = crate::updates::install::read_managed(root, &relative, limit)
        .with_context(|| format!("Нет официального файла DNR: {path}"))?;
    ensure!(
        !bytes.is_empty() && format!("{:x}", Sha256::digest(&bytes)) == expected,
        "Файл DNR {path} не соответствует сборке"
    );
    Ok(bytes)
}
impl Package {
    fn read() -> Result<Self> {
        let exe = std::env::current_exe()?;
        Self::read_at(exe.parent().context("Нет каталога приложения")?)
    }
    fn read_at(root: &Path) -> Result<Self> {
        let mut files = Vec::new();
        for (path, hash, max) in [
            (
                "manifest.json",
                option_env!("LIGHTNING_DNR_MANIFEST_SHA256"),
                65536,
            ),
            (
                "control.html",
                option_env!("LIGHTNING_DNR_CONTROL_SHA256"),
                4096,
            ),
            (
                "rules/allow.json",
                option_env!("LIGHTNING_DNR_ALLOW_SHA256"),
                LIMIT,
            ),
            (
                "rules/blocks.json",
                option_env!("LIGHTNING_DNR_BLOCKS_SHA256"),
                LIMIT,
            ),
        ] {
            let hash = hash.context("DNR не включён в проверенную поставку")?;
            files.push((
                path,
                verified(root, &format!("extension/{path}"), hash, max)?,
            ));
        }
        let _ = verified(
            root,
            "metadata.json",
            option_env!("LIGHTNING_DNR_METADATA_SHA256").context("Нет метаданных DNR")?,
            65536,
        )?;
        let manifest: Manifest = serde_json::from_slice(&files[0].1)?;
        ensure!(
            manifest.manifest_version == 3
                && !manifest.name.is_empty()
                && manifest.name.len() <= 128
                && manifest
                    .version
                    .split('.')
                    .all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
                && manifest.permissions == ["declarativeNetRequest"]
                && manifest.incognito == "not_allowed"
                && manifest.options_page == "control.html",
            "Неподдерживаемый манифест DNR"
        );
        let resources = manifest.declarative_net_request.rule_resources;
        ensure!(
            resources.len() == 2
                && [
                    ("allow", "rules/allow.json"),
                    ("blocks", "rules/blocks.json")
                ]
                .iter()
                .all(|(id, path)| resources
                    .iter()
                    .any(|r| r.id == *id && r.path == *path && r.enabled)),
            "DNR требует оба набора: разрешения и блокировки"
        );
        // No executable resources. Validated compiler output has only ordinary
        // block/allow rules; reject arbitrary runtime data even if malformed.
        let mut ids = BTreeSet::new();
        for (index, action) in [(2, "allow"), (3, "block")] {
            let rules: Vec<Value> = serde_json::from_slice(&files[index].1)?;
            ensure!(
                !rules.is_empty() && rules.len() <= 30000,
                "Некорректный размер правил DNR"
            );
            for rule in rules {
                let id = rule["id"].as_u64().context("Некорректный ID DNR")?;
                ensure!(
                    id > 0 && id < 900000 && ids.insert(id),
                    "Повторный или зарезервированный ID DNR"
                );
                ensure!(
                    rule["action"]["type"] == action
                        && rule["action"].as_object().is_some_and(|a| a.len() == 1),
                    "Недопустимое действие DNR"
                );
                let priority = rule["priority"]
                    .as_u64()
                    .context("Некорректный приоритет DNR")?;
                ensure!(
                    priority > 0 && priority < (PRIORITY as u64),
                    "Некорректный приоритет DNR"
                );
                if action == "block" {
                    let kinds = rule["condition"]["resourceTypes"]
                        .as_array()
                        .context("Блокировка без допустимого типа")?;
                    ensure!(
                        !kinds.is_empty()
                            && kinds
                                .iter()
                                .all(|v| v.as_str().is_some_and(|t| ORDINARY.contains(&t))),
                        "Недопустимый тип блокировки DNR"
                    );
                }
            }
        }
        ensure!(
            ids.len() <= 30000,
            "Правила DNR превышают гарантированную квоту"
        );
        Ok(Self {
            name: manifest.name,
            files,
        })
    }
}

fn guid() -> Result<String> {
    Ok(format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128()))
}
struct Temporary {
    base: PathBuf,
    path: PathBuf,
}
impl Temporary {
    fn create() -> Result<Self> {
        let base = std::env::temp_dir().canonicalize()?;
        let path = base.join(format!("AxiomLightning-Dnr-{}", guid()?));
        fs::create_dir(&path)?;
        Ok(Self { base, path })
    }
    fn stage(&self, package: Package) -> Result<(String, PathBuf, Vec<File>)> {
        let extension = self.path.join("extension");
        fs::create_dir(&extension)?;
        fs::create_dir(extension.join("rules"))?;
        let mut pins = Vec::new();
        for (relative, data) in package.files {
            let path = extension.join(relative);
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            // Keep the exact staged files pinned against replacement/writes.
            let mut pin = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(&path)?;
            let mut actual = Vec::new();
            (&mut pin)
                .take(data.len() as u64 + 1)
                .read_to_end(&mut actual)?;
            ensure!(actual == data, "Изменён временный файл DNR");
            pins.push(pin);
        }
        Ok((package.name, extension, pins))
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        // Only the newly created, directly-contained, non-reparse scratch
        // directory. WebView2 may keep files briefly; never reuse leftovers.
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
            && self.path.canonicalize().is_ok_and(|p| {
                p.parent() == Some(self.base.as_path())
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("AxiomLightning-Dnr-"))
            })
        {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn pump() -> Result<()> {
    let mut msg = MSG::default();
    for _ in 0..32 {
        // Same UI thread as WebView2 callbacks; bounded work and timeout.
        unsafe {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                bail!("Закрытие приложения");
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    thread::sleep(Duration::from_millis(5));
    Ok(())
}
fn wait<T>(rx: Receiver<T>) -> Result<T> {
    let end = Instant::now() + WAIT;
    loop {
        match rx.try_recv() {
            Ok(v) => return Ok(v),
            Err(TryRecvError::Disconnected) => bail!("WebView2 завершил запрос DNR"),
            Err(TryRecvError::Empty) => {}
        }
        ensure!(
            Instant::now() < end,
            "WebView2 не подтвердил операцию DNR вовремя"
        );
        pump()?;
    }
}

#[derive(Clone)]
struct Extension {
    object: ICoreWebView2BrowserExtension,
    id: String,
    name: String,
    enabled: bool,
}
fn describe(object: ICoreWebView2BrowserExtension) -> Result<Extension> {
    let mut raw = PWSTR::null();
    unsafe { object.Id(&mut raw)? };
    let id = take_pwstr(raw);
    let mut raw = PWSTR::null();
    unsafe { object.Name(&mut raw)? };
    let name = take_pwstr(raw);
    let mut enabled = BOOL::default();
    unsafe { object.IsEnabled(&mut enabled)? };
    ensure!(
        id.len() == 32 && id.bytes().all(|c| matches!(c, b'a'..=b'p')),
        "Некорректный ID расширения"
    );
    Ok(Extension {
        object,
        id,
        name,
        enabled: enabled.as_bool(),
    })
}
fn extensions(profile: &ICoreWebView2Profile7) -> Result<Vec<Extension>> {
    let (tx, rx) = mpsc::channel();
    let done =
        ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |status, result| {
            let _ = tx.send(status.map(|_| result));
            Ok(())
        }));
    unsafe { profile.GetBrowserExtensions(&done)? };
    let list = wait(rx)??.context("Нет списка расширений")?;
    let mut count = 0;
    unsafe { list.Count(&mut count)? };
    ensure!(
        count <= 16,
        "Неизвестные расширения в экспериментальной сессии"
    );
    (0..count)
        .map(|i| describe(unsafe { list.GetValueAtIndex(i)? }))
        .collect()
}
fn known_builtin(e: &Extension) -> bool {
    matches!(
        (e.id.as_str(), e.name.as_str()),
        (
            "dgiklkfkllikcanfonkcabmbdfmgleag",
            "Microsoft Clipboard Extension"
        ) | (
            "mhjfbmdgcfjbbpaeojofohoefgiehjai",
            "Microsoft Edge PDF Viewer"
        )
    )
}
fn identities(list: &[Extension]) -> BTreeMap<String, String> {
    list.iter()
        .map(|e| (e.id.clone(), e.name.clone()))
        .collect()
}
fn add(profile: &ICoreWebView2Profile7, path: &Path) -> Result<Extension> {
    let (tx, rx) = mpsc::channel();
    let done =
        ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |status, result| {
            let _ = tx.send(status.map(|_| result));
            Ok(())
        }));
    unsafe { profile.AddBrowserExtension(&HSTRING::from(path.as_os_str()), &done)? };
    describe(wait(rx)??.context("Нет подтверждённого расширения DNR")?)
}
fn enable(e: &Extension, enabled: bool) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let done = BrowserExtensionEnableCompletedHandler::create(Box::new(move |result| {
        let _ = tx.send(result);
        Ok(())
    }));
    unsafe { e.object.Enable(enabled, &done)? };
    wait(rx)??;
    Ok(())
}
fn remove(e: &Extension) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let done = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |result| {
        let _ = tx.send(result);
        Ok(())
    }));
    unsafe { e.object.Remove(&done)? };
    wait(rx)??;
    Ok(())
}
fn source(core: &ICoreWebView2) -> Result<String> {
    let mut raw = PWSTR::null();
    unsafe { core.Source(&mut raw)? };
    Ok(take_pwstr(raw))
}
fn evaluate(core: &ICoreWebView2, script: &str) -> Result<Value> {
    let (tx, rx) = mpsc::channel();
    let done = ExecuteScriptCompletedHandler::create(Box::new(move |status, result| {
        let _ = tx.send(status.map(|_| result));
        Ok(())
    }));
    unsafe { core.ExecuteScript(&HSTRING::from(script), &done)? };
    let raw = wait(rx)??;
    ensure!(
        raw.len() < 256 * 1024,
        "Слишком большой ответ локального контроллера DNR"
    );
    Ok(serde_json::from_str(&raw)?)
}
fn dynamic_rules(exceptions: &[String]) -> Vec<Value> {
    if exceptions.is_empty() {
        return Vec::new();
    }
    vec![
        json!({"id":RULE_ALLOW_TOP,"priority":PRIORITY,"action":{"type":"allow"},"condition":{"topDomains":exceptions,"resourceTypes":ORDINARY}}),
        json!({"id":RULE_ALLOW_ORIGIN,"priority":PRIORITY,"action":{"type":"allow"},"condition":{"initiatorDomains":exceptions,"resourceTypes":ORDINARY}}),
    ]
}
fn normalized_rules(value: &Value) -> Result<Vec<Value>> {
    let mut rules = value
        .as_array()
        .context("Нет подтверждения правил DNR")?
        .clone();
    for rule in &mut rules {
        let condition = rule["condition"]
            .as_object_mut()
            .context("Некорректное условие DNR")?;
        for key in ["topDomains", "initiatorDomains", "resourceTypes"] {
            if let Some(v) = condition.get_mut(key) {
                v.as_array_mut()
                    .context("Некорректное поле DNR")?
                    .sort_unstable_by_key(|x| x.as_str().unwrap_or_default().to_owned());
            }
        }
    }
    rules.sort_unstable_by_key(|r| r["id"].as_u64().unwrap_or_default());
    Ok(rules)
}

pub(crate) struct Session {
    control: Option<WebView>,
    pub(crate) ctx: WebContext,
    profile: ICoreWebView2Profile7,
    owned: Option<Extension>,
    baseline: BTreeMap<String, String>,
    url: String,
    active: bool,
    _pins: Vec<File>,
    _temporary: Temporary,
}
impl Session {
    pub(crate) fn start(window: &Window, exceptions: &[String]) -> Result<Self> {
        let package = Package::read()?;
        let temporary = Temporary::create()?;
        let (name, path, pins) = temporary.stage(package)?;
        let mut ctx = WebContext::new(Some(temporary.path.join("webview")));
        let allowed = Rc::new(RefCell::new(None::<String>));
        let navigation = allowed.clone();
        // A hidden, extension-only control view in the fresh ordinary context.
        // Never grant a host IPC handler or allow an ordinary web navigation.
        let control = crate::view::builder(&mut ctx)
            .with_browser_extensions_enabled(true)
            .with_visible(false)
            .with_focused(false)
            .with_bounds(Rect {
                position: LogicalPosition::new(0., 0.).into(),
                size: LogicalSize::new(1., 1.).into(),
            })
            .with_navigation_handler(move |url| {
                navigation.borrow().as_deref() == Some(url.as_str())
            })
            .with_download_started_handler(|_, _| false)
            .build_as_child(window)?;
        crate::security::install(&control)?;
        crate::security::permission_filter(&control, Rc::new(std::cell::Cell::new(true)))?;
        let core = control.webview();
        let profile = unsafe { core.cast::<ICoreWebView2_13>()?.Profile()? };
        let mut private = BOOL::default();
        unsafe { profile.IsInPrivateModeEnabled(&mut private)? };
        ensure!(!private.as_bool(), "DNR недоступен в InPrivate");
        let profile = profile.cast::<ICoreWebView2Profile7>()?;
        let list = extensions(&profile)?;
        // Fresh disposable profile has only verified WebView2 built-ins. Never
        // disable/remove one, and never proceed if an unexpected extension exists.
        ensure!(
            list.iter().all(known_builtin),
            "Обнаружено неизвестное расширение в DNR-сессии"
        );
        let baseline = identities(&list);
        let owned = add(&profile, &path)?;
        let url = format!("chrome-extension://{}/control.html", owned.id);
        let session = Self {
            control: Some(control),
            ctx,
            profile,
            owned: Some(owned),
            baseline,
            url: url.clone(),
            active: true,
            _pins: pins,
            _temporary: temporary,
        };
        let own = session.owned.as_ref().context("Нет DNR")?;
        ensure!(
            own.name == name && own.enabled,
            "WebView2 не подтвердил активность своего DNR-разрешения"
        );
        session.verify()?;
        *allowed.borrow_mut() = Some(url.clone());
        session
            .control
            .as_ref()
            .context("Нет контроллера")?
            .load_url(&url)?;
        session.await_control()?;
        session.apply(exceptions, true)?;
        Ok(session)
    }
    pub(crate) fn active(&self) -> bool {
        self.active
    }
    fn verify(&self) -> Result<()> {
        let own = self.owned.as_ref().context("Нет своего расширения DNR")?;
        let list = extensions(&self.profile)?;
        let mut expected = self.baseline.clone();
        expected.insert(own.id.clone(), own.name.clone());
        ensure!(
            identities(&list) == expected && list.iter().any(|e| e.id == own.id && e.enabled),
            "Изменился состав/статус расширений DNR"
        );
        Ok(())
    }
    fn await_control(&self) -> Result<()> {
        let core = self
            .control
            .as_ref()
            .context("Нет контроллера DNR")?
            .webview();
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            if source(&core).ok().as_deref()==Some(self.url.as_str()) && evaluate(&core,"document.readyState==='complete' && typeof chrome.declarativeNetRequest==='object'").ok()==Some(json!(true)){return Ok(());}
            pump()?;
        }
        bail!("WebView2 не открыл проверенную страницу DNR")
    }
    pub(crate) fn apply(&self, exceptions: &[String], probe: bool) -> Result<()> {
        self.verify()?;
        let core = self
            .control
            .as_ref()
            .context("Нет контроллера DNR")?
            .webview();
        ensure!(
            source(&core)? == self.url,
            "Изменился источник контроллера DNR"
        );
        let desired = dynamic_rules(exceptions);
        let token = guid()?;
        let check = json!({"id":RULE_PROBE,"priority":PRIORITY,"action":{"type":"allow"},"condition":{"topDomains":["lightning-dnr-probe.invalid"],"resourceTypes":["script"]}});
        // The only script executed is our bounded, fixed controller operation,
        // evaluated at the verified private extension origin. No page/IPC bridge.
        let script = format!(
            r#"(()=>{{if(location.href!=={url})return false;const token={token},desired={desired},probe={probe},check={check},ids=[{top},{origin},{probe_id}],d=chrome.declarativeNetRequest;window.__lightningDnrAck=null;(async()=>{{try{{const old=await d.getDynamicRules();if(old.some(r=>!ids.includes(r.id)))throw Error('unexpected dynamic rules');if(probe){{await d.updateDynamicRules({{removeRuleIds:old.map(r=>r.id),addRules:[check,...desired]}});await d.updateDynamicRules({{removeRuleIds:[{probe_id}]}})}}else{{await d.updateDynamicRules({{removeRuleIds:old.map(r=>r.id),addRules:desired}})}}window.__lightningDnrAck={{token,actual:await d.getDynamicRules(),enabled:(await d.getEnabledRulesets()).sort()}}}}catch(e){{window.__lightningDnrAck={{token,error:String(e).slice(0,300)}}}}}})();return true}})()"#,
            url = json!(self.url),
            token = json!(token),
            desired = json!(desired),
            probe = json!(probe),
            check = check,
            top = RULE_ALLOW_TOP,
            origin = RULE_ALLOW_ORIGIN,
            probe_id = RULE_PROBE
        );
        ensure!(
            evaluate(&core, &script)? == json!(true),
            "DNR отклонил команду"
        );
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            ensure!(
                source(&core)? == self.url,
                "Изменился источник контроллера DNR"
            );
            let ack = evaluate(&core, "window.__lightningDnrAck ?? null")?;
            if !ack.is_null() {
                ensure!(ack["token"] == token, "Неожиданное подтверждение DNR");
                if let Some(error) = ack["error"].as_str() {
                    bail!("DNR: {error}");
                }
                ensure!(
                    ack["enabled"] == json!(["allow", "blocks"]),
                    "DNR не включил оба обязательных набора"
                );
                ensure!(
                    normalized_rules(&ack["actual"])? == normalized_rules(&json!(desired))?,
                    "DNR не подтвердил все исключения"
                );
                return Ok(());
            }
            pump()?;
        }
        bail!("DNR не подтвердил исключения вовремя")
    }
    pub(crate) fn deactivate(&mut self) -> Result<Option<String>> {
        let Some(own) = self.owned.as_ref() else {
            self.active = false;
            return Ok(None);
        };
        let _ = enable(own, false);
        let _ = remove(own);
        let list = extensions(&self.profile)?;
        let mut expected = self.baseline.clone();
        let retained = list.iter().find(|e| e.id == own.id);
        if retained.is_none() {
            ensure!(
                identities(&list) == expected,
                "Обнаружено неизвестное расширение"
            );
            self.owned = None;
            self.active = false;
            self.control = None;
            return Ok(None);
        }
        let retained = retained.unwrap();
        expected.insert(own.id.clone(), own.name.clone());
        ensure!(
            identities(&list) == expected && !retained.enabled,
            "Не удалось подтвердить отключение DNR"
        );
        self.active = false;
        self.control = None;
        Ok(Some(
            "DNR отключён, окончательная очистка ожидается при закрытии временной сессии".into(),
        ))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.deactivate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dynamic_allow_is_top_and_origin_only() {
        let rules = dynamic_rules(&["example.org".into()]);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["condition"]["topDomains"], json!(["example.org"]));
        assert_eq!(
            rules[1]["condition"]["initiatorDomains"],
            json!(["example.org"])
        );
        assert!(rules.iter().all(|r| r["action"]["type"] == "allow"));
        assert!(dynamic_rules(&[]).is_empty());
        assert_eq!(normalized_rules(&json!(rules)).unwrap().len(), 2);
    }
    #[test]
    fn reviewed_package_contains_only_expected_ordinary_rules() {
        let package = Package::read_at(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(package.name, "Axiom Lightning reviewed AdBlock");
        assert_eq!(package.files.len(), 4);
        let allow = serde_json::from_slice::<Vec<Value>>(&package.files[2].1).unwrap();
        let blocks = serde_json::from_slice::<Vec<Value>>(&package.files[3].1).unwrap();
        assert_eq!((allow.len(), blocks.len()), (1335, 6130));
    }
    #[test]
    fn dynamic_ack_rejects_changes_but_normalizes_order() {
        let rules = dynamic_rules(&["a.example".into(), "b.example".into()]);
        let original = normalized_rules(&json!(rules)).unwrap();
        let mut returned = json!(rules);
        returned.as_array_mut().unwrap().reverse();
        returned[0]["condition"]["initiatorDomains"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(normalized_rules(&returned).unwrap(), original);
        returned[0]["priority"] = json!(1);
        assert_ne!(normalized_rules(&returned).unwrap(), original);
    }
    #[test]
    fn missing_package_cannot_activate() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(Package::read_at(tmp.path()).is_err());
    }
}
