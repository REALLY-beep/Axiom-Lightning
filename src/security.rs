//! Граница между оболочкой и сайтами. Устанавливается до первой навигации.

mod local_net;

use anyhow::{Context, Result};
use url::Url;
use webview2_com::{
    LaunchingExternalUriSchemeEventHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2_18, ICoreWebView2Settings8},
    NewWindowRequestedEventHandler, take_pwstr,
};
use windows_core::{BOOL, Interface, PWSTR};
use wry::{WebView, WebViewExtWindows};

/// Единственная страница с правом отправлять команды. Проверка применяется
/// и к переходам, и к Source сообщения, только в отдельном WebView оболочки.
pub fn shell_uri(raw: &str) -> bool {
    raw == "https://lightning.localhost/index.html"
}

/// Общая политика для вкладок, CLI, восстановления, редиректов и новых окон.
pub fn valid_url(raw: &str) -> bool {
    // URL Standard допускает исправление обратных слешей, отсутствующего
    // хоста после "//" и удаление части управляющих символов. Отказываем
    // до нормализации, в том числе для пустого userinfo ("https://@host").
    let Some((scheme, rest)) = raw.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || authority.is_empty()
        || authority.contains('@')
        || raw.contains('\\')
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
    {
        return false;
    }
    Url::parse(raw).is_ok_and(|url| {
        url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|h| {
                let host = h.trim_end_matches('.');
                !host.is_empty() && host != "lightning.localhost"
            })
    })
}

/// Вызывать только для сайтов. При ошибке вызывающий код закрывает ещё
/// пустой WebView. Разрешения запрашивает и хранит сам WebView2 в профиле.
pub fn install(view: &WebView) -> Result<()> {
    let core = view.webview();
    let external = LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args {
            // SAFETY: событие обрабатывается синхронно в потоке WebView2.
            unsafe { args.SetCancel(true)? };
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: все COM-объекты используются на UI-потоке. Обработчик
    // принадлежит WebView2 до уничтожения вкладки и не удерживает её.
    unsafe {
        let settings = core.Settings()?.cast::<ICoreWebView2Settings8>()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetIsReputationCheckingRequired(true)?;
        settings.SetIsPasswordAutosaveEnabled(false)?;
        settings.SetIsGeneralAutofillEnabled(false)?;
        core.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(&external, &mut token)?;
    }
    local_net::install(&core).context("Не удалось установить фильтр локальной сети WebView2")
}

/// Browser tabs share a profile switch. Do not persist these temporary denials
/// in the runtime's site preferences when the switch is turned off again.
pub fn permission_filter(
    view: &WebView,
    blocked: std::rc::Rc<std::cell::Cell<bool>>,
) -> Result<()> {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, PermissionRequestedEventHandler};
    let core = view.webview();
    let deny = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        if blocked.get()
            && let Some(args) = args
        {
            unsafe {
                if let Ok(options) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    let _ = options.SetSavesInProfile(false);
                }
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
            }
        }
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        core.add_PermissionRequested(&deny, &mut token)?;
    }
    Ok(())
}

pub fn install_private(view: &WebView) -> Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    let core = view.webview();
    // Fail closed if the runtime ignored the requested InPrivate mode.
    unsafe {
        let profile = core.cast::<ICoreWebView2_13>()?.Profile()?;
        let mut private = BOOL::default();
        profile.IsInPrivateModeEnabled(&mut private)?;
        anyhow::ensure!(private.as_bool(), "WebView2 не подтвердил InPrivate");
        profile
            .cast::<ICoreWebView2Profile3>()?
            .SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)?;
    }
    Ok(())
}

fn allow_popup(uri: &str, user_initiated: bool) -> bool {
    user_initiated && valid_url(uri)
}

/// Wry без своего обработчика помечает запрос обработанным. Оставляем
/// штатное окно закрытым и передаём только адрес в очередь событий хоста.
/// Создавать новый WebView синхронно из этого обработчика нельзя.
pub fn install_popups(view: &WebView, open: impl Fn(String) + 'static) -> Result<()> {
    let handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut user = BOOL::default();
        let mut uri = PWSTR::null();
        // SAFETY: аргументы живут до конца вызова, выходные указатели локальны.
        unsafe {
            args.SetHandled(true)?;
            args.IsUserInitiated(&mut user)?;
            args.Uri(&mut uri)?;
        }
        let uri = take_pwstr(uri);
        if allow_popup(&uri, user.as_bool()) {
            open(uri);
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: регистрацию в UI-потоке хранит WebView2 до закрытия вкладки.
    unsafe { view.webview().add_NewWindowRequested(&handler, &mut token) }?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_absolute_web_urls() {
        for uri in [
            "https://пример.рф/страница",
            "HTTP://localhost:8765/",
            "https://example.org/path@user?key=@host#fragment",
            "https://[::1]:8443/",
        ] {
            assert!(valid_url(uri), "{uri}");
        }
    }

    #[test]
    fn rejects_non_web_ambiguous_and_credential_urls() {
        for uri in [
            "",
            "example.org",
            "//example.org",
            "http:example.org",
            "http:///example.org",
            "http://",
            "https://.",
            "http://[::1",
            "https://example.org:70000/",
            "https://host\\@example.org/",
            "https://ex\tample.org/",
            "https://example.org/\0",
            " https://example.org/",
            "https://user:password@example.org",
            "https://@example.org",
            "https://:password@example.org/",
            "http://user%40foo@example.org",
            "http://LIGHTNING.localhost.:4242/",
            "https://%6cightning.localhost/",
            "file:///C:/test.html",
            "javascript:void(0)",
            "about:blank",
            "data:text/html,test",
            "blob:https://example.org/id",
            "ms-settings:",
            "mailto:person@example.org",
            "lightning://localhost/",
        ] {
            assert!(!valid_url(uri), "{uri:?}");
        }
    }

    #[test]
    fn only_the_exact_local_document_may_send_ipc() {
        const SHELL: &str = "https://lightning.localhost/index.html";
        assert!(shell_uri(SHELL));
        assert!(!valid_url(SHELL));
        for uri in [
            "https://lightning.localhost/",
            "http://lightning.localhost/index.html",
            "https://lightning.localhost/index.html?tab=1",
            "https://lightning.localhost/index.html#x",
            "https://lightning.localhost:443/index.html",
            "https://lightning.localhost.evil.example/index.html",
            "https://lightning.localhost@evil.example/index.html",
            "https://example.org/https://lightning.localhost/index.html",
        ] {
            assert!(!shell_uri(uri), "{uri}");
        }
    }

    #[test]
    fn new_windows_require_a_gesture_and_a_web_address() {
        assert!(allow_popup("https://example.org", true));
        assert!(!allow_popup("https://example.org", false));
        assert!(!allow_popup("file:///C:/test", true));
        assert!(!allow_popup("https://user@example.org", true));
        assert!(!allow_popup("https://lightning.localhost/index.html", true));
    }
}
