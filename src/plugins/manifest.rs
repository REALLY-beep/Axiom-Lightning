//! API 0.1 has a closed vocabulary. No plugin-provided code or arbitrary IPC.
use serde::Deserialize;
use serde_json::Value;

pub(super) const MAX_BYTES: usize = 16 * 1024;
const MAX_BUTTONS: usize = 4;
pub(super) const TOOLBAR: &str = "ui.toolbar";
pub(super) const TOAST: &str = "ui.toast";
pub(super) const BADGE: &str = "ui.badge";
pub(super) const COUNT: &str = "tabs.count";

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    api_version: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    commands: Vec<Command>,
    #[serde(default)]
    events: Vec<Subscription>,
    ui: Ui,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    id: String,
    action: Action,
    text: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Toast,
    ToastCount,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Subscription {
    event: Event,
    action: EventAction,
    command: String,
}

#[derive(Clone, Copy, Deserialize)]
enum Event {
    #[serde(rename = "tabs.count_changed")]
    CountChanged,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EventAction {
    SetBadge,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ui {
    toolbar: Vec<Button>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Button {
    #[serde(default = "default_icon")]
    icon: String,
    command: String,
    label: String,
}

fn default_icon() -> String {
    "plugin".to_owned()
}

pub(super) fn valid_id(value: &str) -> bool {
    value.len() <= 48
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

pub(super) fn valid_metadata(id: &str, name: &str, version: &str, permissions: &[String]) -> bool {
    valid_id(id)
        && valid_text(name, 48)
        && version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
        && (2..=4).contains(&permissions.len())
        && permissions.iter().enumerate().all(|(i, p)| {
            matches!(p.as_str(), TOOLBAR | TOAST | BADGE | COUNT) && !permissions[..i].contains(p)
        })
        && [TOOLBAR, TOAST]
            .iter()
            .all(|p| permissions.iter().any(|v| v == p))
}

// Serde also accepts tuples for structs and {"toast":null} for a unit enum.
// Check the public JSON representation after typed decoding. The typed pass
// must consume the original input so duplicate fields cannot be collapsed.
fn canonical_shape(raw: &str) -> bool {
    let Ok(json) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    json["commands"]
        .as_array()
        .is_some_and(|items| items.iter().all(|c| c["action"].is_string()))
        && json["ui"]["toolbar"]
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_object))
        && json.get("events").is_none_or(|events| {
            events.as_array().is_some_and(|items| {
                items
                    .iter()
                    .all(|e| e["event"].is_string() && e["action"].is_string())
            })
        })
}

impl Manifest {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_BYTES {
            return Err("Манифест больше 16 КиБ".into());
        }
        let this: Self = serde_json::from_str(raw).map_err(|e| {
            format!(
                "Ошибка манифеста в строке {}, столбце {}",
                e.line(),
                e.column()
            )
        })?;
        if this.api_version != "0.1" {
            return Err("Плагину нужна другая версия API. Поддерживается 0.1".into());
        }
        if !canonical_shape(raw) {
            return Err("Структура манифеста не соответствует схеме API 0.1".into());
        }
        if !valid_metadata(&this.id, &this.name, &this.version, &this.permissions) {
            return Err("Проверьте идентификатор, имя, версию и разрешения плагина".into());
        }
        if !(1..=MAX_BUTTONS).contains(&this.commands.len())
            || this.ui.toolbar.len() != this.commands.len()
            || this.events.len() > this.commands.len()
        {
            return Err(
                "Нужно от 1 до 4 команд, по одной кнопке и не более одной подписки на команду"
                    .into(),
            );
        }
        for (i, command) in this.commands.iter().enumerate() {
            if !valid_id(&command.id)
                || !valid_text(&command.text, 160)
                || this.commands[..i].iter().any(|c| c.id == command.id)
            {
                return Err("Проверьте идентификаторы и текст команд плагина".into());
            }
        }
        let known = |id: &str| this.commands.iter().any(|c| c.id == id);
        for (i, button) in this.ui.toolbar.iter().enumerate() {
            if !known(&button.command)
                || !valid_text(&button.label, 24)
                || !matches!(
                    button.icon.as_str(),
                    "plugin" | "tabs" | "timer" | "note" | "spark" | "chart" | "bookmark" | "focus"
                )
                || this.ui.toolbar[..i]
                    .iter()
                    .any(|b| b.command == button.command)
            {
                return Err("Проверьте значки, подписи кнопок и ссылки на команды".into());
            }
        }
        for (i, sub) in this.events.iter().enumerate() {
            if !known(&sub.command) || this.events[..i].iter().any(|s| s.command == sub.command) {
                return Err("Подписка повторяется или содержит неизвестную команду".into());
            }
        }
        let has_badge = !this.events.is_empty();
        let needs_count = has_badge
            || this
                .commands
                .iter()
                .any(|c| matches!(c.action, Action::ToastCount));
        if this.requests(BADGE) != has_badge || this.requests(COUNT) != needs_count {
            return Err(
                "Разрешения ui.badge и tabs.count должны соответствовать действиям плагина".into(),
            );
        }
        Ok(this)
    }

    fn requests(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    // A manifest is reachable here only while all requested permissions are granted.
    pub fn invoke(&self, id: &str, tab_count: usize) -> Result<String, String> {
        let command = self
            .commands
            .iter()
            .find(|c| c.id == id)
            .ok_or("Команда не найдена")?;
        Ok(match command.action {
            Action::Toast => command.text.clone(),
            Action::ToastCount => format!("{} — {tab_count}", command.text),
        })
    }

    // One projection per window, with no process-global counters or queues.
    pub fn buttons(&self, tab_count: usize) -> Vec<super::ButtonView> {
        self.ui
            .toolbar
            .iter()
            .map(|button| {
                let badge = self
                    .events
                    .iter()
                    .find(|s| s.command == button.command)
                    .map(|s| match (s.event, s.action) {
                        (Event::CountChanged, EventAction::SetBadge) => tab_count.to_string(),
                    });
                super::ButtonView {
                    command: button.command.clone(),
                    label: button.label.clone(),
                    icon: button.icon.clone(),
                    badge,
                }
            })
            .collect()
    }
}
