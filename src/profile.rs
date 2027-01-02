//! Состояние профиля, блокировка и компактный формат сессии на основе Axiom 0.8.5.
use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::security;

const MAX_SESSION: u64 = 32 << 20;

pub struct Profile {
    pub root: PathBuf,
    pub private: bool,
    pub name: String,
    // Система освободит замок даже при нештатном завершении.
    _lock: File,
}

impl Profile {
    pub fn resolve(
        (path, name, private): (PathBuf, String, bool),
        urls: &[String],
    ) -> Result<Option<Self>> {
        // A simultaneous first launch may still be creating its first window.
        // Retry the lock too, in case that process exits before it becomes ready.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        loop {
            if let Some(mut profile) = Self::try_open(path.clone())? {
                profile.name = name;
                profile.private = private;
                return Ok(Some(profile));
            }
            if !private && crate::desktop::activate(&path, urls)? {
                return Ok(None);
            }
            if private || std::time::Instant::now() >= deadline {
                bail!("Профиль занят. Дождитесь ответа другого окна Lightning.");
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }

    pub fn location() -> Result<PathBuf> {
        let root = match env::var_os("LIGHTNING_PROFILE").filter(|s| !s.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(env::var_os("LOCALAPPDATA").context("Нет LOCALAPPDATA")?)
                .join("AxiomLightning/Core/Default"),
        };
        Ok(root)
    }

    fn try_open(root: PathBuf) -> Result<Option<Self>> {
        fs::create_dir_all(&root).context("Не удалось создать папку профиля")?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("instance.lock"))?;
        match file.try_lock() {
            Ok(()) => (),
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
        let profile = Self {
            root,
            _lock: file,
            private: false,
            name: "Default".into(),
        };
        profile.clear_ready();
        Ok(Some(profile))
    }

    pub fn ready(&self) -> Result<()> {
        let info = serde_json::json!({
            "pid":std::process::id(), "ready":true, "launch":crate::desktop::launch_key()?
        });
        write_json(&self.root.join("instance.json"), &info)
    }

    pub fn clear_ready(&self) {
        let _ = fs::remove_file(self.root.join("instance.json"));
    }

    pub fn load(&self) -> Result<Session> {
        let path = self.root.join("session.json");
        let file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Session::default()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_SESSION + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 <= MAX_SESSION
            && let Ok(session) = serde_json::from_slice(&bytes)
        {
            return Ok(session);
        }
        // Не перезаписываем повреждённый файл пустой сессией.
        fs::rename(&path, path.with_extension("json.bad"))?;
        Ok(Session::default())
    }

    pub fn save(&self, session: &Session) -> Result<()> {
        if self.private {
            return Ok(());
        }
        write_json(&self.root.join("session.json"), session)
    }
}

/// Как в storage::write_bytes, сбрасываем данные на диск до подмены рабочего файла.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = File::create_new(&tmp)?;
    let bytes = serde_json::to_vec(value)?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_SESSION, "Слишком большая сессия");
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, path)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Tech,
    Rail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Google,
    Yandex,
    Bing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchStyle {
    #[default]
    Classic,
    Rounded,
    Minimal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Search {
    pub engine: SearchEngine,
    pub style: SearchStyle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    #[default]
    Appearance,
    Search,
    Security,
    Plugins,
    Updates,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferences: Option<Section>,
}

impl SavedTab {
    pub fn preferences(section: Section) -> Self {
        Self {
            url: String::new(),
            title: "Настройки".into(),
            preferences: Some(section),
        }
    }

    /// Валидируем и при чтении старой сессии, и перед записью.
    pub fn new(url: &str, title: &str) -> Self {
        if !security::valid_url(url) {
            return Self::default();
        }
        Self {
            url: url.into(),
            title: title.chars().take(256).collect(),
            preferences: None,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    pub tabs: usize,
    pub active: usize,
    pub maximized: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    #[serde(
        default,
        deserialize_with = "crate::theme::read_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_theme: Option<crate::theme::ThemePackage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network_monitor: Option<bool>,
    pub layout: Layout,
    pub theme: Theme,
    pub search: Search,
    #[serde(flatten)]
    pub updates: crate::updates::Preferences,
    pub tabs: Vec<SavedTab>,
    pub windows: Vec<SavedWindow>,
}

impl Session {
    /// Окна хранят число последовательных вкладок и относительный номер активной.
    /// Восстановление не создаёт WebView для фоновых вкладок.
    pub fn restore(self) -> Vec<(SavedWindow, Vec<SavedTab>)> {
        let mut windows = self.windows;
        let tabs: Vec<_> = self
            .tabs
            .into_iter()
            .map(|t| match t.preferences {
                Some(section) => SavedTab::preferences(section),
                None => SavedTab::new(&t.url, &t.title),
            })
            .collect();
        let count = windows
            .iter()
            .try_fold(0usize, |n, w| n.checked_add(w.tabs));
        if count != Some(tabs.len()) || windows.len() > 32 {
            windows = vec![SavedWindow {
                tabs: tabs.len(),
                ..Default::default()
            }];
        }
        let mut tabs = tabs.into_iter();
        let mut result: Vec<_> = windows
            .into_iter()
            .filter(|w| w.tabs > 0)
            .map(|mut w| {
                w.active = w.active.min(w.tabs - 1);
                let pages = tabs.by_ref().take(w.tabs).collect();
                (w, pages)
            })
            .collect();
        if result.is_empty() {
            result.push((SavedWindow::default(), vec![SavedTab::default()]));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_exclusive_and_keeps_its_session() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let metadata = dir.path().join("instance.json");
        // Simulate a crash that left a ready record after releasing the lock.
        fs::write(
            &metadata,
            br#"{"pid":1,"ready":true,"launch":"00000000000000000000000000000000"}"#,
        )?;
        let p = Profile::try_open(dir.path().into())?.unwrap();
        assert!(!metadata.exists());
        assert!(Profile::try_open(dir.path().into())?.is_none());
        p.ready()?;
        assert!(metadata.is_file());
        assert!(Profile::try_open(dir.path().into())?.is_none());
        assert!(metadata.is_file());
        p.clear_ready();
        let mut session = Session {
            layout: Layout::Rail,
            theme: Theme::Light,
            search: Search {
                engine: SearchEngine::Yandex,
                style: SearchStyle::Rounded,
            },
            ..Default::default()
        };
        session
            .tabs
            .push(SavedTab::new("https://example.org/", "Example"));
        session.tabs.push(SavedTab::default());
        session
            .tabs
            .push(SavedTab::new("https://example.net/", "Other"));
        session.windows.push(SavedWindow {
            tabs: 2,
            active: 1,
            maximized: true,
        });
        session.windows.push(SavedWindow {
            tabs: 1,
            active: 0,
            maximized: false,
        });
        p.save(&session)?;
        p.save(&session)?;
        drop(p);
        let reopened = Profile::try_open(dir.path().into())?.unwrap().load()?;
        assert_eq!(reopened.theme, Theme::Light);
        assert_eq!(reopened.layout, Layout::Rail);
        assert_eq!(reopened.search, session.search);
        let windows = reopened.restore();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].0.active, 1);
        assert!(windows[0].0.maximized);
        assert_eq!(windows[0].1[1].url, "");
        assert_eq!(windows[1].1[0].title, "Other");
        Ok(())
    }

    #[test]
    fn old_sessions_keep_tabs_and_default_search() {
        let old: Session =
            serde_json::from_str(r#"{"layout":"rail","tabs":[{"url":"https://example.com/"}]}"#)
                .unwrap();
        assert_eq!(old.layout, Layout::Rail);
        assert_eq!(old.search.engine, SearchEngine::DuckDuckGo);
        assert_eq!(old.search.style, SearchStyle::Classic);
        assert_eq!(old.restore()[0].1[0].url, "https://example.com/");
    }

    #[test]
    fn preferences_are_local_even_if_a_saved_url_is_present() {
        let data = r#"{"tabs":[{"url":"https://example.org/","title":"Example","preferences":"plugins"}]}"#;
        let saved: Session = serde_json::from_str(data).unwrap();
        let restored = saved.restore();
        let tab = &restored[0].1[0];
        assert_eq!(tab.preferences, Some(Section::Plugins));
        assert_eq!(tab.title, "Настройки");
        assert!(tab.url.is_empty());
    }

    #[test]
    fn malformed_window_lengths_and_credentials_are_not_trusted() {
        let input = Session {
            tabs: vec![SavedTab {
                url: "https://user:pw@example.org/".into(),
                title: "private".into(),
                preferences: None,
            }],
            windows: vec![
                SavedWindow {
                    tabs: usize::MAX,
                    active: 1,
                    maximized: false,
                },
                SavedWindow {
                    tabs: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
        .restore();
        assert_eq!(input.len(), 1);
        assert_eq!(input[0].0.active, 0);
        assert_eq!(input[0].1[0].url, "");
        assert_eq!(input[0].1[0].title, "");
        assert_eq!(Session::default().restore()[0].1.len(), 1);
    }

    #[test]
    fn damaged_json_is_preserved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = Profile::try_open(dir.path().into())?.unwrap();
        fs::write(p.root.join("session.json"), b"{bad")?;
        assert!(p.load()?.tabs.is_empty());
        assert_eq!(fs::read(p.root.join("session.json.bad"))?, b"{bad");
        Ok(())
    }
}
