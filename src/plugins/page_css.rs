//! SDK 0.2 declarative page CSS. Manifests carry only host/path scoped CSS
//! text; the host compiles it into one constructed stylesheet per document.
//! No page code, DOM access, network permission or IPC is added.
use std::{cell::Cell, rc::Rc};

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use webview2_com::{
    ContentLoadingEventHandler, DOMContentLoadedEventHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler, SourceChangedEventHandler,
    take_pwstr,
};
use windows_core::{HSTRING, Interface, PWSTR};
use wry::{WebView, WebViewExtWindows};

const MAX_RULES: usize = 16;
const MAX_DOMAINS: usize = 16;
const MAX_PATHS: usize = 16;
const MAX_CSS_BYTES: usize = 32 * 1024;
const MAX_PATH_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub(crate) domains: Vec<String>,
    #[serde(default)]
    pub(crate) paths: Vec<String>,
    pub(crate) css: String,
}

/// Validates and canonicalises the rules of one `page.css` permission.
/// Domains are folded to lowercase without an optional `*.` prefix; a bare
/// hostname always covers itself and all of its subdomains.
pub(super) fn validate(rules: &mut [Rule]) -> Result<(), String> {
    if !(1..=MAX_RULES).contains(&rules.len()) {
        return Err("Раздел page.css должен содержать от 1 до 16 правил".into());
    }
    for rule in rules.iter_mut() {
        if rule.domains.is_empty() || rule.domains.len() > MAX_DOMAINS {
            return Err("В правиле page.css укажите от 1 до 16 доменов".into());
        }
        let mut domains: Vec<String> = Vec::with_capacity(rule.domains.len());
        for raw in &rule.domains {
            let domain = normalize_domain(raw).ok_or(
                "Домен page.css должен быть именем сайта без схемы, порта и пути; допустим префикс *.",
            )?;
            if !domains.contains(&domain) {
                domains.push(domain);
            }
        }
        rule.domains = domains;
        if rule.paths.len() > MAX_PATHS {
            return Err("В правиле page.css можно указать до 16 путей".into());
        }
        let mut paths: Vec<String> = Vec::with_capacity(rule.paths.len());
        for raw in &rule.paths {
            if !valid_path(raw) {
                return Err(
                    "Путь page.css должен начинаться с /, не содержать пробелов, ? # * \\ и быть не длиннее 256 байт"
                        .into(),
                );
            }
            if !paths.iter().any(|path| path == raw) {
                paths.push(raw.clone());
            }
        }
        rule.paths = paths;
        check_css(&rule.css)?;
    }
    Ok(())
}

fn normalize_domain(raw: &str) -> Option<String> {
    let raw = raw.strip_prefix("*.").unwrap_or(raw);
    if raw.is_empty() || raw.len() > 253 || !raw.is_ascii() {
        return None;
    }
    if raw.starts_with('.') || raw.ends_with('.') {
        return None;
    }
    let valid = raw.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    valid.then(|| raw.to_ascii_lowercase())
}

fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES
        && path.starts_with('/')
        && path
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b) && !matches!(b, b'?' | b'#' | b'*' | b'\\'))
}

/// Builds a lowercase probe of the CSS with comments removed, CSS escapes
/// decoded and whitespace/control characters dropped. Joining tokens can only
/// make detection stricter, so an obfuscated `@\69 mport` or `u\72 l(...)`
/// cannot hide from the policy checks below.
fn css_probe(css: &str) -> Result<String, String> {
    let chars: Vec<char> = css.chars().collect();
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if quote.is_none() && c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            let mut closed = false;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("Незакрытый комментарий в CSS".into());
            }
            continue;
        }
        if c == '\\' {
            i += 1;
            let Some(&next) = chars.get(i) else {
                break;
            };
            if matches!(next, '\n' | '\r' | '\x0c') {
                if next == '\r' && chars.get(i + 1) == Some(&'\n') {
                    i += 1;
                }
                i += 1;
                continue;
            }
            if next.is_ascii_hexdigit() {
                let mut value = 0u32;
                let mut digits = 0;
                while digits < 6
                    && let Some(&h) = chars.get(i)
                    && let Some(d) = h.to_digit(16)
                {
                    value = value * 16 + d;
                    i += 1;
                    digits += 1;
                }
                if chars
                    .get(i)
                    .is_some_and(|w| matches!(w, ' ' | '\t' | '\n' | '\r' | '\x0c'))
                {
                    i += 1;
                }
                let decoded = if value == 0 {
                    '\u{fffd}'
                } else {
                    char::from_u32(value).unwrap_or('\u{fffd}')
                };
                if !decoded.is_ascii_whitespace() && !decoded.is_control() {
                    out.push(decoded.to_ascii_lowercase());
                }
                continue;
            }
            out.push(next.to_ascii_lowercase());
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            if c == '\n' || c == '\r' || c == '\x0c' {
                return Err("Незакрытая строка в CSS".into());
            }
            out.push(c.to_ascii_lowercase());
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() || c.is_control() {
            i += 1;
            continue;
        }
        out.push(c.to_ascii_lowercase());
        i += 1;
    }
    if quote.is_some() {
        return Err("Незакрытая строка в CSS".into());
    }
    Ok(out)
}

fn check_css(css: &str) -> Result<(), String> {
    if css.trim().is_empty() {
        return Err("CSS в правиле page.css не должен быть пустым".into());
    }
    if css.len() > MAX_CSS_BYTES {
        return Err("CSS в правиле page.css больше 32 КиБ".into());
    }
    if css
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c'))
    {
        return Err("CSS содержит управляющие символы".into());
    }
    let probe = css_probe(css)?;
    for (needle, message) in [
        ("@import", "CSS не может использовать @import"),
        ("expression(", "CSS не может использовать expression("),
        ("javascript:", "CSS не может использовать javascript:"),
        (
            "image-set(",
            "CSS не может загружать изображения через image-set(",
        ),
        ("src(", "CSS не может использовать функцию src("),
        ("</style", "CSS не может содержать </style"),
    ] {
        if probe.contains(needle) {
            return Err(message.into());
        }
    }
    // Network access is a separate permission that does not exist yet. Only
    // inline data: URLs are inert in CSS; every other url(...) is rejected.
    let mut rest = probe.as_str();
    while let Some(at) = rest.find("url(") {
        let arg = rest[at + 4..].trim_start_matches(['"', '\'']);
        if !arg.starts_with("data:") {
            return Err("CSS может использовать url() только с data: URL".into());
        }
        rest = arg;
    }
    Ok(())
}

pub(super) fn host_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    // The shell and other internal Lightning pages never accept page CSS.
    if host == "lightning.localhost" || host.ends_with(".lightning.localhost") {
        return false;
    }
    !domain.is_empty()
        && (host == domain
            || host
                .strip_suffix(domain.as_str())
                .is_some_and(|prefix| prefix.ends_with('.')))
}

/// A path rule is a segment prefix: `/watch` covers `/watch`, `/watch/` and
/// everything below, but not `/watcher`. `/` covers every path.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn path_matches(prefix: &str, path: &str) -> bool {
    if prefix == "/" {
        return true;
    }
    if prefix.ends_with('/') {
        path.starts_with(prefix)
    } else {
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

impl Rule {
    fn host_matches(&self, url: &Url) -> bool {
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        self.domains.iter().any(|domain| host_matches(host, domain))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn matches(&self, url: &Url) -> bool {
        self.host_matches(url)
            && (self.paths.is_empty()
                || self
                    .paths
                    .iter()
                    .any(|prefix| path_matches(prefix, url.path())))
    }
}

/// Immutable list of active page CSS rules from all loaded, approved plugins,
/// in registry and manifest order. Disabled, unloaded and unauthorised
/// plugins are never part of a snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    rules: Vec<Rule>,
}

impl Snapshot {
    pub(super) fn extend(&mut self, rules: &[Rule]) {
        self.rules.extend_from_slice(rules);
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn rules(&self) -> usize {
        self.rules.len()
    }

    /// CSS that applies to `url`, concatenated with newlines in plugin order.
    /// The runtime script mirrors this matcher in the page for SPA navigation;
    /// this host-side assembly is the reference implementation and public
    /// registry query for the active URL.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn css_for(&self, url: &Url) -> String {
        let mut out = String::new();
        for rule in self.rules.iter().filter(|rule| rule.matches(url)) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&rule.css);
        }
        out
    }

    /// Self-contained top-frame script. Only rules whose domain matches the
    /// current URL host are embedded; path filtering runs inside the page so
    /// SPA navigation between `/` and `/watch` updates the same stylesheet.
    /// For a non-matching URL or an empty snapshot the payload is `[]`, which
    /// makes the script remove any previously installed sheet.
    pub fn script_for(&self, url: &Url) -> String {
        let payload: Vec<Value> = self
            .rules
            .iter()
            .filter(|rule| rule.host_matches(url))
            .map(|rule| json!({"d": rule.domains, "p": rule.paths, "c": rule.css}))
            .collect();
        format!("{}({})", include_str!("page-css.js"), json!(payload))
    }
}

struct State {
    snapshot: Snapshot,
    active: Cell<bool>,
}

impl State {
    fn style(&self, core: &ICoreWebView2) {
        let Some(url) = source(core) else {
            return;
        };
        // A dropped subscription executes an empty snapshot once, removing the
        // constructed sheet from a document that stays alive.
        let script = if self.active.get() {
            self.snapshot.script_for(&url)
        } else {
            Snapshot::default().script_for(&url)
        };
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |_result, _value| Ok(())));
        // SAFETY: UI apartment, current document; the script is a fixed local
        // function with JSON data and exposes no host objects or IPC.
        let _ = unsafe { core.ExecuteScript(&HSTRING::from(script), &done) };
    }
}

fn source(core: &ICoreWebView2) -> Option<Url> {
    let mut raw = PWSTR::null();
    // SAFETY: UI apartment, `raw` is released by take_pwstr on success.
    unsafe {
        core.Source(&mut raw).ok()?;
    }
    let url = Url::parse(&take_pwstr(raw)).ok()?;
    matches!(url.scheme(), "https" | "http").then_some(url)
}

/// Subscribes one page WebView to declarative CSS injection. Runs only in the
/// top-level document and never intercepts network requests.
pub struct Subscription {
    // DOMContentLoaded is an ICoreWebView2_2 member; everything else is on
    // ICoreWebView2, so page CSS does not require a newer runtime than AdBlock.
    core: ICoreWebView2_2,
    state: Rc<State>,
    loading: Option<i64>,
    source_changed: Option<i64>,
    dom: Option<i64>,
    completed: Option<i64>,
}

impl Subscription {
    fn new(view: &WebView, snapshot: Snapshot) -> windows_core::Result<Self> {
        let core = view.webview().cast::<ICoreWebView2_2>()?;
        let state = Rc::new(State {
            snapshot,
            active: Cell::new(true),
        });
        let mut sub = Self {
            core,
            state: state.clone(),
            loading: None,
            source_changed: None,
            dom: None,
            completed: None,
        };
        // ContentLoading is the first point where Source identifies the new
        // document, so matching CSS is installed before first paint completes.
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
        // Same-document History API transitions do not necessarily emit the
        // loading events. Refresh the current snapshot on SourceChanged so a
        // path-scoped sheet cannot persist on the wrong SPA route even when
        // the page has no site-specific event or modern Navigation API.
        let history_state = state.clone();
        let changed = SourceChangedEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args)
                && history_state.active.get()
            {
                let mut new_document = windows_core::BOOL::default();
                unsafe { args.IsNewDocument(&mut new_document)? };
                if !new_document.as_bool() {
                    history_state.style(&core);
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
        // History restores and cached documents may skip DOMContentLoaded.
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
        // back only the handlers registered by this instance.
        unsafe {
            let mut token = 0;
            sub.core.add_ContentLoading(&loading, &mut token)?;
            sub.loading = Some(token);
            sub.core.add_SourceChanged(&changed, &mut token)?;
            sub.source_changed = Some(token);
            sub.core.add_DOMContentLoaded(&dom, &mut token)?;
            sub.dom = Some(token);
            sub.core.add_NavigationCompleted(&completed, &mut token)?;
            sub.completed = Some(token);
        }
        state.style(&sub.core);
        Ok(sub)
    }
}

pub fn attach(view: &WebView, snapshot: Snapshot) -> Option<Subscription> {
    if snapshot.is_empty() {
        return None;
    }
    Subscription::new(view, snapshot).ok()
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.state.active.set(false);
        // SAFETY: UI thread; tokens belong to this subscription.
        unsafe {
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
        }
        self.state.style(&self.core);
    }
}
