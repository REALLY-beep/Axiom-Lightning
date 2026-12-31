//! Optional first-party adapter. Rule data is separate from the EXE. Only the
//! shipped revision is trusted. No list updates or third-party script execution.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::Path,
    rc::Rc,
};
use url::{Host, Url};
use webview2_com::{
    ContentLoadingEventHandler, DOMContentLoadedEventHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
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
    fn css(&self, site: &str) -> String {
        let mut selectors = self.hide.clone();
        if matches_host(site, "youtube.com") {
            selectors.extend(self.youtube_hide.iter().cloned());
        }
        format!("{}{{display:none!important}}", selectors.join(","))
    }
    fn script(&self, site: &str, enabled: bool) -> String {
        // Only the public video site gets the player observer. Send no site
        // exceptions, browsing data, host objects or IPC to the document.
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
            self.css(site)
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

pub struct Plugin {
    pub settings: Settings,
    rules: Option<Rc<Rules>>,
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
        let rules = if settings.enabled {
            match Rules::read() {
                Ok(data) => Some(Rc::new(data)),
                Err(e) => {
                    if !persist {
                        settings.enabled = false;
                        self.settings = settings;
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };
        if persist {
            crate::profile::write_json(&root.join("adblock.json"), &settings)?;
        }
        self.settings = settings;
        self.rules = rules;
        self.error = None;
        Ok(())
    }
    pub fn status(&self) -> Value {
        let totals = self.totals.borrow();
        json!({"type":"adblock","settings":self.settings,"error":self.error,
            "version":self.rules.as_ref().map(|r|&r.version),
            "blocked":totals.by_rule.values().sum::<u64>(),"excepted":totals.excepted,
            "byRule":totals.by_rule,"errors":totals.errors})
    }
    pub fn attach(&self, view: &WebView) -> Option<Subscription> {
        let rules = self.rules.as_ref()?;
        let state = Rc::new(State {
            rules: rules.clone(),
            exceptions: self.settings.exceptions.clone(),
            totals: self.totals.clone(),
            active: Cell::new(true),
        });
        match Subscription::new(view, state) {
            Ok(s) => Some(s),
            Err(_) => {
                self.totals.borrow_mut().errors += 1;
                None
            }
        }
    }
}
struct State {
    rules: Rc<Rules>,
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
        // SAFETY: UI apartment, event-scoped args. Leave navigations and
        // responses from Lightning's existing security filters untouched.
        unsafe {
            args.ResourceContext(&mut kind)?;
            if kind == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT || args.Response().is_ok() {
                return Ok(());
            }
            args.Request()?.Uri(&mut uri)?;
        }
        let Ok(url) = Url::parse(&take_pwstr(uri)) else {
            return Ok(());
        };
        let Some(rule) = self.rules.matching_rule(&url, kind) else {
            return Ok(());
        };
        let Some(page) = source(core) else {
            return Ok(());
        };
        if self.exempt(page.host_str().unwrap_or_default()) {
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
    fn style(&self, core: &ICoreWebView2) {
        let Some(page) = source(core) else { return };
        let Some(site) = page.host_str() else { return };
        let enabled = self.active.get() && !self.exempt(site);
        let script = self.rules.script(site, enabled);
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
    }
}

pub struct Subscription {
    core: ICoreWebView2_22,
    state: Rc<State>,
    filters: Vec<HSTRING>,
    request: Option<i64>,
    loading: Option<i64>,
    dom: Option<i64>,
    completed: Option<i64>,
}
// Service worker requests may be dispatched to multiple tabs without a
// unique owning page. Limit scope to requests attributable to a document.
const DOCUMENT: COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS =
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT;
const ALL: COREWEBVIEW2_WEB_RESOURCE_CONTEXT = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
impl Subscription {
    fn new(view: &WebView, state: Rc<State>) -> windows_core::Result<Self> {
        let core = view.webview().cast::<ICoreWebView2_22>()?;
        let mut sub = Self {
            core,
            state: state.clone(),
            filters: Vec::new(),
            request: None,
            loading: None,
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
                    early_state.style(&core);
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
                dom_state.style(&core);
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
                    finish_state.style(&core);
                }
            }
            Ok(())
        }));
        // SAFETY: subscriptions stay on the WebView's UI thread. Drop rolls
        // back only the filters successfully registered by this instance.
        unsafe {
            let mut token = 0;
            sub.core.add_WebResourceRequested(&request, &mut token)?;
            sub.request = Some(token);
            sub.core.add_ContentLoading(&loading, &mut token)?;
            sub.loading = Some(token);
            sub.core.add_DOMContentLoaded(&dom, &mut token)?;
            sub.dom = Some(token);
            sub.core.add_NavigationCompleted(&completed, &mut token)?;
            sub.completed = Some(token);
            for pattern in state.rules.patterns() {
                let p = HSTRING::from(pattern);
                sub.core
                    .AddWebResourceRequestedFilterWithRequestSourceKinds(&p, ALL, DOCUMENT)?;
                sub.filters.push(p);
            }
        }
        state.style(&sub.core);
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
            if let Some(token) = self.dom.take() {
                let _ = self.core.remove_DOMContentLoaded(token);
            }
            if let Some(token) = self.completed.take() {
                let _ = self.core.remove_NavigationCompleted(token);
            }
            for p in self.filters.drain(..) {
                let _ = self
                    .core
                    .RemoveWebResourceRequestedFilterWithRequestSourceKinds(&p, ALL, DOCUMENT);
            }
        }
        self.state.style(&self.core);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &str = include_str!("../../plugins/lightning-adblock.json");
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
