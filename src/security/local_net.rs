//! На основе Axiom src/tabs/local_net.rs, © 2026 Axiom contributors, MIT.
//! Для подресурсов запрещаем переход к более локальному адресу. Проверка
//! работает по URL, поэтому не видит адрес, полученный позже от DNS.

use std::{cell::RefCell, net::IpAddr, rc::Rc};

use url::{Host, Url};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL, ICoreWebView2, ICoreWebView2_2,
        ICoreWebView2_22, ICoreWebView2WebResourceRequestedEventArgs,
    },
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows_core::{BOOL, HSTRING, Interface, PWSTR, Result, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Space {
    Loopback,
    Private,
    Public,
}

fn space_of_ip(ip: IpAddr) -> Space {
    // ::ffff:a.b.c.d — тот же IPv4.
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            // 0.0.0.0 — тоже этот компьютер.
            if a == 127 || a == 0 {
                Space::Loopback
            } else if a == 10
                || (a == 172 && b & 0xf0 == 16)
                || (a == 192 && b == 168)
                // link-local и CGNAT (100.64/10).
                || (a == 169 && b == 254)
                || (a == 100 && b & 0xc0 == 64)
            {
                Space::Private
            } else {
                Space::Public
            }
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            if v6.is_loopback() || v6.is_unspecified() {
                Space::Loopback
            // fc00::/7 (ULA), fe80::/10 (link-local), fec0::/10 (старый site-local).
            } else if first & 0xfe00 == 0xfc00 || first & 0xff80 == 0xfe80 {
                Space::Private
            } else {
                Space::Public
            }
        }
    }
}

fn space_of(raw: &str) -> Option<Space> {
    let url = Url::parse(raw.strip_prefix("blob:").unwrap_or(raw)).ok()?;
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
        return None;
    }
    Some(match url.host()? {
        Host::Ipv4(ip) => space_of_ip(ip.into()),
        Host::Ipv6(ip) => space_of_ip(ip.into()),
        Host::Domain(domain) => {
            let host = domain.trim_end_matches('.');
            if host == "localhost" || host.ends_with(".localhost") {
                Space::Loopback
            } else if host.ends_with(".local") || !host.contains('.') {
                Space::Private
            } else {
                Space::Public
            }
        }
    })
}

fn crosses_into_local(page: &str, target: &str) -> bool {
    match space_of(target) {
        None | Some(Space::Public) => false,
        Some(to) => to < space_of(page).unwrap_or(Space::Public),
    }
}

// Фильтруем в движке, чтобы не пропускать весь трафик через UI-поток.
// Однословные имена вроде "router" выборочные фильтры не охватывают.
// WebView2 сопоставляет шаблоны с каноническими адресами без фрагмента.
const PATTERNS: &[&str] = &[
    "*://localhost*",
    "*://*.localhost*",
    "*://127.*",
    "*://0.*",
    "*://10.*",
    "*://172.*",
    "*://192.168.*",
    "*://169.254.*",
    "*://100.*",
    "*://[*",
    "*://*.local",
    "*://*.local/*",
    "*://*.local:*",
    "*://*.local.*",
    "*://*@*",
];

/// У одной вкладки ровно одно исключение для перехода главного документа.
/// Исчезает после первого совпадения или окончания соответствующего перехода.
#[derive(Default)]
struct Navigation(Option<(u64, String)>);

impl Navigation {
    fn start(&mut self, id: u64, mut uri: String) {
        if let Some(hash) = uri.find('#') {
            uri.truncate(hash);
        }
        self.0 = Some((id, uri));
    }

    fn finish(&mut self, id: u64) {
        if self.0.as_ref().is_some_and(|(pending, _)| *pending == id) {
            self.0 = None;
        }
    }

    fn take_document(&mut self, target: &str) -> bool {
        let target = target.split_once('#').map_or(target, |(uri, _)| uri);
        self.0.take_if(|(_, uri)| *uri == target).is_some()
    }
}

pub(super) fn install(core: &ICoreWebView2) -> Result<()> {
    // Эта версия API включает другие источники запросов, в том числе воркеры.
    let filters = core.cast::<ICoreWebView2_22>()?;
    let pending = Rc::new(RefCell::new(Navigation::default()));
    let started = Rc::clone(&pending);
    let completed = Rc::clone(&pending);
    let start = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut id = 0;
        let mut uri = PWSTR::null();
        let mut cancelled = BOOL::default();
        // SAFETY: живые аргументы события, указатели на локальные переменные.
        unsafe {
            args.Cancel(&mut cancelled)?;
            if cancelled.as_bool() {
                return Ok(());
            }
            args.NavigationId(&mut id)?;
            args.Uri(&mut uri)?;
        }
        started.borrow_mut().start(id, take_pwstr(uri));
        Ok(())
    }));
    let finish = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut id = 0;
            // SAFETY: тот же UI-поток, адрес локальной переменной.
            unsafe { args.NavigationId(&mut id)? };
            completed.borrow_mut().finish(id);
        }
        Ok(())
    }));
    let requested = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
        if let (Some(core), Some(args)) = (sender, args) {
            on_request(&core, &args, &pending)?;
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: регистрация в UI-потоке, обработчики живут вместе с WebView2.
    unsafe {
        core.add_NavigationStarting(&start, &mut token)?;
        core.add_NavigationCompleted(&finish, &mut token)?;
        core.add_WebResourceRequested(&requested, &mut token)?;
        for &pattern in PATTERNS {
            filters.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &HSTRING::from(pattern),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        }
    }
    Ok(())
}

fn on_request(
    core: &ICoreWebView2,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
    pending: &RefCell<Navigation>,
) -> Result<()> {
    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
    let mut raw = PWSTR::null();
    // SAFETY: COM-аргументы используются до выхода из обработчика.
    unsafe {
        args.ResourceContext(&mut context)?;
        args.Request()?.Uri(&mut raw)?;
    }
    let target = take_pwstr(raw);
    if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
        && pending.borrow_mut().take_document(&target)
    {
        return Ok(());
    }
    let mut raw = PWSTR::null();
    // SAFETY: core жив в UI-потоке. Объект ответа создаёт то же окружение.
    unsafe {
        core.Source(&mut raw)?;
        if crosses_into_local(&take_pwstr(raw), &target) {
            let environment = core.cast::<ICoreWebView2_2>()?.Environment()?;
            let response =
                environment.CreateWebResourceResponse(None, 403, w!("Forbidden"), w!(""))?;
            args.SetResponse(&response)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_matching_top_level_request_is_exempt() {
        let mut current = Navigation::default();
        current.start(1, "http://10.0.0.1/".into());
        current.start(2, "http://localhost/#start".into());
        current.finish(1);
        assert!(!current.take_document("http://10.0.0.1/"));
        assert!(current.take_document("http://localhost/"));
        assert!(!current.take_document("http://localhost/"));
        current.start(3, "http://localhost/".into());
        current.finish(3);
        assert!(!current.take_document("http://localhost/"));
    }

    #[test]
    fn local_network_boundaries() {
        let cases: &[(&str, &str, bool)] = &[
            // Интернет → компьютер и локальная сеть.
            (
                "https://evil.example/",
                "http://127.0.0.1:18906/secret",
                true,
            ),
            ("https://evil.example/", "http://localhost:8080/", true),
            ("https://evil.example/", "http://api.localhost./", true),
            ("https://evil.example/", "http://[::1]:631/", true),
            ("https://evil.example/", "http://[::ffff:127.0.0.1]/", true),
            ("https://evil.example/", "http://0.0.0.0:3000/", true),
            (
                "https://evil.example/",
                "http://192.168.0.1/apply.cgi",
                true,
            ),
            ("https://evil.example/", "http://10.1.2.3/", true),
            ("https://evil.example/", "http://172.31.0.1/", true),
            (
                "https://evil.example/",
                "http://169.254.169.254/latest/",
                true,
            ),
            ("https://evil.example/", "http://100.100.1.1/", true),
            ("https://evil.example/", "http://[fd00::1]/", true),
            ("https://evil.example/", "http://[fe80::1]/", true),
            ("https://evil.example/", "http://printer.local/", true),
            ("https://evil.example/", "http://router/", true),
            (
                "https://evil.example/",
                "ws://127.0.0.1:9222/devtools",
                true,
            ),
            (
                "https://evil.example/",
                "http://user@192.168.0.1:80/%zz",
                true,
            ),
            ("https://evil.example/", "http://a@b@192.168.0.1/", true),
            ("blob:https://evil.example/1-2", "http://192.168.0.1/", true),
            ("https://EVIL.example/", "HTTP://LOCALHOST/", true),
            // Локальная сеть → компьютер.
            (
                "http://192.168.0.113:18905/attack.html",
                "http://127.0.0.1:18906/",
                true,
            ),
            // Разрешено: в своё пространство и дальше от себя.
            ("https://evil.example/", "https://cdn.example/x.js", false),
            ("https://evil.example/", "http://172.32.0.1/", false),
            ("https://evil.example/", "http://11.0.0.1/", false),
            ("https://evil.example/", "http://100.128.0.1/", false),
            ("https://evil.example/", "http://[2001:db8::1]/", false),
            ("http://192.168.0.1/", "http://192.168.0.1/style.css", false),
            ("http://192.168.0.1/", "http://10.0.0.5/", false),
            ("http://192.168.0.1/", "https://cdn.example/x.js", false),
            ("http://localhost:3000/", "http://127.0.0.1:8080/api", false),
            ("http://localhost:3000/", "http://192.168.0.1/", false),
            ("http://127.0.0.1:18905/", "http://127.0.0.1:18906/", false),
            ("about:blank", "http://127.0.0.1/", true),
            ("https://evil.example/", "http://127.1/", true),
            ("https://evil.example/", "http://printer.local./", true),
            (
                "https://evil.example/",
                "http://localhost.example.org/",
                false,
            ),
            (
                "https://evil.example/",
                "https://cdn.example.org/@localhost",
                false,
            ),
        ];
        for &(from, to, blocked) in cases {
            assert_eq!(crosses_into_local(from, to), blocked, "{from} → {to}");
        }
    }
}
