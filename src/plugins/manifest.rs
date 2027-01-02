//! API 0.1 and 0.2 have a closed vocabulary. No plugin-provided code or
//! arbitrary IPC: 0.2 only adds declarative, host/path scoped page CSS.
use serde::Deserialize;
use serde_json::Value;

use super::page_css;

pub(super) const MAX_READ: usize = 64 * 1024;
const MAX_BYTES_01: usize = 16 * 1024;
const MAX_BYTES_02: usize = 64 * 1024;
const MAX_BUTTONS: usize = 4;
pub(super) const TOOLBAR: &str = "ui.toolbar";
pub(super) const TOAST: &str = "ui.toast";
pub(super) const BADGE: &str = "ui.badge";
pub(super) const COUNT: &str = "tabs.count";
pub(super) const PAGE_CSS: &str = "page.css";
const API_01: &str = "0.1";
const API_02: &str = "0.2";

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    api_version: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    #[serde(default)]
    commands: Vec<Command>,
    #[serde(default)]
    events: Vec<Subscription>,
    #[serde(default)]
    ui: Ui,
    #[serde(default)]
    page: Option<Page>,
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

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ui {
    #[serde(default)]
    toolbar: Vec<Button>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    css: Vec<page_css::Rule>,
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

fn valid_identity(id: &str, name: &str, version: &str) -> bool {
    valid_id(id)
        && valid_text(name, 48)
        && version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

fn unique_known_permissions(permissions: &[String]) -> bool {
    (1..=5).contains(&permissions.len())
        && permissions.iter().enumerate().all(|(i, p)| {
            matches!(p.as_str(), TOOLBAR | TOAST | BADGE | COUNT | PAGE_CSS)
                && !permissions[..i].contains(p)
        })
}

// UI permissions always come as a complete toolbar/toast pair. A manifest may
// additionally request page.css, which by itself is a valid 0.2 plugin.
fn valid_permission_sets(permissions: &[String]) -> bool {
    let has = |permission: &str| permissions.iter().any(|p| p == permission);
    let ui = permissions.iter().filter(|p| *p != PAGE_CSS).count();
    unique_known_permissions(permissions)
        && (ui == 0 || (has(TOOLBAR) && has(TOAST)))
        && (has(PAGE_CSS) || (2..=4).contains(&permissions.len()))
}

fn valid_metadata_01(id: &str, name: &str, version: &str, permissions: &[String]) -> bool {
    valid_identity(id, name, version)
        && (2..=4).contains(&permissions.len())
        && permissions.iter().enumerate().all(|(i, p)| {
            matches!(p.as_str(), TOOLBAR | TOAST | BADGE | COUNT) && !permissions[..i].contains(p)
        })
        && [TOOLBAR, TOAST]
            .iter()
            .all(|p| permissions.iter().any(|v| v == p))
}

// The catalog index stores no api_version, so it accepts any permission set
// that is valid for either 0.1 or 0.2. The manifest itself is the authority
// and is parsed again before any plugin becomes active.
pub(super) fn valid_metadata(id: &str, name: &str, version: &str, permissions: &[String]) -> bool {
    valid_identity(id, name, version) && valid_permission_sets(permissions)
}

// Serde also accepts tuples for structs and {"toast":null} for a unit enum.
// Check the public JSON representation after typed decoding. The typed pass
// must consume the original input so duplicate fields cannot be collapsed.
fn canonical_shape(raw: &str, api: &str) -> bool {
    let Ok(json) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    let Some(root) = json.as_object() else {
        return false;
    };
    let v2 = api == API_02;
    let commands_ok = match root.get("commands") {
        None => v2,
        Some(commands) => commands.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|c| c.is_object() && c["action"].is_string())
        }),
    };
    let toolbar_ok = match root.get("ui") {
        None => v2,
        Some(ui) => ui.as_object().is_some_and(|ui| match ui.get("toolbar") {
            None => v2,
            Some(toolbar) => toolbar
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_object)),
        }),
    };
    let events_ok = root.get("events").is_none_or(|events| {
        events.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|e| e.is_object() && e["event"].is_string() && e["action"].is_string())
        })
    });
    let page_ok = match root.get("page") {
        None => true,
        Some(page) if v2 => page.as_object().is_some_and(|page| {
            page.get("css")
                .and_then(Value::as_array)
                .is_some_and(|rules| {
                    rules.iter().all(|rule| {
                        rule.as_object().is_some_and(|rule| {
                            rule.get("domains")
                                .and_then(Value::as_array)
                                .is_some_and(|domains| domains.iter().all(Value::is_string))
                                && rule.get("paths").is_none_or(|paths| {
                                    paths
                                        .as_array()
                                        .is_some_and(|paths| paths.iter().all(Value::is_string))
                                })
                                && rule.get("css").is_some_and(Value::is_string)
                        })
                    })
                })
        }),
        Some(_) => false,
    };
    commands_ok && toolbar_ok && events_ok && page_ok
}

impl Manifest {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_READ {
            return Err("Манифест больше 64 КиБ".into());
        }
        let mut this: Self = serde_json::from_str(raw).map_err(|e| {
            format!(
                "Ошибка манифеста в строке {}, столбце {}",
                e.line(),
                e.column()
            )
        })?;
        match this.api_version.as_str() {
            API_01 => {
                if raw.len() > MAX_BYTES_01 {
                    return Err("Манифест больше 16 КиБ".into());
                }
                if !canonical_shape(raw, API_01) {
                    return Err("Структура манифеста не соответствует схеме API 0.1".into());
                }
                this.validate_01()?;
            }
            API_02 => {
                if raw.len() > MAX_BYTES_02 {
                    return Err("Манифест больше 64 КиБ".into());
                }
                if !canonical_shape(raw, API_02) {
                    return Err("Структура манифеста не соответствует схеме API 0.2".into());
                }
                this.validate_02()?;
            }
            _ => {
                return Err(
                    "Плагину нужна другая версия API. Поддерживаются версии 0.1 и 0.2".into(),
                );
            }
        }
        Ok(this)
    }

    fn validate_01(&self) -> Result<(), String> {
        if !valid_metadata_01(&self.id, &self.name, &self.version, &self.permissions) {
            return Err("Проверьте идентификатор, имя, версию и разрешения плагина".into());
        }
        if self.page.is_some() {
            return Err("Правила page.css требуют API 0.2 и разрешения page.css".into());
        }
        if !(1..=MAX_BUTTONS).contains(&self.commands.len())
            || self.ui.toolbar.len() != self.commands.len()
            || self.events.len() > self.commands.len()
        {
            return Err(
                "Нужно от 1 до 4 команд, по одной кнопке и не более одной подписки на команду"
                    .into(),
            );
        }
        self.validate_commands()?;
        let has_badge = !self.events.is_empty();
        let needs_count = has_badge
            || self
                .commands
                .iter()
                .any(|c| matches!(c.action, Action::ToastCount));
        if !self.requests(TOOLBAR)
            || !self.requests(TOAST)
            || self.requests(BADGE) != has_badge
            || self.requests(COUNT) != needs_count
        {
            return Err(
                "Разрешения ui.badge и tabs.count должны соответствовать действиям плагина".into(),
            );
        }
        Ok(())
    }

    fn validate_02(&mut self) -> Result<(), String> {
        if !valid_metadata(&self.id, &self.name, &self.version, &self.permissions) {
            return Err("Проверьте идентификатор, имя, версию и разрешения плагина".into());
        }
        if self.commands.len() > MAX_BUTTONS
            || self.ui.toolbar.len() != self.commands.len()
            || self.events.len() > self.commands.len()
        {
            return Err(
                "Нужно не более 4 команд, по одной кнопке на команду и не более одной подписки на команду"
                    .into(),
            );
        }
        self.validate_commands()?;
        let has_ui = !self.commands.is_empty();
        let has_badge = !self.events.is_empty();
        let needs_count = has_badge
            || self
                .commands
                .iter()
                .any(|c| matches!(c.action, Action::ToastCount));
        if self.requests(TOOLBAR) != has_ui
            || self.requests(TOAST) != has_ui
            || self.requests(BADGE) != has_badge
            || self.requests(COUNT) != needs_count
        {
            return Err(
                "Разрешения ui.toolbar, ui.toast, ui.badge и tabs.count должны соответствовать действиям плагина"
                    .into(),
            );
        }
        let requests_page = self.requests(PAGE_CSS);
        match &mut self.page {
            Some(page) => {
                if !requests_page {
                    return Err("Для правил page.css нужно разрешение page.css".into());
                }
                page_css::validate(&mut page.css)?;
            }
            None => {
                if requests_page {
                    return Err(
                        "Разрешение page.css указано, но правила страницы отсутствуют".into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn validate_commands(&self) -> Result<(), String> {
        for (i, command) in self.commands.iter().enumerate() {
            if !valid_id(&command.id)
                || !valid_text(&command.text, 160)
                || self.commands[..i].iter().any(|c| c.id == command.id)
            {
                return Err("Проверьте идентификаторы и текст команд плагина".into());
            }
        }
        let known = |id: &str| self.commands.iter().any(|c| c.id == id);
        for (i, button) in self.ui.toolbar.iter().enumerate() {
            if !known(&button.command)
                || !valid_text(&button.label, 24)
                || !matches!(
                    button.icon.as_str(),
                    "plugin" | "tabs" | "timer" | "note" | "spark" | "chart" | "bookmark" | "focus"
                )
                || self.ui.toolbar[..i]
                    .iter()
                    .any(|b| b.command == button.command)
            {
                return Err("Проверьте значки, подписи кнопок и ссылки на команды".into());
            }
        }
        for (i, sub) in self.events.iter().enumerate() {
            if !known(&sub.command) || self.events[..i].iter().any(|s| s.command == sub.command) {
                return Err("Подписка повторяется или содержит неизвестную команду".into());
            }
        }
        Ok(())
    }

    fn requests(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    pub(super) fn api_version(&self) -> &str {
        &self.api_version
    }

    pub(super) fn page_css(&self) -> &[page_css::Rule] {
        self.page.as_ref().map_or(&[], |page| &page.css)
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
