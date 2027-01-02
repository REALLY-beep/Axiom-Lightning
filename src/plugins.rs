//! Lightning Plugin SDK 0.1/0.2. The host owns this registry and supplies a
//! count for the calling window. Plugins are data and never receive host
//! objects; 0.2 adds only declarative, domain-scoped page CSS.
#[cfg(feature = "adblock")]
pub mod adblock;
mod manifest;
#[cfg(feature = "network-monitor")]
pub mod network;
pub mod page_css;
#[cfg(feature = "skydive")]
pub mod skydive;
mod storage;
#[cfg(test)]
mod tests;
pub mod tools;

use std::path::{Path, PathBuf};

use manifest::Manifest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_PLUGINS: usize = 16;
const BAD_INDEX: &str = "Не удалось прочитать каталог плагинов. Изменения заблокированы";
const CHANGED: &str = "Манифест изменён или повреждён. Переустановите плагин";
const INACTIVE: &str = "Плагин выключен или выгружен";

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginRequest {
    Install { manifest: String },
    Enable { id: String, grants: Vec<String> },
    Disable { id: String },
    Unload { id: String },
    Remove { id: String },
    Invoke { id: String, command: String },
}

#[derive(Serialize)]
pub struct PluginView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    pub enabled: bool,
    pub loaded: bool,
    pub buttons: Vec<ButtonView>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct ButtonView {
    pub icon: String,
    pub command: String,
    pub label: String,
    pub badge: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    digest: String,
    grants: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    version: String,
    permissions: Vec<String>,
    digest: String,
    consent: Option<Consent>,
    #[serde(skip)]
    loaded: Option<Manifest>,
    #[serde(skip)]
    error: Option<String>,
}

/// Read only the explicitly selected manifest, with the same size and file checks as installation.
pub fn read_manifest_file(path: &Path) -> Result<String, String> {
    storage::read(path, manifest::MAX_READ).map_err(|_| "Не удалось прочитать манифест".into())
}

/// Validate without writing to the registry or granting permissions.
pub fn validate_manifest(raw: &str) -> Result<serde_json::Value, String> {
    let manifest = Manifest::parse(raw)?;
    let scopes: Vec<_> = manifest
        .page_css()
        .iter()
        .map(|r| serde_json::json!({"domains":r.domains,"paths":r.paths}))
        .collect();
    Ok(
        serde_json::json!({"id":manifest.id,"name":manifest.name,"version":manifest.version,
        "api_version":manifest.api_version(),"permissions":manifest.permissions,"scopes":scopes,
        "scope_note":"Domains include subdomains; empty paths means the entire site.",
        "sha256":digest(raw)}),
    )
}

fn digest(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}

impl Entry {
    fn install(raw: &str) -> Result<Self, String> {
        let m = Manifest::parse(raw)?;
        Ok(Self {
            id: m.id,
            name: m.name,
            version: m.version,
            permissions: m.permissions,
            digest: digest(raw),
            consent: None,
            loaded: None,
            error: None,
        })
    }

    // Prefix keeps even ids such as "con" away from Windows device names.
    fn path(&self, directory: &Path) -> PathBuf {
        directory.join(format!("plugin-{}.json", self.id))
    }

    fn authorized(&self) -> bool {
        self.consent.as_ref().is_some_and(|consent| {
            consent.digest == self.digest
                && consent.grants.len() == self.permissions.len()
                && self.permissions.iter().all(|p| consent.grants.contains(p))
        })
    }

    fn load(&mut self, directory: &Path) -> Result<(), String> {
        if !self.authorized() {
            return Err("Не подтверждены все разрешения этой версии плагина".into());
        }
        // 0.2 manifests may reach 64 KiB; Manifest::parse enforces the 16 KiB
        // limit for 0.1 after the file has been read and decoded.
        let raw = storage::read(&self.path(directory), manifest::MAX_READ)
            .map_err(|_| "Не удалось прочитать файл плагина")?;
        if digest(&raw) != self.digest {
            return Err(CHANGED.into());
        }
        let m = Manifest::parse(&raw)?;
        if self.id != m.id
            || self.name != m.name
            || self.version != m.version
            || self.permissions != m.permissions
        {
            return Err(CHANGED.into());
        }
        self.loaded = Some(m);
        self.error = None;
        Ok(())
    }

    fn active(&self) -> Option<&Manifest> {
        self.loaded.as_ref().filter(|_| self.authorized())
    }

    fn view(&self, tab_count: usize) -> PluginView {
        let active = self.active();
        PluginView {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            permissions: self.permissions.clone(),
            enabled: self.consent.is_some(),
            loaded: active.is_some(),
            buttons: active.map(|m| m.buttons(tab_count)).unwrap_or_default(),
            error: self.error.clone(),
        }
    }
}

pub struct Registry {
    #[cfg(feature = "adblock")]
    pub adblock: adblock::Plugin,
    #[cfg(feature = "network-monitor")]
    pub network: Option<network::Monitor>,
    directory: PathBuf,
    entries: Vec<Entry>,
    invalid_index: bool,
}

impl Registry {
    pub fn open(root: &Path) -> Self {
        Self::open_with_loading(root, true)
    }

    pub fn open_with_loading(root: &Path, load: bool) -> Self {
        let directory = root.join("plugins");
        let catalog = storage::catalog(&directory);
        let invalid_index = catalog.is_err();
        if invalid_index {
            eprintln!("{BAD_INDEX}");
        }
        let mut entries = catalog.unwrap_or_default();
        for entry in &mut entries {
            // Do not even stat the manifest of a disabled plugin.
            if load
                && entry.consent.is_some()
                && let Err(error) = entry.load(&directory)
            {
                entry.error = Some(error);
            }
        }
        Self {
            #[cfg(feature = "adblock")]
            adblock: adblock::Plugin::open(root),
            #[cfg(feature = "network-monitor")]
            network: None,
            directory,
            entries,
            invalid_index,
        }
    }

    pub fn network_enabled(&self) -> Option<bool> {
        #[cfg(feature = "network-monitor")]
        return Some(self.network.is_some());
        #[cfg(not(feature = "network-monitor"))]
        None
    }

    pub fn views(&self, tab_count: usize) -> Vec<PluginView> {
        self.entries.iter().map(|p| p.view(tab_count)).collect()
    }

    /// Declarative page CSS from loaded, authorised plugins only. Disabled,
    /// unloaded, unauthorised or broken entries contribute nothing, and their
    /// manifest files are never read here.
    pub fn page_css(&self) -> page_css::Snapshot {
        let mut snapshot = page_css::Snapshot::default();
        for entry in &self.entries {
            if let Some(manifest) = entry.active() {
                snapshot.extend(manifest.page_css());
            }
        }
        snapshot
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn has_page_css(&self) -> bool {
        self.entries
            .iter()
            .filter_map(Entry::active)
            .any(|manifest| !manifest.page_css().is_empty())
    }

    pub fn enable_reviewed(
        &mut self,
        id: String,
        grants: Vec<String>,
        sha256: &str,
        tab_count: usize,
    ) -> Result<Option<String>, String> {
        let entry = &self.entries[self.position(&id)?];
        if entry.digest != sha256 {
            return Err(CHANGED.into());
        }
        self.apply(PluginRequest::Enable { id, grants }, tab_count)
    }

    pub fn manifest_info(&self, id: &str) -> Result<serde_json::Value, String> {
        let entry = &self.entries[self.position(id)?];
        let raw = storage::read(&entry.path(&self.directory), manifest::MAX_READ)
            .map_err(|_| "Не удалось прочитать файл плагина")?;
        if digest(&raw) != entry.digest {
            return Err(CHANGED.into());
        }
        validate_manifest(&raw)
    }

    fn position(&self, id: &str) -> Result<usize, String> {
        self.entries
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| "Плагин не установлен".into())
    }

    pub fn apply(
        &mut self,
        request: PluginRequest,
        tab_count: usize,
    ) -> Result<Option<String>, String> {
        use PluginRequest::*;
        if self.invalid_index {
            return Err(BAD_INDEX.into());
        }
        // Never decode effects from IPC. Only a loaded, approved manifest can
        // select an action, and invocation never causes a lazy load.
        let request = match request {
            Invoke { id, command } => {
                let plugin = self.entries[self.position(&id)?].active().ok_or(INACTIVE)?;
                return plugin.invoke(&command, tab_count).map(Some);
            }
            Unload { id } => {
                let i = self.position(&id)?;
                self.entries[i].loaded = None;
                return Ok(None);
            }
            other => other,
        };

        storage::prepare(&self.directory)?;
        // The atomic index replacement is the commit point. Keep live state
        // untouched on failure. Unreferenced files are never discovered.
        let mut next = self.entries.clone();
        let mut removed = None;
        let mut installed = None;
        match request {
            Install { manifest } => {
                if next.len() >= MAX_PLUGINS {
                    return Err("Можно установить до 16 плагинов".into());
                }
                let entry = Entry::install(&manifest)?;
                if self.position(&entry.id).is_ok() {
                    return Err("Плагин с таким идентификатором уже установлен".into());
                }
                let path = entry.path(&self.directory);
                storage::write(&path, manifest.as_bytes())?;
                installed = Some(path);
                next.push(entry);
            }
            Enable { id, grants } => {
                let entry = &mut next[self.position(&id)?];
                entry.consent = Some(Consent {
                    digest: entry.digest.clone(),
                    grants,
                });
                entry.load(&self.directory)?;
            }
            Disable { id } => {
                let entry = &mut next[self.position(&id)?];
                entry.consent = None;
                entry.loaded = None;
                entry.error = None;
            }
            Remove { id } => {
                removed = Some(next.remove(self.position(&id)?).path(&self.directory));
            }
            Unload { .. } | Invoke { .. } => unreachable!(),
        }
        if let Err(error) = storage::commit(&self.directory, &next) {
            if let Some(path) = installed {
                storage::discard(&path);
            }
            return Err(error);
        }
        self.entries = next;
        if let Some(path) = removed {
            storage::discard(&path);
        }
        Ok(None)
    }
}
