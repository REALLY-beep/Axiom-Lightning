//! Optional first-party adapter. Rule data is separate from the EXE. Only the
//! shipped revision is trusted. No list updates or third-party script execution.
#[path = "adblock_dnr.rs"]
pub(crate) mod dnr;
#[path = "adblock_engine.rs"]
mod engine;
use anyhow::{Context, Result, ensure};
use engine::ListEngine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::Path,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use url::{Host, Url};
use webview2_com::{
    ContentLoadingEventHandler, DOMContentLoadedEventHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler, SourceChangedEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows_core::{HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub exceptions: Vec<String>,
}

impl Settings {
    pub fn normalize(mut self) -> Result<Self> {
        ensure!(self.exceptions.len() <= 128, "До 128 исключений");
        for item in &mut self.exceptions {
            let raw = item.trim().trim_end_matches('.');
            ensure!(
                raw.len() <= 253
                    && !raw.is_empty()
                    && !raw.contains(['%', '*', '/', '\\', '@', '?', '#'])
                    && !raw.chars().any(char::is_whitespace),
                "Укажите доменное имя без пути и порта"
            );
            let host = Host::parse(raw).map_err(|_| anyhow::anyhow!("Некорректное имя сайта"))?;
            if let Host::Domain(ref domain) = host {
                ensure!(
                    domain.len() <= 253
                        && domain.split('.').all(|s| !s.is_empty()
                            && s.len() <= 63
                            && !s.starts_with('-')
                            && !s.ends_with('-')
                            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
                    "Некорректное имя сайта"
                );
            }
            *item = host.to_string();
        }
        self.exceptions.sort();
        self.exceptions.dedup();
        Ok(self)
    }
}

fn matches_host(site: &str, domain: &str) -> bool {
    let site = site.trim_end_matches('.');
    site == domain
        || site
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    id: String,
    version: String,
    domains: Vec<String>,
    paths: Vec<String>,
    hide: Vec<String>,
    youtube_endpoints: Vec<String>,
    youtube_hide: Vec<String>,
}
impl Rules {
    fn read() -> Result<Self> {
        let path = std::env::current_exe()?
            .parent()
            .context("Нет каталога приложения")?
            .join("plugins/lightning-adblock.json");
        // A legacy EXE-only upgrade can leave an old or missing manifest.
        // Only the compiled, publisher-signed rules may substitute for it.
        let embedded = crate::updates::companions::RULES;
        if let Ok(meta) = path.symlink_metadata()
            && meta.is_file()
            && meta.len() <= 65536
            && let Ok(data) = fs::read_to_string(path)
            && data == embedded
        {
            return Self::parse(&data);
        }
        Self::parse(embedded)
    }
    fn parse(data: &str) -> Result<Self> {
        ensure!(
            super::digest(data) == env!("LIGHTNING_ADBLOCK_SHA256"),
            "Нужен оригинальный файл правил из комплекта этой версии Lightning"
        );
        let rules: Self = serde_json::from_str(data)?;
        ensure!(rules.id == "lightning.adblock", "Неверный плагин");
        Ok(rules)
    }
    fn patterns(&self) -> impl Iterator<Item = String> + '_ {
        self.domains
            .iter()
            .map(|d| format!("*://*{d}*"))
            .chain(self.paths.iter().map(|p| format!("*://*{p}*")))
            .chain(
                self.youtube_endpoints
                    .iter()
                    .map(|p| format!("*://*youtube.com*{p}*")),
            )
    }
    // Generic folders are ambiguous. A site may have legitimate /ads/
    // business APIs. Never block data or form submissions by folder alone.
    fn matching_rule(&self, url: &Url, kind: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> Option<&str> {
        if !matches!(url.scheme(), "https" | "http") {
            return None;
        }
        let host = url.host_str()?;
        // Only dedicated ad hosts may match a media request. Never classify
        // playback URLs by a path fragment, query parameter or file type.
        if kind == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
            return self
                .domains
                .iter()
                .find(|d| matches_host(host, d))
                .map(String::as_str);
        }
        self.domains
            .iter()
            .find(|d| matches_host(host, d))
            .or_else(|| {
                if !matches!(
                    kind,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT
                        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE
                        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET
                ) {
                    return None;
                }
                self.paths
                    .iter()
                    .find(|p| url.path().starts_with(p.as_str()))
            })
            .or_else(|| {
                self.youtube_endpoints
                    .iter()
                    .find(|p| url.path() == p.as_str() && matches_host(host, "youtube.com"))
            })
            .map(String::as_str)
    }
    #[cfg(test)]
    fn rule(&self, url: &Url) -> Option<&str> {
        self.matching_rule(url, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT)
    }
    #[cfg(test)]
    fn css(&self, site: &str) -> String {
        self.css_with_plan(site, None)
    }
    fn css_with_plan(&self, site: &str, plan: Option<&engine::CosmeticPlan>) -> String {
        let mut selectors = if plan.is_some_and(|p| p.generichide) {
            Vec::new()
        } else {
            self.hide.clone()
        };
        if matches_host(site, "youtube.com") {
            selectors.extend(self.youtube_hide.iter().cloned());
        }
        if let Some(plan) = plan {
            selectors.retain(|s| !plan.exceptions.contains(s));
        }
        let mut css = if selectors.is_empty() {
            String::new()
        } else {
            format!("{}{{display:none!important}}", selectors.join(","))
        };
        if let Some(plan) = plan {
            css.push_str(&plan.css);
        }
        css
    }
    #[cfg(test)]
    fn script(&self, site: &str, enabled: bool) -> String {
        self.script_with_plan(site, enabled, None)
    }
    fn script_with_plan(
        &self,
        site: &str,
        enabled: bool,
        plan: Option<&engine::CosmeticPlan>,
    ) -> String {
        // Only the public video site gets the audited first-party player observer.
        let player = if enabled
            && matches!(
                site.trim_end_matches('.'),
                "www.youtube.com" | "youtube.com" | "m.youtube.com"
            ) {
            include_str!("adblock-player.js")
        } else {
            "null"
        };
        let css = if enabled {
            self.css_with_plan(site, plan)
        } else {
            String::new()
        };
        format!(
            "{}({},{},{player})",
            include_str!("adblock.js"),
            json!(site),
            json!(css)
        )
    }
}

#[derive(Default)]
struct Counts {
    by_rule: BTreeMap<String, u64>,
    excepted: u64,
    errors: u64,
}
type Totals = Rc<RefCell<Counts>>;

// Separate opt-in record keeps Beta.4 native AdBlock settings compatible on
// rollback. The requested preference never means the extension is active.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DnrPreference {
    enabled: bool,
}

#[derive(Default)]
struct DnrStatus {
    allowed: bool,
    requested: bool,
    supported: Option<bool>,
    active: bool,
    temporary: bool,
    message: Option<String>,
}
impl DnrStatus {
    fn read(root: &Path) -> Self {
        let path = root.join("adblock-dnr.json");
        let requested = fs::symlink_metadata(&path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= 4096)
            .and_then(|_| fs::read(&path).ok())
            .and_then(|data| serde_json::from_slice::<DnrPreference>(&data).ok())
            .is_some_and(|prefs| prefs.enabled);
        Self {
            allowed: true,
            requested,
            ..Default::default()
        }
    }
    fn restart_required(&self, enabled: bool) -> bool {
        self.allowed
            && ((!self.requested && self.temporary)
                || (self.requested && enabled && !self.active && self.supported != Some(false)))
    }
}

pub struct Plugin {
    pub settings: Settings,
    rules: Option<Rc<Rules>>,
    lists: Option<Rc<ListEngine>>,
    dnr: RefCell<DnrStatus>,
    totals: Totals,
    pub error: Option<String>,
}
impl Plugin {
    pub fn open(root: &Path) -> Self {
        let read = || -> Result<Settings> {
            let path = root.join("adblock.json");
            if !path.try_exists()? {
                return Ok(Settings::default());
            }
            ensure!(
                path.metadata()?.len() <= 65536,
                "Слишком большой файл настроек AdBlock"
            );
            serde_json::from_slice::<Settings>(&fs::read(path)?)?.normalize()
        };
        let mut plugin = Self {
            settings: Settings::default(),
            rules: None,
            lists: None,
            dnr: RefCell::new(DnrStatus::read(root)),
            totals: Totals::default(),
            error: None,
        };
        if let Err(err) = read().and_then(|s| plugin.configure(root, s, false)) {
            plugin.error = Some(format!("AdBlock не запущен. {err}"));
        }
        plugin
    }
    pub fn configure(&mut self, root: &Path, settings: Settings, persist: bool) -> Result<()> {
        let mut settings = settings.normalize()?;
        let (rules, lists, warning) = if settings.enabled {
            // Reuse one immutable engine when only the allowlist changes.
            if let Some(rules) = &self.rules {
                (Some(rules.clone()), self.lists.clone(), self.error.clone())
            } else {
                let rules = match Rules::read() {
                    Ok(data) => Rc::new(data),
                    Err(e) => {
                        if !persist {
                            settings.enabled = false;
                            self.settings = settings;
                        }
                        return Err(e);
                    }
                };
                let (lists, warning) = match ListEngine::read() {
                    Ok(engine) => (Some(Rc::new(engine)), None),
                    Err(e) => (
                        None,
                        Some(format!(
                            "Расширенные списки недоступны. Работают базовые правила. {e}"
                        )),
                    ),
                };
                (Some(rules), lists, warning)
            }
        } else {
            (None, None, None)
        };
        if persist {
            crate::profile::write_json(&root.join("adblock.json"), &settings)?;
        }
        self.settings = settings;
        self.rules = rules;
        self.lists = lists;
        self.error = warning;
        Ok(())
    }
    pub fn dnr_scope(&self, private: bool) {
        if private {
            *self.dnr.borrow_mut() = DnrStatus::default();
        }
    }
    pub fn dnr_requested(&self) -> bool {
        let d = self.dnr.borrow();
        d.allowed && d.requested && self.settings.enabled
    }
    pub fn dnr_data_ready(&self) -> bool {
        self.lists.is_some()
    }
    pub fn dnr_active(&self) -> bool {
        self.dnr.borrow().active
    }
    pub fn dnr_runtime(
        &self,
        supported: bool,
        active: bool,
        temporary: bool,
        message: Option<String>,
    ) {
        let mut d = self.dnr.borrow_mut();
        d.supported = Some(supported);
        d.active = active && d.allowed;
        d.temporary = temporary;
        d.message = message;
    }
    pub fn request_dnr(&self, root: &Path, enabled: bool) -> Result<()> {
        let mut d = self.dnr.borrow_mut();
        ensure!(
            d.allowed,
            "Экспериментальный DNR недоступен в приватном профиле"
        );
        crate::profile::write_json(&root.join("adblock-dnr.json"), &DnrPreference { enabled })?;
        d.requested = enabled;
        Ok(())
    }
    pub fn status(&self) -> Value {
        let totals = self.totals.borrow();
        let d = self.dnr.borrow();
        json!({"type":"adblock","settings":self.settings,"error":self.error,
            "version":self.rules.as_ref().map(|r|&r.version),
            "backend":if d.active { "dnr-experimental" } else if self.lists.is_some() { "adblock-rust 0.14.0" } else if self.rules.is_some() { "legacy" } else { "off" },
            "dnr":{"allowed":d.allowed,"requested":d.requested,"supported":d.supported,"active":d.active,"restart_required":d.restart_required(self.settings.enabled),"message":d.message},
            "lists":self.lists.as_ref().map(|e|&e.versions),
            "blocked":totals.by_rule.values().sum::<u64>(),"excepted":totals.excepted,
            "byRule":totals.by_rule,"errors":totals.errors})
    }
    pub fn attach(&self, view: &WebView) -> Option<Subscription> {
        let rules = self.rules.as_ref()?;
        let state = Rc::new(State {
            rules: rules.clone(),
            lists: self.lists.clone(),
            generation: Cell::new(0),
            exceptions: self.settings.exceptions.clone(),
            totals: self.totals.clone(),
            active: Cell::new(true),
        });
        match Subscription::new(view, state, !self.dnr_active()) {
            Ok(s) => Some(s),
            Err(_) => {
                self.totals.borrow_mut().errors += 1;
                None
            }
        }
    }
}
static NEXT_COSMETIC_GENERATION: AtomicU64 = AtomicU64::new(1);

struct State {
    rules: Rc<Rules>,
    lists: Option<Rc<ListEngine>>,
    generation: Cell<u64>,
    exceptions: Vec<String>,
    totals: Totals,
    active: Cell<bool>,
}
fn source(core: &ICoreWebView2) -> Option<Url> {
    let mut raw = PWSTR::null();
    unsafe {
        core.Source(&mut raw).ok()?;
    }
    let u = Url::parse(&take_pwstr(raw)).ok()?;
    matches!(u.scheme(), "https" | "http").then_some(u)
}
impl State {
    fn exempt(&self, site: &str) -> bool {
        self.exceptions.iter().any(|d| matches_host(site, d))
    }
    fn request(
        &self,
        core: &ICoreWebView2,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
    ) -> windows_core::Result<()> {
        if !self.active.get() {
            return Ok(());
        }
        let mut kind = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        let mut uri = PWSTR::null();
        let mut method = PWSTR::null();
        // SAFETY: UI apartment, event-scoped args. Never replace a security
        // response or intercept an ambiguous document/worker request.
        unsafe {
            args.ResourceContext(&mut kind)?;
            if (kind != COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA
                && engine::request_type(kind).is_none())
                || args.Response().is_ok()
            {
                return Ok(());
            }
            let request = args.Request()?;
            request.Method(&mut method)?;
            request.Uri(&mut uri)?;
        }
        let method = take_pwstr(method);
        let Ok(url) = Url::parse(&take_pwstr(uri)) else {
            return Ok(());
        };
        let Some(page) = source(core) else {
            return Ok(());
        };
        let exempt = self.exempt(page.host_str().unwrap_or_default());
        let legacy = self.rules.matching_rule(&url, kind);
        let rule = if kind == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
            // Never apply imported rules to media, titles or shared CDN URLs.
            legacy
        } else if let Some(lists) = &self.lists {
            lists.reason(&url, &page, kind, &method, legacy)
        } else {
            legacy
        };
        let Some(rule) = rule else {
            return Ok(());
        };
        if exempt {
            // Keep counters of requests that would have matched, but the user's
            // exception takes priority over every filter before any interception.
            self.totals.borrow_mut().excepted += 1;
            return Ok(());
        }
        unsafe {
            let env = core.cast::<ICoreWebView2_2>()?.Environment()?;
            let response = env.CreateWebResourceResponse(
                None,
                204,
                w!("No Content"),
                w!("Cache-Control: no-store"),
            )?;
            args.SetResponse(&response)?;
        }
        *self
            .totals
            .borrow_mut()
            .by_rule
            .entry(rule.to_owned())
            .or_default() += 1;
        Ok(())
    }
    fn style(self: &Rc<Self>, core: &ICoreWebView2, scan: bool) {
        let Some(page) = source(core) else { return };
        let Some(site) = page.host_str() else { return };
        let enabled = self.active.get() && !self.exempt(site);
        let plan = if enabled {
            self.lists.as_ref().map(|lists| lists.cosmetics(&page))
        } else {
            None
        };
        let generation = NEXT_COSMETIC_GENERATION.fetch_add(1, Ordering::Relaxed);
        self.generation.set(generation);
        let base = self.rules.script_with_plan(site, enabled, plan.as_ref());
        // Match the exact URL to avoid applying stale SPA rules. The separate
        // generic stylesheet is cleared whenever the page policy changes.
        let script = format!(
            "(()=>{{if(location.href!=={})return false;{};return {base};}})()",
            json!(page.as_str()),
            generic_style(&page, "", generation, true)
        );
        let totals = self.totals.clone();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |result, value| {
            if result.is_err() || value == "null" {
                totals.borrow_mut().errors += 1;
            }
            Ok(())
        }));
        if unsafe { core.ExecuteScript(&HSTRING::from(script), &done) }.is_err() {
            self.totals.borrow_mut().errors += 1;
        }
        if scan && plan.is_some_and(|p| !p.generichide) {
            self.scan_generic(core, page, generation);
        }
    }
    fn scan_generic(self: &Rc<Self>, core: &ICoreWebView2, page: Url, generation: u64) {
        // One local, bounded scan on DOM readiness/SPA changes. No webpage-to-
        // host channel, text extraction, timers or polling. Never retain DOM data.
        let script = format!(
            "(()=>{{if(window.top!==window||location.href!=={})return null;const classes=new Set(),ids=new Set(),walker=document.createTreeWalker(document,NodeFilter.SHOW_ELEMENT);let n,count=0,scanned=0;while((n=walker.nextNode())&&count++<4096){{if(n.id&&n.id.length<=128&&ids.size<1024)ids.add(n.id);for(const c of n.classList){{if(++scanned>8192||classes.size>=2048)break;if(c.length<=128)classes.add(c)}}}}return {{classes:[...classes],ids:[...ids]}};}})()",
            json!(page.as_str())
        );
        let weak = Rc::downgrade(self);
        let current = core.clone();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |result, value| {
            let Some(state) = weak.upgrade() else {
                return Ok(());
            };
            if !state.active.get()
                || state.generation.get() != generation
                || source(&current).as_ref() != Some(&page)
                || result.is_err()
                || value.len() > 256 * 1024
            {
                return Ok(());
            }
            let Ok(tokens) = serde_json::from_str::<Tokens>(&value) else {
                return Ok(());
            };
            if tokens.classes.len() > 2048
                || tokens.ids.len() > 1024
                || tokens
                    .classes
                    .iter()
                    .chain(&tokens.ids)
                    .any(|t| t.len() > 512)
            {
                return Ok(());
            }
            let Some(lists) = &state.lists else {
                return Ok(());
            };
            let css = lists.generic_css(&page, &tokens.classes, &tokens.ids);
            let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
            if unsafe {
                current.ExecuteScript(
                    &HSTRING::from(generic_style(&page, &css, generation, false)),
                    &done,
                )
            }
            .is_err()
            {
                state.totals.borrow_mut().errors += 1;
            }
            Ok(())
        }));
        if unsafe { core.ExecuteScript(&HSTRING::from(script), &done) }.is_err() {
            self.totals.borrow_mut().errors += 1;
        }
    }
}

#[derive(Deserialize)]
struct Tokens {
    classes: Vec<String>,
    ids: Vec<String>,
}

fn generic_style(page: &Url, css: &str, generation: u64, reset: bool) -> String {
    // A separate sheet preserves the normal player observer's click lifecycle.
    // Clear it on disable/exclusion/navigation with the same owned key.
    format!(
        r#"((url,css,generation,reset)=>{{if(window.top!==window||location.href!==url)return false;const stamp=Symbol.for('lightning.adblock.generic.generation'),key=Symbol.for('lightning.adblock.generic');if(reset)document[stamp]=generation;else if(document[stamp]!==generation)return false;const old=document[key];if(old)old.abort();if(!css)return true;const sheet=new CSSStyleSheet();sheet.replaceSync(css);document.adoptedStyleSheets.push(sheet);const controller=new AbortController();document[key]=controller;controller.signal.addEventListener('abort',()=>{{document.adoptedStyleSheets=document.adoptedStyleSheets.filter(s=>s!==sheet);delete document[key]}},{{once:true}});window.addEventListener('pagehide',()=>{{if(document[stamp]===generation)delete document[stamp];controller.abort()}},{{signal:controller.signal}});return true}})({},{},{},{})"#,
        json!(page.as_str()),
        json!(css),
        json!(generation.to_string()),
        json!(reset)
    )
}

pub struct Subscription {
    core: ICoreWebView2_22,
    state: Rc<State>,
    filters: Vec<(HSTRING, COREWEBVIEW2_WEB_RESOURCE_CONTEXT)>,
    request: Option<i64>,
    loading: Option<i64>,
    source_changed: Option<i64>,
    dom: Option<i64>,
    completed: Option<i64>,
}
// Service worker requests may be dispatched to multiple tabs without a
// unique owning page. Limit scope to requests attributable to a document.
const DOCUMENT: COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS =
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT;
const ALL: COREWEBVIEW2_WEB_RESOURCE_CONTEXT = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
impl Subscription {
    fn new(view: &WebView, state: Rc<State>, network: bool) -> windows_core::Result<Self> {
        let core = view.webview().cast::<ICoreWebView2_22>()?;
        let mut sub = Self {
            core,
            state: state.clone(),
            filters: Vec::new(),
            request: None,
            loading: None,
            source_changed: None,
            dom: None,
            completed: None,
        };
        let handler_state = state.clone();
        let request = WebResourceRequestedEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args)
                && handler_state.request(&core, &args).is_err()
            {
                handler_state.totals.borrow_mut().errors += 1;
            }
            Ok(())
        }));
        // ContentLoading is the first point where Source identifies the new
        // document. Apply site policy before waiting for deferred site scripts.
        let early_state = state.clone();
        let loading = ContentLoadingEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args)
                && early_state.active.get()
            {
                let mut error_page = windows_core::BOOL::default();
                unsafe { args.IsErrorPage(&mut error_page)? };
                if !error_page.as_bool() {
                    early_state.style(&core, false);
                }
            }
            Ok(())
        }));
        let history_state = state.clone();
        let changed = SourceChangedEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args)
                && history_state.active.get()
            {
                let mut new_document = windows_core::BOOL::default();
                unsafe {
                    args.IsNewDocument(&mut new_document)?;
                }
                if !new_document.as_bool() {
                    history_state.style(&core, true);
                }
            }
            Ok(())
        }));
        let dom_state = state.clone();
        let last_dom = Rc::new(Cell::new(None));
        let seen = last_dom.clone();
        let dom = DOMContentLoadedEventHandler::create(Box::new(move |core, args| {
            if let Some(core) = core
                && dom_state.active.get()
            {
                let mut id = 0;
                if let Some(args) = args {
                    unsafe { args.NavigationId(&mut id)? };
                    seen.set(Some(id));
                }
                dom_state.style(&core, true);
            }
            Ok(())
        }));
        // Cached documents clean up on pagehide. Reapply the current policy
        // on history restores that complete without a new DOMContentLoaded.
        let finish_state = state.clone();
        let completed = NavigationCompletedEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args)
                && finish_state.active.get()
            {
                let mut id = 0;
                let mut success = windows_core::BOOL::default();
                unsafe {
                    args.NavigationId(&mut id)?;
                    args.IsSuccess(&mut success)?;
                }
                if success.as_bool() && last_dom.get() != Some(id) {
                    finish_state.style(&core, true);
                }
            }
            Ok(())
        }));
        // SAFETY: subscriptions stay on the WebView's UI thread. Drop rolls
        // back only the filters successfully registered by this instance.
        unsafe {
            let mut token = 0;
            if network {
                sub.core.add_WebResourceRequested(&request, &mut token)?;
                sub.request = Some(token);
            }
            sub.core.add_ContentLoading(&loading, &mut token)?;
            sub.loading = Some(token);
            sub.core.add_SourceChanged(&changed, &mut token)?;
            sub.source_changed = Some(token);
            sub.core.add_DOMContentLoaded(&dom, &mut token)?;
            sub.dom = Some(token);
            sub.core.add_NavigationCompleted(&completed, &mut token)?;
            sub.completed = Some(token);
            if network {
                for pattern in state.rules.patterns() {
                    let p = HSTRING::from(pattern);
                    sub.core
                        .AddWebResourceRequestedFilterWithRequestSourceKinds(&p, ALL, DOCUMENT)?;
                    sub.filters.push((p, ALL));
                }
                if state.lists.is_some() {
                    // Let WebView2 reject unrelated contexts before dispatching Rust callbacks.
                    for kind in engine::CONTEXTS {
                        for pattern in ["http://*", "https://*"] {
                            let p = HSTRING::from(pattern);
                            sub.core
                                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                                    &p, *kind, DOCUMENT,
                                )?;
                            sub.filters.push((p, *kind));
                        }
                    }
                }
            }
        }
        state.style(&sub.core, true);
        Ok(sub)
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        self.state.active.set(false);
        unsafe {
            if let Some(token) = self.request.take() {
                let _ = self.core.remove_WebResourceRequested(token);
            }
            if let Some(token) = self.loading.take() {
                let _ = self.core.remove_ContentLoading(token);
            }
            if let Some(token) = self.source_changed.take() {
                let _ = self.core.remove_SourceChanged(token);
            }
            if let Some(token) = self.dom.take() {
                let _ = self.core.remove_DOMContentLoaded(token);
            }
            if let Some(token) = self.completed.take() {
                let _ = self.core.remove_NavigationCompleted(token);
            }
            for (p, kind) in self.filters.drain(..) {
                let _ = self
                    .core
                    .RemoveWebResourceRequestedFilterWithRequestSourceKinds(&p, kind, DOCUMENT);
            }
        }
        self.state.style(&self.core, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &str = include_str!("../../plugins/lightning-adblock.json");
    #[test]
    fn dnr_opt_in_separate_default_off_and_private_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let plugin = Plugin::open(root);
        let d = &plugin.status()["dnr"];
        assert_eq!(d["requested"], false);
        assert_eq!(d["supported"], Value::Null);
        assert_eq!(d["active"], false);
        assert_eq!(d["restart_required"], false);
        plugin.request_dnr(root, true).unwrap();
        assert!(!root.join("adblock.json").exists());
        let mut reopened = Plugin::open(root);
        reopened.settings.enabled = true;
        assert!(reopened.dnr_requested());
        assert_eq!(reopened.status()["dnr"]["restart_required"], true);
        reopened.dnr_runtime(true, true, true, None);
        assert_eq!(reopened.status()["backend"], "dnr-experimental");
        assert_eq!(reopened.status()["dnr"]["restart_required"], false);
        reopened.dnr_runtime(true, false, true, None);
        reopened.request_dnr(root, false).unwrap();
        assert_eq!(reopened.status()["dnr"]["restart_required"], true);
        reopened.dnr_scope(true);
        assert_eq!(reopened.status()["dnr"]["allowed"], false);
        assert!(!reopened.dnr_requested());
        assert!(reopened.request_dnr(root, true).is_err());
    }

    #[test]
    fn matching_is_by_host_and_path_not_text() {
        let r = Rules::parse(DATA).unwrap();
        for s in [
            "https://cdn.doubleclick.net/ad",
            "https://DOUBLECLICK.net./x",
            "http://localhost:1919/ads/banner.js",
        ] {
            assert!(r.rule(&Url::parse(s).unwrap()).is_some(), "{s}");
        }
        for s in [
            "https://notdoubleclick.net/x",
            "https://doubleclick.net.invalid/",
            "https://example.org/ads-news/test",
            "https://example.org/?q=/ads/",
            "https://example.org/?from=doubleclick.net",
            "https://www.youtube.com/youtubei/v1/player",
            "https://r.googlevideo.com/videoplayback",
        ] {
            assert!(r.rule(&Url::parse(s).unwrap()).is_none(), "{s}");
        }
        assert!(Rules::parse(&format!("{DATA} ")).is_err());
        assert!(r.css("www.youtube.com").contains("ytd-ad-slot"));
        assert!(!r.css("notyoutube.com").contains("ytd-ad-slot"));
    }
    #[test]
    fn generic_ad_paths_are_not_business_api_filters() {
        let rules = Rules::parse(DATA).unwrap();
        for path in [
            "/ads/accounts.json",
            "/adserver/status.json",
            "/ads/banner.js",
        ] {
            let url = Url::parse(&format!("https://example.org{path}")).unwrap();
            for kind in [
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
            ] {
                assert!(rules.matching_rule(&url, kind).is_none());
            }
        }
        for path in ["/assets/ads/banner.js", "/static/ads/image.png"] {
            let url = Url::parse(&format!("https://example.org{path}")).unwrap();
            assert!(rules.rule(&url).is_some());
        }
    }
    #[test]
    fn media_requires_a_dedicated_ad_host() {
        let rules = Rules::parse(DATA).unwrap();
        let media = |s| {
            rules.matching_rule(
                &Url::parse(s).unwrap(),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
            )
        };
        assert_eq!(
            media("https://ads.youtube.com/test.mp4"),
            Some("ads.youtube.com")
        );
        for url in [
            "https://www.youtube.com/api/stats/ads",
            "https://example.org/ads/movie.mp4",
            "https://rr1.googlevideo.com/videoplayback?adformat=1",
        ] {
            assert!(media(url).is_none(), "{url}");
        }
    }
    #[test]
    fn youtube_rules_leave_playback_and_unrelated_sites_alone() {
        let rules = Rules::parse(DATA).unwrap();
        for path in &rules.youtube_endpoints {
            let target = Url::parse(&format!("https://www.youtube.com{path}?id=123")).unwrap();
            assert_eq!(rules.rule(&target), Some(path.as_str()));
            assert!(rules.patterns().any(|p| p.contains(path)));
            for url in [
                format!("https://notyoutube.com{path}"),
                format!("https://youtube.com.invalid{path}"),
                format!("https://www.youtube.com/watch?next={path}"),
                format!("https://www.youtube.com{path}-other"),
            ] {
                assert!(rules.rule(&Url::parse(&url).unwrap()).is_none(), "{url}");
            }
        }
        for url in [
            "https://www.youtube.com/youtubei/v1/next",
            "https://www.youtube.com/api/stats/playback",
            "https://rr1.googlevideo.com/videoplayback?adformat=1",
            "https://www.youtube.com/s/player/abc/base.js",
        ] {
            assert!(rules.rule(&Url::parse(url).unwrap()).is_none(), "{url}");
        }
        let css = rules.css("www.youtube.com");
        assert!(css.contains(".ytp-ad-button-link"));
        assert!(css.contains(":not(:has(:is(button.ytp-skip-ad-button"));
        assert!(!rules.css("example.org").contains(".ytp-ad-button-link"));
        let active = rules.script("www.youtube.com", true);
        assert!(active.contains("yt-navigate-finish"));
        for script in [
            rules.script("www.youtube.com", false),
            rules.script("studio.youtube.com", true),
            rules.script("youtube.com.invalid", true),
            rules.script("example.com", true),
        ] {
            assert!(!script.contains("MutationObserver"));
        }
    }
    #[test]
    fn exceptions_are_scoped() {
        let settings = |s: &str| {
            Settings {
                enabled: true,
                exceptions: vec![s.into()],
            }
            .normalize()
        };
        for bad in [
            "",
            "*.org",
            "domain.com:8080",
            "x/y",
            "a b",
            "https://x",
            "user@x",
            "x..y",
        ] {
            assert!(settings(bad).is_err(), "{bad}");
        }
        assert_eq!(
            settings("Example.ORG.").unwrap().exceptions,
            vec!["example.org"]
        );
        assert_eq!(
            settings("пример.рф").unwrap().exceptions,
            vec!["xn--e1afmkfd.xn--p1ai"]
        );
        assert!(matches_host("a.example.org", "example.org"));
        assert!(!matches_host("aexample.org", "example.org"));
    }
    #[test]
    fn default_off_and_no_profile_write() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = Plugin::open(dir.path());
        assert!(!plugin.settings.enabled && plugin.rules.is_none());
        assert!(!dir.path().join("adblock.json").exists());
    }
}
