//! Только локальная оболочка присылает эти команды. WindowId подставляет хост.
use crate::{
    plugins::PluginRequest,
    profile::{Layout, SearchEngine, SearchStyle, Section, Theme},
    security,
};
use serde::Deserialize;
use url::Url;

// Shell messages are JSON over IPC. A 64 KiB plugin manifest becomes larger
// than 64 KiB on the wire once quotes, backslashes and newlines in CSS are
// escaped (up to ~6x for control characters), so leave room for encoding.
pub const MAX_MESSAGE: usize = 512 * 1024;

/// Logical coordinates relative to the site. A menu may start above the page.
#[derive(Clone, Copy, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct PopupRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Ready,
    Core {
        action: String,
        #[serde(default)]
        value: String,
    },
    Layout {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        popup: Option<PopupRect>,
    },
    Navigate {
        input: String,
    },
    NewTab,
    Preferences {
        section: Option<Section>,
    },
    NewWindow,
    Activate {
        id: u64,
    },
    CloseTab {
        id: u64,
    },
    Back,
    Forward,
    Reload,
    Stop,
    Minimize,
    Maximize,
    CloseWindow,
    Drag,
    CustomTheme {
        package: serde_json::Value,
    },
    Appearance {
        layout: Layout,
        theme: Theme,
        #[serde(default)]
        reset_custom: bool,
    },
    SearchEngine {
        engine: SearchEngine,
    },
    SearchStyle {
        style: SearchStyle,
    },
    #[cfg(feature = "network-monitor")]
    NetworkMonitor {
        enabled: bool,
    },
    CheckUpdates,
    #[cfg(feature = "adblock")]
    AdblockStatus,
    #[cfg(feature = "adblock")]
    AdblockToggle {
        enabled: bool,
    },
    #[cfg(feature = "adblock")]
    AdblockExceptions {
        exceptions: Vec<String>,
    },
    AgentStatus,
    AiStatus,
    AiTab {
        session: String,
        token: String,
        tab: u64,
        action: String,
    },
    AgentConfig {
        policy: crate::agent::Policy,
    },
    AgentStop {
        session: String,
    },
    AutoUpdates {
        enabled: bool,
    },
    SetUpdateChannel {
        channel: String,
    },
    DownloadUpdate,
    InstallUpdate,
    PluginInfo {
        id: String,
    },
    PluginEnable {
        id: String,
        grants: Vec<String>,
        sha256: String,
    },
    Plugin {
        request: PluginRequest,
    },
    #[serde(skip)]
    FocusAddress,
}

pub fn parse(raw: &str) -> Option<Command> {
    if raw.len() > MAX_MESSAGE {
        return None;
    }
    // Only trusted shell input can open this internal tab. Never load it as a site.
    match serde_json::from_str(raw).ok()? {
        Command::Navigate { input } if input.trim().eq_ignore_ascii_case("about:preferences") => {
            Some(Command::Preferences { section: None })
        }
        cmd => Some(cmd),
    }
}

/// Не отправляем ошибочные URL и логины в поисковик. У явных HTTP(S)
/// проверяем исходный текст до нормализации в Url::parse.
#[cfg(test)]
pub fn address(input: &str, engine: SearchEngine) -> Option<String> {
    resolve_input(input, engine).map(|(url, _)| url)
}
pub fn resolve_input(input: &str, engine: SearchEngine) -> Option<(String, bool)> {
    let text = input.trim();
    if text.is_empty() || text.chars().any(char::is_control) || text.contains('\\') {
        return None;
    }
    let normalize = |raw: &str| {
        if !security::valid_url(raw) {
            return None;
        }
        Some((Url::parse(raw).ok()?.to_string(), false))
    };
    if text.contains("://") {
        return normalize(text);
    }
    let authority = text.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let host = authority.split(':').next()?;
    let local = host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::Ipv4Addr>().is_ok()
        || authority.starts_with('[');
    if !authority.contains(char::is_whitespace) && (local || host.contains('.')) {
        let scheme = if local { "http" } else { "https" };
        return normalize(&format!("{scheme}://{text}"));
    }
    if authority.contains(':') {
        return None;
    }
    let (endpoint, key) = match engine {
        SearchEngine::DuckDuckGo => ("https://duckduckgo.com/", "q"),
        SearchEngine::Google => ("https://www.google.com/search", "q"),
        SearchEngine::Yandex => ("https://yandex.ru/search/", "text"),
        SearchEngine::Bing => ("https://www.bing.com/search", "q"),
    };
    let mut search = Url::parse(endpoint).ok()?;
    search.query_pairs_mut().append_pair(key, text);
    Some((search.into(), true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ui_commands_and_scopes() {
        assert!(matches!(
            parse(r#"{"cmd":"activate","id":3}"#),
            Some(Command::Activate { id: 3 })
        ));
        assert!(matches!(
            parse(r#"{"cmd":"set_update_channel","channel":"beta"}"#),
            Some(Command::SetUpdateChannel { channel }) if channel == "beta"
        ));
        assert!(parse(r#"{"cmd":"set_update_channel","channel":"beta","x":1}"#).is_none());
        assert!(parse(r#"{"cmd":"set_update_channel","channel":true}"#).is_none());
        assert!(parse(r#"{"cmd":"activate","window":1,"id":3}"#).is_none());
        assert!(parse(r#"{"cmd":"focus_address"}"#).is_none());
        assert!(parse(r#"{"cmd":"navigate","input":false}"#).is_none());
        assert!(parse(r#"{"cmd":"appearance","layout":"rail","theme":"other"}"#).is_none());
        let padded = format!(
            r#"{{"cmd":"navigate","input":"{}"}}"#,
            "а".repeat(MAX_MESSAGE / 2)
        );
        assert!(parse(&padded).is_none());
    }

    #[test]
    fn api_02_manifest_fits_in_an_ipc_message() {
        // Escaped CSS quotes roughly double the manifest size, and the outer
        // JSON layer escapes them again. A <= 64 KiB API 0.2 manifest must
        // still fit into one shell message.
        let css = "\"".repeat(30_000);
        let manifest = format!(
            r#"{{"api_version":"0.2","id":"big","name":"Big","version":"1.0.0","permissions":["page.css"],"page":{{"css":[{{"domains":["example.org"],"css":"{}"}}]}}}}"#,
            css.replace('"', "\\\"")
        );
        let decoded: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        assert!(manifest.len() > 32 * 1024 && manifest.len() <= 64 * 1024);
        assert_eq!(
            decoded["page"]["css"][0]["css"].as_str().unwrap().len(),
            30_000
        );
        let raw = serde_json::json!({
            "cmd": "plugin",
            "request": {"action": "install", "manifest": manifest}
        })
        .to_string();
        assert!(raw.len() > 64 * 1024);
        assert!(matches!(parse(&raw), Some(Command::Plugin { .. })));
        let too_big = format!(
            r#"{{"cmd":"plugin","request":{{"action":"install","manifest":"{}"}}}}"#,
            "a".repeat(MAX_MESSAGE)
        );
        assert!(parse(&too_big).is_none());
    }

    #[test]
    fn addresses_or_searches() {
        let address = |input: &str| super::address(input, SearchEngine::default());
        assert_eq!(
            address(" Example.org ").as_deref(),
            Some("https://example.org/")
        );
        assert_eq!(
            address("localhost:8000/foo").as_deref(),
            Some("http://localhost:8000/foo")
        );
        assert_eq!(
            address("127.0.0.1:3333").as_deref(),
            Some("http://127.0.0.1:3333/")
        );
        assert_eq!(address("[::1]:3000").as_deref(), Some("http://[::1]:3000/"));
        assert_eq!(
            address("a b&c").as_deref(),
            Some("https://duckduckgo.com/?q=a+b%26c")
        );
    }

    #[test]
    fn preferences_are_a_shell_command_only() {
        assert!(matches!(
            parse(r#"{"cmd":"navigate","input":" about:preferences "}"#),
            Some(Command::Preferences { section: None })
        ));
        assert!(matches!(
            parse(r#"{"cmd":"preferences","section":"search"}"#),
            Some(Command::Preferences {
                section: Some(Section::Search)
            })
        ));
        assert!(parse(r#"{"cmd":"preferences","section":"https://example.org"}"#).is_none());
        assert!(!security::valid_url("about:preferences"));
        assert_eq!(address("about:preferences", SearchEngine::Google), None);
    }

    #[test]
    fn search_settings_are_closed_choices() {
        assert!(matches!(
            parse(r#"{"cmd":"search_engine","engine":"duckduckgo"}"#),
            Some(Command::SearchEngine {
                engine: SearchEngine::DuckDuckGo
            })
        ));
        assert!(matches!(
            parse(r#"{"cmd":"search_style","style":"minimal"}"#),
            Some(Command::SearchStyle {
                style: SearchStyle::Minimal
            })
        ));
        assert!(parse(r#"{"cmd":"search_engine","engine":"https://example.org"}"#).is_none());
        assert!(parse(r#"{"cmd":"search_style","style":"unknown"}"#).is_none());
    }

    #[test]
    fn searches_encode_exactly_one_parameter_and_leave_addresses_alone() {
        for (engine, endpoint, key) in [
            (SearchEngine::DuckDuckGo, "https://duckduckgo.com/", "q"),
            (SearchEngine::Google, "https://www.google.com/search", "q"),
            (SearchEngine::Yandex, "https://yandex.ru/search/", "text"),
            (SearchEngine::Bing, "https://www.bing.com/search", "q"),
        ] {
            let query = "молния + дождь &lang=ru #1";
            let url = Url::parse(&address(query, engine).unwrap()).unwrap();
            assert_eq!(&url[..url::Position::AfterPath], endpoint);
            assert_eq!(url.query_pairs().count(), 1);
            let (name, value) = url.query_pairs().next().unwrap();
            assert_eq!(name, key);
            assert_eq!(value, query);
            assert!(url.fragment().is_none());
            assert_eq!(
                address("example.org", engine).as_deref(),
                Some("https://example.org/")
            );
            assert_eq!(address("https://user:pw@example.org", engine), None);
        }
    }

    #[test]
    fn secret_or_dangerous_urls_are_never_searches() {
        for raw in [
            "https://user:pw@example.org",
            "user:pw@example.org",
            "http:///example.org",
            "javascript:alert(1)",
            "mailto:abc@host",
            "file:///foo",
            "lightning.localhost",
            "data:text/html,X",
            "http:example.org",
            r"C:\file.txt",
            "https://bad host/path",
            "",
        ] {
            assert_eq!(address(raw, SearchEngine::default()), None, "{raw}");
        }
    }
}
