//! Separate data files for the profile catalog and per-profile library.
//! Session recovery stays independent of bookmark/search writes.
use crate::{
    profile::{Profile, write_json},
    security,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use windows::Win32::System::Com::CoCreateGuid;

pub type Catalog = BTreeMap<String, String>;
pub type Selection = (PathBuf, String, bool);
fn read<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    if !path.try_exists()? {
        return Ok(T::default());
    }
    ensure!(path.metadata()?.len() < 8 << 20, "Файл слишком большой");
    serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("Не удалось открыть {}", path.display()))
}
pub(crate) fn identifier() -> Result<String> {
    Ok(format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128()))
}
pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn catalog() -> Result<Catalog> {
    read(&Profile::location()?.join("profiles.json"))
}

pub const DEFAULT_ID: &str = "default";

pub fn selected(base: &Path, names: &Catalog, id: &str) -> Result<Selection> {
    if id == DEFAULT_ID {
        return Ok((base.to_owned(), "Default".into(), false));
    }
    ensure!(valid_id(id), "Недопустимый профиль");
    let (name, _) = names
        .iter()
        .find(|(_, v)| *v == id)
        .context("Профиль не найден")?;
    Ok((base.join("profiles").join(id), name.clone(), false))
}

pub fn selection(
    event_loop: &mut tao::event_loop::EventLoop<(tao::window::WindowId, crate::view::Message)>,
    urls: &[String],
) -> Result<Option<Selection>> {
    let base = Profile::location()?;
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--profile-id") => {
            let id = args.next().context("Нет профиля")?;
            ensure!(valid_id(&id), "Недопустимый профиль");
            selected(&base, &catalog()?, &id).map(Some)
        }
        Some("--profile-default") => selected(&base, &Catalog::new(), DEFAULT_ID).map(Some),
        Some("--private") => {
            let id = args.next().context("Используйте --launch-private")?;
            ensure!(valid_id(&id), "Нет приватной сессии");
            let path = base.join("private").join(id);
            fs::create_dir(&path)?;
            Ok(Some((path, "Инкогнито".into(), true)))
        }
        mode => {
            let names = catalog()?;
            let forced = mode == Some("--profile-chooser");
            if !forced && names.is_empty() {
                return selected(&base, &names, DEFAULT_ID).map(Some);
            }
            let preferred = read::<Option<String>>(&base.join("startup-profile.json"))
                .unwrap_or_default()
                .filter(|id| selected(&base, &names, id).is_ok());
            if !forced && let Some(id) = &preferred {
                return selected(&base, &names, id).map(Some);
            }
            crate::chooser::choose(event_loop, &base, names, preferred, urls)
        }
    }
}

pub fn special_launch() -> Result<bool> {
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some("--app") {
        crate::desktop::run_site(&args.next().context("Нет приложения")?)?;
        return Ok(true);
    }
    if mode.as_deref() != Some("--launch-private")
        && !(mode.as_deref() == Some("--private") && args.next().is_none())
    {
        return Ok(false);
    }
    let root = Profile::location()?.join("private");
    fs::create_dir_all(&root)?;
    let id = identifier()?;
    let path = root.join(&id);
    let status = Command::new(std::env::current_exe()?)
        .args(["--private", &id])
        .args(std::env::args().skip(2).filter(|s| security::valid_url(s)))
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
        .env("LIGHTNING_NO_UPDATES", "1")
        .status()?;
    // WebView2 processes may hold locks for a moment after their host exits.
    for i in 0..60 {
        match fs::remove_dir_all(&path) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) if i == 59 => return Err(e).context("Не удалось удалить временный профиль"),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
        }
    }
    ensure!(status.success(), "Приватное окно завершилось с ошибкой");
    Ok(true)
}

fn catalog_guard(root: &Path) -> Result<fs::File> {
    fs::create_dir_all(root)?;
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("catalog.lock"))?;
    file.try_lock()
        .context("Каталог профилей занят. Повторите попытку.")?;
    Ok(file)
}

pub fn remember(base: &Path, id: Option<&str>) -> Result<()> {
    let _guard = catalog_guard(base)?;
    write_json(&base.join("startup-profile.json"), &id)
}

pub fn create_profile(name: &str) -> Result<String> {
    ensure!(
        !name.is_empty() && name.chars().count() <= 40 && !name.chars().any(char::is_control),
        "Укажите имя профиля до 40 символов"
    );
    let root = Profile::location()?;
    let _guard = catalog_guard(&root)?;
    let mut names = catalog()?;
    ensure!(names.len() < 64, "Достигнут лимит профилей");
    let key = name.to_lowercase();
    ensure!(
        !matches!(key.as_str(), "default" | "основной" | "инкогнито")
            && !names.keys().any(|n| n.to_lowercase() == key),
        "Профиль уже существует"
    );
    let id = identifier()?;
    names.insert(name.to_owned(), id.clone());
    write_json(&root.join("profiles.json"), &names)?;
    Ok(id)
}
fn open_profile(name: &str) -> Result<()> {
    let mut cmd = Command::new(std::env::current_exe()?);
    if name != "Default" {
        let id = catalog()?.remove(name).context("Профиль не найден")?;
        ensure!(valid_id(&id), "Недопустимый профиль");
        cmd.args(["--profile-id", &id]);
    } else {
        cmd.arg("--profile-default");
    }
    cmd.env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
        .spawn()?;
    Ok(())
}

#[derive(Default, Clone, Deserialize, Serialize)]
pub struct Bookmark {
    title: String,
    url: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    bookmarks: Vec<Bookmark>,
    history: Vec<String>,
    save_history: bool,
    deny_permissions: bool,
    tools: BTreeSet<String>,
    bar: bool,
}
impl Default for Saved {
    fn default() -> Self {
        Self {
            bar: true,
            save_history: true,
            deny_permissions: false,
            bookmarks: vec![],
            history: vec![],
            tools: BTreeSet::new(),
        }
    }
}

pub struct Library {
    file: PathBuf,
    name: String,
    pub private: bool,
    state: Saved,
    downloads: Vec<Value>,
}
impl Library {
    pub fn open(profile: &Profile) -> Result<Self> {
        let file = profile.root.join("library.json");
        let state: Saved = read(&file)?;
        Ok(Self {
            file,
            name: profile.name.clone(),
            private: profile.private,
            state,
            downloads: vec![],
        })
    }
    pub fn status(&self) -> Value {
        let mut profiles = vec!["Default".to_owned()];
        if !self.private {
            profiles.extend(catalog().unwrap_or_default().into_keys());
        }
        json!({"type":"core","profile":self.name,"profiles":profiles,"incognito":self.private,
            "bookmarks":self.state.bookmarks,"bar":self.state.bar,"history":self.state.history,
            "saveHistory":!self.private && self.state.save_history,
            "denyPermissions":self.deny_permissions(),
            "tools":self.state.tools,"downloads":self.downloads})
    }
    pub fn deny_permissions(&self) -> bool {
        self.private || self.state.deny_permissions
    }
    pub fn enabled(&self, id: &str) -> bool {
        !self.private && self.state.tools.contains(id)
    }
    pub fn download(&mut self, name: String, status: &str) {
        self.downloads.retain(|d| d["name"] != name);
        self.downloads
            .insert(0, json!({"name":name,"status":status}));
        self.downloads.truncate(50);
    }
    pub fn search(&mut self, query: &str) -> Result<()> {
        let query = query.trim();
        if self.private || !self.state.save_history || query.len() > 1024 || query.is_empty() {
            return Ok(());
        }
        let mut state = self.state.clone();
        state.history.retain(|item| item != query);
        state.history.insert(0, query.to_string());
        state.history.truncate(200);
        self.save(state)
    }
    fn save(&mut self, state: Saved) -> Result<()> {
        ensure!(!self.private, "Недоступно в инкогнито");
        ensure!(
            serde_json::to_vec(&state)?.len() < 8 << 20,
            "Библиотека заполнена"
        );
        write_json(&self.file, &state)?;
        self.state = state;
        Ok(())
    }
    pub fn apply(&mut self, action: &str, value: &str, title: &str, url: &str) -> Result<()> {
        match action {
            "profile_open" => return open_profile(value),
            "downloads" => return crate::desktop::open_downloads(),
            "core_status" => return Ok(()),
            _ => ensure!(!self.private, "Недоступно в инкогнито"),
        }
        let mut saved = self.state.clone();
        match action {
            "profile_chooser" => {
                Command::new(std::env::current_exe()?)
                    .arg("--profile-chooser")
                    .env_remove("WEBVIEW2_USER_DATA_FOLDER")
                    .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                    .spawn()?;
                return Ok(());
            }
            "profile_create" => {
                let name = value.trim();
                create_profile(name)?;
                return open_profile(name);
            }
            "incognito" => {
                Command::new(std::env::current_exe()?)
                    .arg("--launch-private")
                    .spawn()?;
                return Ok(());
            }
            "bookmark_toggle" => {
                ensure!(
                    security::valid_url(url) && url.len() <= 8192,
                    "Откройте сайт для добавления закладки"
                );
                if let Some(index) = saved.bookmarks.iter().position(|b| b.url == url) {
                    saved.bookmarks.remove(index);
                } else {
                    ensure!(saved.bookmarks.len() < 1000, "Панель закладок заполнена");
                    saved.bookmarks.push(Bookmark {
                        title: title.chars().take(180).collect(),
                        url: url.into(),
                    })
                }
            }
            "bookmark_remove" => saved.bookmarks.retain(|b| b.url != value),
            "bookmark_bar" => saved.bar = value.parse()?,
            "history_clear" => saved.history.clear(),
            "save_history" => saved.save_history = value.parse()?,
            "deny_permissions" => saved.deny_permissions = value.parse()?,
            "tool_toggle" => {
                ensure!(
                    crate::plugins::tools::IDS.contains(&value),
                    "Неизвестный инструмент"
                );
                if !saved.tools.remove(value) {
                    saved.tools.insert(value.into());
                }
            }
            "install_site" => return crate::desktop::install_site(url),
            _ => bail!("Неизвестная команда"),
        }
        self.save(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_choice_must_name_a_catalog_entry() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        let id = "0123456789abcdef0123456789abcdef";
        let names = Catalog::from([("Работа".to_owned(), id.to_owned())]);
        assert_eq!(selected(base, &names, DEFAULT_ID)?.0, base);
        let (path, name, private) = selected(base, &names, id)?;
        assert_eq!(path, base.join("profiles").join(id));
        assert_eq!(name, "Работа");
        assert!(!private);
        for invalid in [
            "../private",
            "Default",
            "",
            "0123456789abcdef0123456789abcdee",
        ] {
            assert!(selected(base, &names, invalid).is_err());
        }
        let pref = base.join("startup-profile.json");
        assert_eq!(read::<Option<String>>(&pref)?, None);
        remember(base, Some(id))?;
        assert_eq!(read::<Option<String>>(&pref)?.as_deref(), Some(id));
        remember(base, None)?;
        assert_eq!(read::<Option<String>>(&pref)?, None);
        assert!(!base.join("session.json").exists());
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    fn privacy_choices_survive_restart_and_do_not_delete_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = Library {
            file: dir.path().join("library.json"),
            name: "Test".into(),
            private: false,
            state: serde_json::from_str(r#"{"history":["old"]}"#).unwrap(),
            downloads: vec![],
        };
        assert!(data.state.save_history && !data.deny_permissions());
        data.apply("save_history", "false", "", "").unwrap();
        data.apply("deny_permissions", "true", "", "").unwrap();
        data.search("not recorded").unwrap();
        data.state = read(&data.file).unwrap();
        assert_eq!(data.state.history, ["old"]);
        assert!(!data.state.save_history && data.deny_permissions());
        data.apply("save_history", "true", "", "").unwrap();
        data.search("new").unwrap();
        assert_eq!(data.state.history, ["new", "old"]);
        data.private = true;
        assert!(data.apply("deny_permissions", "false", "", "").is_err());
        assert_eq!(data.status()["saveHistory"], false);
    }
    #[test]
    fn private_and_normal_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = Library {
            file: dir.path().join("library.json"),
            name: "Test".into(),
            private: true,
            state: Saved::default(),
            downloads: vec![],
        };
        data.search("Secret").unwrap();
        assert!(
            data.apply("bookmark_toggle", "", "Title", "https://example.org")
                .is_err()
        );
        assert!(!data.file.exists());
        data.private = false;
        for q in ["One", "Two", "One"] {
            data.search(q).unwrap();
        }
        data.apply("bookmark_toggle", "", "Title", "https://example.org")
            .unwrap();
        let saved: Saved = read(&data.file).unwrap();
        assert_eq!(saved.bookmarks.len(), 1);
        assert_eq!(saved.history, vec!["One", "Two"]);
        assert!(
            data.apply("bookmark_toggle", "", "Title", "file:///etc")
                .is_err()
        );
        data.apply("history_clear", "", "", "").unwrap();
        assert!(data.state.history.is_empty());
    }
}
