//! Read-only tab summaries and scope-checked UI actions. The normal tab strip
//! is never passed to this module. Polling cannot start or extend a worker.
use super::*;
use crate::view::{Message, Proxy};
use tao::window::WindowId;
pub struct Action {
    pub session: String,
    pub token: String,
    pub tab: u64,
    pub action: String,
}

fn pending_site(dir: &Path) -> Option<(String, String)> {
    let path = dir.join("pending-site.json");
    if path.metadata().ok()?.len() > 2048 {
        return None;
    }
    let data: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let origin = data["origin"].as_str()?;
    let token = data["token"].as_str()?;
    let url = url::Url::parse(origin).ok()?;
    (origin.len() <= 256
        && origin.starts_with("https://")
        && origin == url.origin().ascii_serialization()
        && crate::security::valid_url(origin)
        && crate::library::valid_id(token))
    .then(|| (origin.to_owned(), token.to_owned()))
}

fn busy_session(dir: &Path, name: &str) -> Value {
    if let Some((origin, token)) = pending_site(dir) {
        json!({"name":name,"busy":true,"tabs":[],"awaitingOrigin":origin,"token":token})
    } else {
        json!({"name":name,"busy":true,"tabs":[]})
    }
}

fn collect(root: &Path, action: Option<Action>) -> Result<Value> {
    let enabled = policy(root)?.enabled;
    if let Some(a) = action {
        ensure!(
            enabled
                && matches!(a.action.as_str(), "show" | "close")
                && crate::library::valid_id(&a.token),
            "Недоступная вкладка ИИ"
        );
        let dir = folder(root, &a.session)?;
        ensure!(running(&dir), "Сеанс ИИ завершён");
        pipe::existing(&dir, &json!({"panel":a.action,"token":a.token,"tab":a.tab}))?;
    }
    let mut sessions = Vec::new();
    if enabled {
        for entry in fs::read_dir(root.join("agents"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let filename = entry.file_name();
            let Some(name) = filename.to_str().and_then(|s| s.strip_prefix("session-")) else {
                continue;
            };
            let Ok(dir) = folder(root, name) else {
                continue;
            };
            if !running(&dir) || dir.join("stop").exists() {
                continue;
            }
            if let Some((origin, token)) = pending_site(&dir) {
                sessions.push(json!({"name":name,"busy":true,"tabs":[],"awaitingOrigin":origin,"token":token}));
                continue;
            }
            if let Ok(mut data) = pipe::existing(&dir, &json!({"panel":"list"}))
                && data["tabs"].is_array()
            {
                data["name"] = json!(name);
                sessions.push(data);
            } else if running(&dir) && !dir.join("stop").exists() {
                // The worker may be inside a long page action. Keep Stop available.
                sessions.push(busy_session(&dir, name));
            }
        }
    }
    sessions.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"type":"ai_tabs","enabled":enabled,"sessions":sessions}))
}

pub fn refresh(root: &Path, proxy: Proxy, window: WindowId, action: Option<Action>) {
    let root = root.to_owned();
    std::thread::spawn(move || match collect(&root, action) {
        Ok(data) => {
            let _ = proxy.send_event((window, Message::Ai(data)));
        }
        Err(_) => {
            let _ = proxy.send_event((
                window,
                Message::Notice("Сеанс ИИ занят или вкладка уже закрыта"),
            ));
        }
    });
}
