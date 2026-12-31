//! WebView2 на UI-потоке. Сайты и оболочка используют разные профили.
use std::borrow::Cow;

use anyhow::{Context, Result};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event_loop::EventLoopProxy,
    window::{Window, WindowId},
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, ICoreWebView2Controller3,
    },
    SourceChangedEventHandler,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_core::Interface;
use wry::{
    PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
    http::{Request, Response, StatusCode},
};

use crate::{
    ipc::{self, Command},
    security,
};

pub type Proxy = EventLoopProxy<(WindowId, Message)>;

pub enum Message {
    Ai(serde_json::Value),
    Shell(Command),
    Update(crate::updates::Outcome),
    WakeNext,
    DismissPopup,
    Shortcut(u64, Command),
    Title(u64, String),
    Load(u64, bool),
    Favicon(u64, Option<String>),
    LaunchUrl(String),
    Source(u64),
    Popup(u64, String),
    Notice(&'static str),
    Download(String, &'static str),
}

static OPTIONS: std::sync::OnceLock<(bool, &'static str)> = std::sync::OnceLock::new();
pub fn configure(private: bool, dns: bool) {
    let _ = OPTIONS.set((private, crate::plugins::tools::browser_args(dns)));
}

pub(crate) fn builder(ctx: &mut WebContext) -> WebViewBuilder<'_> {
    // Wry 0.57.3 генерирует флаг отключения SmartScreen только для None.
    // Значение Some("") общее для всех контроллеров одной папки WebView2.
    let (private, args) = OPTIONS.get().copied().unwrap_or((false, ""));
    WebViewBuilder::new_with_web_context(ctx)
        .with_incognito(private)
        .with_additional_browser_args(args)
        .with_browser_extensions_enabled(false)
        .with_clipboard(false)
        .with_general_autofill_enabled(false)
        .with_devtools(false)
}

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    // Wry преобразует https://lightning.localhost обратно в lightning://localhost.
    let uri = request.uri();
    let asset: Option<(&str, &[u8])> = match (
        request.method().as_str(),
        uri.scheme_str(),
        uri.authority().map(|a| a.as_str()),
        uri.path_and_query().map(|p| p.as_str()),
    ) {
        ("GET", Some("lightning"), Some("localhost"), Some("/index.html")) => Some((
            "text/html; charset=utf-8",
            include_bytes!("../ui/index.html"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/styles.css")) => Some((
            "text/css; charset=utf-8",
            include_bytes!("../ui/styles.css"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/app.js")) => Some((
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/app.js"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/core.css")) => {
            Some(("text/css; charset=utf-8", include_bytes!("../ui/core.css")))
        }
        ("GET", Some("lightning"), Some("localhost"), Some("/settings.css")) => Some((
            "text/css; charset=utf-8",
            include_bytes!("../ui/settings.css"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/privacy.js")) => Some((
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/privacy.js"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/core.js")) => Some((
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/core.js"),
        )),
        ("GET", Some("lightning"), Some("localhost"), Some("/lightning.svg")) => {
            Some(("image/svg+xml", include_bytes!("../ui/lightning.svg")))
        }
        _ => None,
    };
    let (mime, bytes) = asset.unwrap_or(("text/plain", b""));
    Response::builder()
        .status(if asset.is_some() {
            StatusCode::OK
        } else {
            StatusCode::NOT_FOUND
        })
        .header("Content-Type", mime)
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(bytes))
        .expect("Статические HTTP-заголовки")
}

/// Let the engine reclaim background caches. Do not suspend scripts,
/// multimedia or downloads and never trim the OS working set directly.
pub fn background(view: &WebView, hidden: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    if let Ok(core) = view.webview().cast::<ICoreWebView2_19>() {
        let target = if hidden {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        // SAFETY: called by the browser's UI thread for this live WebView.
        let _ = unsafe { core.SetMemoryUsageTargetLevel(target) };
    }
}

pub fn shell(window: &Window, ctx: &mut WebContext, proxy: Proxy) -> Result<WebView> {
    let win = window.id();
    let view = builder(ctx)
        .with_profile_name("Shell")
        .with_https_scheme(true)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_background_color((21, 23, 28, 255))
        .with_custom_protocol("lightning".into(), |_, req| serve(&req))
        .with_url("https://lightning.localhost/index.html")
        .with_navigation_handler(|url| security::shell_uri(&url))
        .with_download_started_handler(|_, _| false)
        .with_ipc_handler(move |request| {
            if security::shell_uri(&request.uri().to_string()) {
                let message = match ipc::parse(request.body()) {
                    Some(cmd) => Message::Shell(cmd),
                    None => Message::Notice("Недопустимая команда или слишком большое сообщение"),
                };
                let _ = proxy.send_event((win, message));
            }
        })
        .with_bounds(shell_bounds(window))
        .build_as_child(window)
        .context(
            "Не удалось создать оболочку. Проверьте установку Microsoft Edge WebView2 Runtime.",
        )?;
    resize_shell(window, &view);
    Ok(view)
}

fn shell_bounds(window: &Window) -> Rect {
    Rect {
        position: LogicalPosition::new(0., 0.).into(),
        size: window.inner_size().into(),
    }
}

/// Адаптация tabs::webview::pin_scale. CSS-пиксели интерфейса должны
/// совпадать с логическими пикселями tao и после переноса на другой дисплей.
pub fn resize_shell(window: &Window, shell: &WebView) {
    if let Ok(controller) = shell.controller().cast::<ICoreWebView2Controller3>() {
        // SAFETY: контроллер жив, доступ к нему только на UI-потоке.
        unsafe {
            let _ = controller.SetShouldDetectMonitorScaleChanges(false);
            let _ = controller.SetRasterizationScale(window.scale_factor());
        }
    }
    let _ = shell.set_bounds(shell_bounds(window));
}

pub fn page(
    window: &Window,
    ctx: &mut WebContext,
    proxy: &Proxy,
    id: u64,
    extensions: bool,
) -> Result<WebView> {
    let win = window.id();
    let (title, load) = (proxy.clone(), proxy.clone());
    let downloads = proxy.clone();
    // URL не задаётся до установки всех обязательных обработчиков.
    // Нет IPC, собственного протокола, injected JS или выдачи разрешений.
    let view = builder(ctx)
        .with_browser_extensions_enabled(extensions)
        .with_visible(false)
        .with_download_completed_handler(move |_, path, ok| {
            let name = path
                .as_deref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Файл".into());
            let _ = downloads.send_event((
                win,
                Message::Download(
                    name,
                    if ok {
                        "Скачано"
                    } else {
                        "Прервано"
                    },
                ),
            ));
        })
        .with_focused(false)
        .with_bounds(Rect {
            position: LogicalPosition::new(0., 0.).into(),
            size: LogicalSize::new(1., 1.).into(),
        })
        .with_navigation_handler(|url| security::valid_url(&url))
        .with_document_title_changed_handler(move |text| {
            let _ = title.send_event((win, Message::Title(id, text.chars().take(256).collect())));
        })
        .with_on_page_load_handler(move |event, _| {
            let _ = load.send_event((
                win,
                Message::Load(id, matches!(event, PageLoadEvent::Started)),
            ));
        })
        .build_as_child(window)?;
    security::install(&view)?;
    if let Some(folder) = crate::desktop::test_downloads() {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_13;
        unsafe {
            view.webview()
                .cast::<ICoreWebView2_13>()?
                .Profile()?
                .SetDefaultDownloadFolderPath(&windows_core::HSTRING::from(folder.as_os_str()))?;
        }
    }
    if OPTIONS.get().is_some_and(|o| o.0) {
        security::install_private(&view)?;
    }
    let start = proxy.clone();
    let handler = webview2_com::DownloadStartingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut raw = windows_core::PWSTR::null();
            unsafe {
                args.ResultFilePath(&mut raw)?;
            }
            let path = webview2_com::take_pwstr(raw);
            if let Some(name) = std::path::Path::new(&path).file_name() {
                let _ = start.send_event((
                    win,
                    Message::Download(name.to_string_lossy().into_owned(), "Загрузка…"),
                ));
            }
        }
        Ok(())
    }));
    let mut download_token = 0;
    unsafe {
        view.webview()
            .cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_4>()?
            .add_DownloadStarting(&handler, &mut download_token)?;
    }
    let popup = proxy.clone();
    security::install_popups(&view, move |url| {
        let _ = popup.send_event((win, Message::Popup(id, url)));
    })?;
    hotkeys(&view, proxy.clone(), win, id)?;
    crate::favicon::attach(&view, proxy.clone(), win, id);
    // History API и переходы по якорю не всегда вызывают PageLoad.
    let source = proxy.clone();
    let handler = SourceChangedEventHandler::create(Box::new(move |_, _| {
        let _ = source.send_event((win, Message::Source(id)));
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: обработчик живёт вместе с WebView2, сам контроллер не удерживает.
    unsafe { view.webview().add_SourceChanged(&handler, &mut token)? };
    Ok(view)
}

fn shortcut(vk: u32, ctrl: bool, shift: bool, alt: bool, id: u64) -> Option<Command> {
    let core = |name: &str| Command::Core {
        action: name.into(),
        value: String::new(),
    };
    if ctrl && shift && !alt && vk == 0x4e {
        return Some(core("incognito"));
    }
    if shift {
        return None;
    }
    Some(match (vk, ctrl, alt) {
        (0x44, true, false) => core("bookmark_toggle"),
        (0x4a, true, false) => core("downloads_panel"),
        (0x48, true, false) => core("history_panel"),
        (0x54, true, false) => Command::NewTab,
        (0x57, true, false) => Command::CloseTab { id },
        (0x4e, true, false) => Command::NewWindow,
        (0x4c, true, false) => Command::FocusAddress,
        (0x52, true, false) | (0x74, false, false) => Command::Reload,
        (0x25, false, true) => Command::Back,
        (0x27, false, true) => Command::Forward,
        _ => return None,
    })
}

/// На основе ui::hotkeys::intercept из Axiom. Команды исполняются после
/// возврата из COM-обработчика в цикл сообщений, а не внутри WebView2.
fn hotkeys(view: &WebView, proxy: Proxy, win: WindowId, id: u64) -> Result<()> {
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
        let mut vk = 0;
        // SAFETY: все указатели на локальные переменные, аргументы живы до возврата.
        unsafe {
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            args.VirtualKey(&mut vk)?;
            let down = |key: u16| GetKeyState(i32::from(key)) < 0;
            if let Some(cmd) = shortcut(
                vk,
                down(VK_CONTROL.0),
                down(VK_SHIFT.0),
                down(VK_MENU.0),
                id,
            ) {
                args.SetHandled(true)?;
                let _ = proxy.send_event((win, Message::Shortcut(id, cmd)));
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: контроллер принадлежит живому WebView.
    unsafe {
        view.controller()
            .add_AcceleratorKeyPressed(&handler, &mut token)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_embedded_assets() {
        for path in [
            "/index.html",
            "/app.js",
            "/styles.css",
            "/lightning.svg",
            "/../Cargo.toml",
            "/index.html?debug",
        ] {
            let req = Request::get(format!("lightning://localhost{path}"))
                .body(vec![])
                .unwrap();
            let reply = serve(&req);
            assert_eq!(
                reply.status().is_success(),
                !path.contains('?') && !path.contains("..")
            );
            assert_eq!(reply.headers()["Content-Security-Policy"], CSP);
        }
        let req = Request::get("lightning://other/index.html")
            .body(vec![])
            .unwrap();
        assert_eq!(serve(&req).status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn tab_shortcuts_preserve_identity_and_do_not_eat_altgr() {
        assert!(matches!(
            shortcut(0x57, true, false, false, 73),
            Some(Command::CloseTab { id: 73 })
        ));
        assert!(matches!(
            shortcut(0x4c, true, false, false, 73),
            Some(Command::FocusAddress)
        ));
        assert!(shortcut(0x54, true, false, true, 73).is_none());
        assert!(shortcut(0x54, true, true, false, 73).is_none());
    }
}
