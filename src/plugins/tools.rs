//! Explicit, user-invoked page tools. Never expose CDP, a host object, file
//! names, or an arbitrary script interface to a website or JSON plugin.
mod capture;
mod dns;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{cell::RefCell, path::Path, sync::Arc};
use url::{Host, Url};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MessageBoxW,
};
use windows_core::{HSTRING, w};
use wry::{WebView, WebViewExtWindows};

pub use dns::browser_args;
pub const IDS: &[&str] = &[
    "translate",
    "read",
    "dark",
    "pip",
    "dns",
    "gemini",
    "lens",
    "capture",
];

type Notify = Arc<dyn Fn(&'static str) + Send + Sync>;
thread_local! {
    static NOTICE:RefCell<Notify>=RefCell::new(Arc::new(|s|eprintln!("{s}")));
}
pub fn set_notifier(notify: impl Fn(&'static str) + Send + Sync + 'static) {
    NOTICE.with(|slot| *slot.borrow_mut() = Arc::new(notify));
}
fn notify() -> Notify {
    NOTICE.with(|slot| slot.borrow().clone())
}

// Calls stay asynchronous on the UI apartment. Avoid a nested native message
// loop or a blocking read from the renderer while a page is loading.
fn cdp(
    core: &ICoreWebView2,
    method: &'static str,
    params: Value,
    done: impl FnOnce(Result<String>) + 'static,
) -> Result<()> {
    let callback =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, raw| {
            done(status.map(|_| raw).map_err(Into::into));
            Ok(())
        }));
    // SAFETY: COM retains the callback and copies both strings during this call.
    unsafe {
        core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params.to_string()),
            &callback,
        )?;
    }
    Ok(())
}

fn public_address(raw: &str) -> Result<String> {
    ensure!(
        crate::security::valid_url(raw),
        "Допускаются только веб-страницы"
    );
    let mut url = Url::parse(raw)?;
    let Some(Host::Domain(domain)) = url.host() else {
        bail!("Перевод по IP-адресу недоступен")
    };
    let domain = domain.trim_end_matches('.');
    ensure!(
        domain.contains('.')
            && url.port().is_none()
            && ![
                ".local",
                ".lan",
                ".internal",
                ".home",
                ".localhost",
                ".test",
                ".invalid",
                ".onion",
                ".arpa",
                ".corp",
                ".intranet"
            ]
            .iter()
            .any(|suffix| domain.ends_with(suffix)),
        "Локальные адреса нельзя отправлять на перевод"
    );
    url.set_query(None);
    url.set_fragment(None);
    ensure!(url.as_str().len() <= 1800, "Слишком длинный адрес");
    Ok(url.to_string())
}

fn translate(raw: &str) -> Result<Option<String>> {
    let site = public_address(raw)?;
    let message = HSTRING::from(format!(
        "Отправить этот адрес в Google Переводчик?\n\n{site}\n\nПроверьте, что адрес общедоступный и не содержит личных данных. Параметры и фрагмент ссылки удалены."
    ));
    // SAFETY: the user sees the exact URL we will send. Default answer is No.
    if unsafe {
        MessageBoxW(
            None,
            &message,
            w!("Lightning · Перевод на русский"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
        )
    } != IDYES
    {
        return Ok(None);
    }
    let target = Url::parse_with_params(
        "https://translate.google.com/translate",
        &[("sl", "auto"), ("tl", "ru"), ("u", site.as_str())],
    )?;
    Ok(Some(target.into()))
}

pub fn set_dark(view: &WebView, enabled: bool) -> Result<()> {
    let features = if enabled {
        json!([{"name":"prefers-color-scheme","value":"dark"}])
    } else {
        json!([])
    };
    let core = view.webview();
    let target = core.clone();
    let script = format!("{}({enabled})", include_str!("tools/dark.js"));
    cdp(
        &core,
        "Emulation.setEmulatedMedia",
        json!({"features":features}),
        move |_| {
            let _ = cdp(
                &target,
                "Runtime.evaluate",
                json!({"expression":script,"returnByValue":true}),
                |_| {},
            );
        },
    )
}

fn interact(view: &WebView, action: &'static str) -> Result<()> {
    let speech = action == "read";
    let script = if speech {
        include_str!("tools/read.js")
    } else {
        include_str!("tools/pip.js")
    };
    let response = notify();
    cdp(
        &view.webview(),
        "Runtime.evaluate",
        json!({
            "expression":script,"awaitPromise":true,"returnByValue":true,"userGesture":true,"timeout":4500
        }),
        move |raw| {
            let value = raw
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let state = value.as_ref().and_then(|v| v["result"]["value"].as_str());
            match state {
                Some("no_voice") => {
                    response("Установите локальный голос в настройках речи Windows")
                }
                Some("empty") if speech => response("На странице нет текста для чтения"),
                Some("empty") => response("Запустите видео в основном документе страницы"),
                Some("reading" | "pip" | "stopped") => (),
                _ if speech => response("Озвучивание недоступно на этой странице"),
                _ => response("Плеер или WebView2 не разрешает режим «Картинка в картинке»"),
            }
        },
    )
}

pub fn entry_url(id: &str) -> Option<&'static str> {
    match id {
        "gemini" => Some("https://gemini.google.com/app"),
        "lens" => Some("https://images.google.com/"),
        _ => None,
    }
}
pub fn invoke(id: &str, view: &WebView, url: &str, downloads: &Path) -> Result<Option<String>> {
    match id {
        "translate" => {
            let live = view.url().context("Адрес страницы недоступен")?;
            ensure!(live == url, "Страница изменилась, повторите перевод");
            return translate(&live);
        }
        "read" => interact(view, "read")?,
        "pip" => interact(view, "pip")?,
        "dark" => set_dark(view, true)?,
        "capture" => capture::start(view, downloads)?,
        // Open service entry points. The user picks or enters content there.
        "dns" => return Ok(Some("https://1.1.1.1/help".into())),
        _ => bail!("Неизвестный инструмент"),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translate_only_explicit_web_addresses() {
        assert_eq!(
            public_address("https://www.example.org/doc?ticket=x#hidden").unwrap(),
            "https://www.example.org/doc"
        );
        for private in [
            "http://127.0.0.1/",
            "https://[::1]/",
            "https://intranet",
            "https://host.local./",
            "http://localhost/",
            "file:///c:/test",
            "https://user@public.org/",
            "https://example.org:8181",
            "https://foo.home.arpa",
        ] {
            assert!(public_address(private).is_err(), "{private}");
        }
    }
}
