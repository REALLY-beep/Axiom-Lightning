pub mod panel;
mod pipe;
mod protocol;
mod worker;
use crate::profile::{Profile, write_json};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum AccessMode {
    Read,
    Confirm,
    Auto,
}

#[derive(Clone, Deserialize, Serialize, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<AccessMode>,
    origins: Vec<String>,
    interact: bool,
    capture: bool,
    downloads: bool,
    pilot: bool,
    confirm: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: None,
            origins: vec![],
            interact: false,
            capture: false,
            downloads: false,
            pilot: false,
            confirm: true,
        }
    }
}
impl Policy {
    fn normalize(mut self) -> Result<Self> {
        if let Some(mode) = self.mode {
            // Old policies retain their explicit origins. New policies never
            // inherit a list or a set of capabilities supplied by a client.
            ensure!(
                self.origins.is_empty(),
                "Режим доступа требует подтверждения сайтов"
            );
            self.interact = mode != AccessMode::Read;
            self.capture = self.interact;
            self.downloads = self.interact;
            self.confirm = mode != AccessMode::Auto;
            self.pilot = cfg!(feature = "skydive");
            return Ok(self);
        }
        ensure!(self.origins.len() <= 32, "Допускается до 32 адресов");
        for item in &mut self.origins {
            let u = url::Url::parse(item.trim()).context("Укажите адрес сайта с https://")?;
            ensure!(
                item.len() <= 1024
                    && crate::security::valid_url(item.trim())
                    && item.trim().split_once("://").is_some_and(|(_, rest)| {
                        !rest.strip_suffix('/').unwrap_or(rest).contains('/')
                    })
                    && u.path() == "/"
                    && u.query().is_none()
                    && u.fragment().is_none()
                    && (u.scheme() == "https"
                        || matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
                "Нужен HTTPS-адрес без пути и параметров. HTTP доступен для localhost"
            );
            *item = u.origin().ascii_serialization();
            ensure!(
                !item.contains('*') && item.len() <= 1024,
                "Укажите точный домен"
            );
        }
        self.origins.sort();
        self.origins.dedup();
        ensure!(
            !self.enabled || !self.origins.is_empty(),
            "Добавьте хотя бы один разрешённый сайт"
        );
        Ok(self)
    }
    // Only an explicit open command can ask for an origin. Redirects and
    // subresources still go through allows(), with no permission dialogs.
    fn request_origin(&self, raw: &str) -> Result<String> {
        ensure!(
            self.enabled && self.mode.is_some() && crate::security::valid_url(raw),
            "Origin not allowed"
        );
        let origin = url::Url::parse(raw)?.origin().ascii_serialization();
        ensure!(
            origin.len() <= 256 && origin.starts_with("https://"),
            "Use a public HTTPS site"
        );
        let validated = Self {
            origins: vec![origin.clone()],
            ..Default::default()
        }
        .normalize()?;
        ensure!(validated.origins == [origin.as_str()], "Invalid origin");
        Ok(origin)
    }

    fn allows(&self, raw: &str) -> bool {
        self.enabled
            && crate::security::valid_url(raw)
            && url::Url::parse(raw)
                .is_ok_and(|u| self.origins.contains(&u.origin().ascii_serialization()))
    }
}
fn policy(root: &Path) -> Result<Policy> {
    let p = root.join("agent-policy.json");
    if !p.try_exists()? {
        return Ok(Policy::default());
    }
    ensure!(
        p.metadata()?.len() <= 65536,
        "Agent configuration too large"
    );
    serde_json::from_slice::<Policy>(&fs::read(p)?)?.normalize()
}
pub fn save(root: &Path, p: Policy) -> Result<()> {
    let p = p.normalize()?;
    write_json(&root.join("agent-policy.json"), &p)
}

fn folder(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.len() <= 32
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "Invalid agent session name"
    );
    Ok(root.join("agents").join(format!("session-{name}")))
}
pub fn stop(root: &Path, name: &str) -> Result<()> {
    let dir = folder(root, name)?;
    if dir.is_dir() {
        fs::write(dir.join("stop"), b"stop")?;
    }
    Ok(())
}
fn log(dir: &Path) -> Vec<String> {
    fs::read(dir.join("log.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn running(dir: &Path) -> bool {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("host.lock"))
        .is_ok_and(|f| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)))
}
pub fn status(root: &Path) -> Value {
    let mut sessions = Vec::new();
    let mut inactive = 0;
    for entry in fs::read_dir(root.join("agents"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file = entry.file_name();
        let Some(name) = file.to_str().and_then(|s| s.strip_prefix("session-")) else {
            continue;
        };
        let Ok(dir) = folder(root, name) else {
            continue;
        };
        let active = running(&dir) && !dir.join("stop").exists();
        // Always expose Stop for active sessions, including after many past runs.
        if !active {
            if inactive >= 32 {
                continue;
            }
            inactive += 1;
        }
        sessions.push(json!({"name":name,"running":active,"log":log(&dir)}));
    }
    sessions.sort_by_key(|v| v["running"] != true);
    json!({
        "type":"agent", "policy":policy(root).unwrap_or_default(),
        "sessions":sessions, "exe":std::env::current_exe().ok(),
        "profile":root, "hasPilot":cfg!(feature="skydive")
    })
}

fn dispatch(root: &Path, session: &str, dir: &Path, request: Value) -> Result<Value> {
    // Static metadata never needs an enabled policy, a worker or a session dir.
    if request["action"] == "capabilities" {
        return Ok(protocol::capabilities());
    }
    if request["action"] == "stop" {
        stop(root, session)?;
        for _ in 0..60 {
            if !running(dir) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        return Ok(json!({"stopped":!running(dir)}));
    }
    ensure!(
        policy(root)?.enabled,
        "Agent disabled. Enable CLI/MCP in Lightning settings."
    );
    pipe::call(dir, session, request)
}

pub fn entry() -> Option<Result<()>> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    let top_level = mode == "capabilities";
    if mode != "agent" && mode != "--lightning-agent-host" && !top_level {
        return None;
    }
    Some((|| {
        let root = Profile::location()?;
        let mut args: Vec<_> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
        if top_level {
            // Shortcut for the static `agent capabilities` command. Extra
            // arguments reach the normal parser instead of opening a window.
            args.insert(0, "capabilities".into());
        }
        if mode == "--lightning-agent-host" {
            let name = args.first().context("Missing session")?;
            return worker::serve(&root, &folder(&root, name)?, name);
        }
        // A Windows GUI executable does not inherit a console by default.
        // Preserve pipe handles supplied by MCP and command-line clients.
        use windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
        use windows::Win32::System::Console::*;
        unsafe {
            if GetStdHandle(STD_OUTPUT_HANDLE).is_err()
                || GetStdHandle(STD_OUTPUT_HANDLE)?.is_invalid()
            {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
            // A persistent worker must not retain the client's redirected pipes.
            // Otherwise the CLI parent never receives EOF after the first command.
            for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                if let Ok(handle) = GetStdHandle(stream)
                    && !handle.is_invalid()
                {
                    let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
                }
            }
        }
        let (session, commands) = if args.first().is_some_and(|s| s == "--session") {
            (args.get(1).context("Missing session")?.as_str(), &args[2..])
        } else {
            ("default", &args[..])
        };
        let dir = folder(&root, session)?;
        protocol::run(commands, |request| dispatch(&root, session, &dir, request))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_round_trip_and_invalid_grants() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert_eq!(policy(root).unwrap(), Policy::default());
        assert!(policy(root).unwrap().confirm);
        let mut p = Policy {
            enabled: true,
            ..Policy::default()
        };
        assert!(save(root, p.clone()).is_err());
        for invalid in [
            "https://*.org",
            "http://example.org",
            "https://example.org/..",
            "https://example.org?x",
            "https://lightning.localhost",
            "https://@host",
        ] {
            p.origins = vec![invalid.into()];
            assert!(save(root, p.clone()).is_err(), "{invalid}");
        }
        p.origins = vec![
            "http://127.0.0.1:9123/".into(),
            "http://127.0.0.1:9123".into(),
        ];
        save(root, p).unwrap();
        let p = policy(root).unwrap();
        assert_eq!(p.origins.len(), 1);
        assert!(p.allows("http://127.0.0.1:9123/demo"));
        assert!(!p.allows("http://127.0.0.1:9124/demo"));
    }
    #[test]
    fn presets_are_derived_and_never_grant_origins() {
        for (mode, interact, confirm) in [
            ("read", false, true),
            ("confirm", true, true),
            ("auto", true, false),
        ] {
            let p: Policy = serde_json::from_value(
                json!({"enabled":true,"mode":mode,"capture":true,"confirm":false}),
            )
            .unwrap();
            let p = p.normalize().unwrap();
            assert_eq!(
                (p.interact, p.capture, p.downloads, p.confirm),
                (interact, interact, interact, confirm)
            );
            assert!(!p.allows("https://example.org"));
            assert_eq!(
                p.request_origin("https://example.org/a?b").unwrap(),
                "https://example.org"
            );
            for bad in [
                "http://example.org",
                "file:///a",
                "https://user@site.org",
                "https://lightning.localhost",
            ] {
                assert!(p.request_origin(bad).is_err());
            }
            assert!(
                Policy {
                    origins: vec!["https://example.org".to_owned()],
                    ..p
                }
                .normalize()
                .is_err()
            );
        }
    }

    #[test]
    fn capabilities_bypass_policy_and_never_spawn_a_worker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(!policy(root).unwrap().enabled);
        let dir = folder(root, "work").unwrap();
        let info = dispatch(root, "work", &dir, json!({"action":"capabilities"})).unwrap();
        assert_eq!(info["product"], "Axiom Lightning");
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(info["access"]["modes"], json!(["read", "confirm", "auto"]));
        assert!(!dir.exists());
        assert!(!root.join("agents").exists());
    }

    #[test]
    fn scope_is_an_exact_origin() {
        let policy = Policy {
            enabled: true,
            origins: vec!["https://Example.org/".into()],
            ..Default::default()
        }
        .normalize()
        .unwrap();
        assert!(policy.allows("https://example.org/path"));
        for bad in [
            "https://example.org.evil.com",
            "http://example.org",
            "https://example.org:4000/",
            "file:///C:/",
            "https://x@example.org/",
        ] {
            assert!(!policy.allows(bad));
        }
        for bad in ["", "..", "a/b", "c:", "my file"] {
            assert!(folder(Path::new("."), bad).is_err());
        }
    }
}
