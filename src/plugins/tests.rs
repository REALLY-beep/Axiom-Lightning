use super::{PluginRequest as Request, Registry, manifest::Manifest};
use serde_json::{Value, json};
use std::fs;
use tempfile::TempDir;

const EXAMPLE: &str = include_str!("../../sdk/tab-counter.json");
const FILE: &str = "plugins/plugin-tab-counter.json";
const INDEX: &str = "plugins/index.json";

fn counter() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn install() -> Request {
    Request::Install {
        manifest: EXAMPLE.into(),
    }
}

fn enable() -> Request {
    Request::Enable {
        id: "tab-counter".into(),
        grants: vec![
            "tabs.count".into(),
            "ui.toolbar".into(),
            "ui.badge".into(),
            "ui.toast".into(),
        ],
    }
}

fn invoke() -> Request {
    Request::Invoke {
        id: "tab-counter".into(),
        command: "show-count".into(),
    }
}

fn installed() -> (TempDir, Registry) {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::open(dir.path());
    assert!(registry.views(0).is_empty());
    registry.apply(install(), 1).unwrap();
    (dir, registry)
}

#[test]
fn counter_follows_each_window_and_obeys_lifecycle() {
    let (dir, mut registry) = installed();
    let view = &registry.views(1)[0];
    assert!(!view.enabled && !view.loaded && view.buttons.is_empty());
    assert!(registry.apply(invoke(), 1).is_err());
    assert!(registry.apply(install(), 1).is_err());
    registry.apply(enable(), 1).unwrap();
    for count in [2, 7, 1] {
        let view = &registry.views(count)[0];
        assert!(view.enabled && view.loaded && view.error.is_none());
        assert_eq!(view.buttons[0].badge, Some(count.to_string()));
        assert_eq!(
            registry.apply(invoke(), count).unwrap(),
            Some(format!("Вкладок в этом окне — {count}"))
        );
    }
    registry
        .apply(
            Request::Unload {
                id: "tab-counter".into(),
            },
            1,
        )
        .unwrap();
    let view = &registry.views(1)[0];
    assert!(view.enabled && !view.loaded && view.buttons.is_empty());
    assert!(registry.apply(invoke(), 1).is_err());
    registry.apply(enable(), 1).unwrap();
    registry
        .apply(
            Request::Unload {
                id: "tab-counter".into(),
            },
            1,
        )
        .unwrap();
    let mut registry = Registry::open(dir.path());
    assert!(registry.views(1)[0].loaded);
    registry
        .apply(
            Request::Disable {
                id: "tab-counter".into(),
            },
            1,
        )
        .unwrap();
    assert!(registry.apply(invoke(), 1).is_err());
    let mut registry = Registry::open(dir.path());
    assert!(!registry.views(1)[0].enabled);
    registry
        .apply(
            Request::Remove {
                id: "tab-counter".into(),
            },
            1,
        )
        .unwrap();
    assert!(registry.views(1).is_empty());
    assert!(!dir.path().join(FILE).exists());
    assert!(Registry::open(dir.path()).views(1).is_empty());
}

#[test]
fn disabled_metadata_survives_an_absent_manifest() {
    let (dir, _) = installed();
    fs::remove_file(dir.path().join(FILE)).unwrap();
    let mut registry = Registry::open(dir.path());
    let view = &registry.views(1)[0];
    assert_eq!(view.name, "Счётчик вкладок");
    assert!(view.error.is_none());
    assert!(registry.apply(enable(), 1).is_err());
    assert!(!registry.views(1)[0].enabled);
}

#[test]
fn changes_before_or_after_consent_require_reinstallation() {
    let (dir, mut registry) = installed();
    let path = dir.path().join(FILE);
    let altered = EXAMPLE.replace("Вкладок в этом окне", "Иной текст");
    fs::write(&path, &altered).unwrap();
    assert!(registry.apply(enable(), 1).is_err());
    fs::write(&path, EXAMPLE).unwrap();
    registry.apply(enable(), 1).unwrap();
    fs::write(&path, &altered).unwrap();
    // The running snapshot is immutable. Restart rejects the changed file.
    assert_eq!(
        registry.apply(invoke(), 3).unwrap().as_deref(),
        Some("Вкладок в этом окне — 3")
    );
    let mut registry = Registry::open(dir.path());
    let view = &registry.views(3)[0];
    assert!(!view.loaded && view.error.is_some() && view.buttons.is_empty());
    assert!(registry.apply(invoke(), 3).is_err());
    assert!(registry.apply(enable(), 3).is_err());
}

#[test]
fn grants_must_be_exact_and_still_valid() {
    let (dir, mut registry) = installed();
    for grants in [
        json!([]),
        json!(["ui.toolbar", "ui.toast", "ui.badge"]),
        json!(["ui.toolbar", "ui.toast", "ui.badge", "ui.badge"]),
        json!([
            "ui.toolbar",
            "ui.toast",
            "ui.badge",
            "tabs.count",
            "tabs.url"
        ]),
    ] {
        let request =
            serde_json::from_value(json!({"action":"enable","id":"tab-counter","grants":grants}))
                .unwrap();
        assert!(registry.apply(request, 1).is_err());
        assert!(!registry.views(1)[0].enabled);
    }
    registry.apply(enable(), 1).unwrap();
    let index = dir.path().join(INDEX);
    let mut records: Value = serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
    records[0]["consent"]["grants"] = json!([]);
    fs::write(index, records.to_string()).unwrap();
    let mut registry = Registry::open(dir.path());
    assert!(registry.views(1)[0].error.is_some());
    assert!(registry.apply(invoke(), 1).is_err());
}

#[test]
fn closed_vocabulary_and_limits() {
    for (pointer, invalid) in [
        ("/api_version", json!("0.2")),
        ("/id", json!("../secrets")),
        ("/id", json!("c:\\foo")),
        ("/id", json!("a".repeat(49))),
        ("/name", json!("\u{202e}spoof")),
        ("/version", json!("1")),
        ("/permissions/0", json!("filesystem")),
        ("/permissions/2", json!("tabs.count")),
        ("/commands/0/action", json!("navigate")),
        ("/commands/0/text", json!("x".repeat(161))),
        ("/events/0/event", json!("tabs.url_changed")),
        ("/events/0/action", json!("invoke")),
        ("/events/0/command", json!("unknown")),
        ("/ui/toolbar/0/command", json!("another:show-count")),
        ("/ui/toolbar/0/label", json!("")),
    ] {
        let mut plugin = counter();
        *plugin.pointer_mut(pointer).unwrap() = invalid;
        assert!(Manifest::parse(&plugin.to_string()).is_err(), "{pointer}");
    }
    let mut plugin = counter();
    plugin["commands"][0]["script"] = json!("side effect");
    assert!(Manifest::parse(&plugin.to_string()).is_err());
    assert!(Manifest::parse(&format!("{EXAMPLE}{}", " ".repeat(16 * 1024))).is_err());
    for invalid in [
        json!({"action":"install", "path":"config.json"}),
        json!({"action":"invoke", "id":"tab-counter", "command":"show-count", "tab_count":999}),
        json!({"action":"enable", "id":"tab-counter"}),
        json!({"action":"open_file"}),
    ] {
        assert!(serde_json::from_value::<Request>(invalid).is_err());
    }
}

#[test]
fn json_shape_must_match_the_public_schema() {
    let sample = counter();
    let mut alternate = sample.clone();
    alternate["commands"][0]["action"] = json!({"toast_count":null});
    let mut tuple = sample.clone();
    tuple["ui"]["toolbar"][0] = json!(["show-count", "Вкладки"]);
    let mut array = sample.clone();
    array["events"][0] = json!(["tabs.count_changed", "set_badge", "show-count"]);
    for invalid in [alternate, tuple, array] {
        assert!(Manifest::parse(&invalid.to_string()).is_err(), "{invalid}");
    }
}

#[test]
fn a_plain_toast_needs_no_count_and_has_no_badge() {
    let mut plugin = counter();
    plugin["events"] = json!([]);
    plugin["commands"][0]["action"] = json!("toast");
    plugin["commands"][0]["text"] = json!("Готово");
    assert!(Manifest::parse(&plugin.to_string()).is_err());
    plugin["permissions"] = json!(["ui.toolbar", "ui.toast"]);
    let m = Manifest::parse(&plugin.to_string()).unwrap();
    assert!(m.buttons(42)[0].badge.is_none());
    assert_eq!(m.invoke("show-count", 42).unwrap(), "Готово");
    assert!(m.invoke("other", 42).is_err());
}

#[test]
fn index_failure_never_commits_live_state() {
    let (dir, mut registry) = installed();
    let index = dir.path().join(INDEX);
    fs::remove_file(&index).unwrap();
    fs::create_dir(&index).unwrap();
    assert!(registry.apply(enable(), 1).is_err());
    assert!(!registry.views(1)[0].enabled);
    assert!(
        registry
            .apply(
                Request::Remove {
                    id: "tab-counter".into()
                },
                1
            )
            .is_err()
    );
    assert!(dir.path().join(FILE).is_file());
    assert_eq!(registry.views(1).len(), 1);
}

#[test]
fn corrupt_catalog_is_preserved_and_never_trusted_for_paths() {
    let (dir, _) = installed();
    let path = dir.path().join(INDEX);
    let unsafe_index = fs::read_to_string(&path)
        .unwrap()
        .replace("tab-counter", "../profile");
    fs::write(&path, &unsafe_index).unwrap();
    let mut registry = Registry::open(dir.path());
    assert!(registry.views(1).is_empty());
    assert!(registry.apply(install(), 1).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), unsafe_index);
}

#[test]
fn toolbar_uses_only_built_in_icons() {
    let mut plugin = counter();
    let button = &mut plugin["ui"]["toolbar"][0];
    button.as_object_mut().unwrap().remove("icon");
    assert_eq!(
        Manifest::parse(&plugin.to_string()).unwrap().buttons(1)[0].icon,
        "plugin"
    );
    for name in [
        "plugin", "tabs", "timer", "note", "spark", "chart", "bookmark", "focus",
    ] {
        plugin["ui"]["toolbar"][0]["icon"] = json!(name);
        assert_eq!(
            Manifest::parse(&plugin.to_string()).unwrap().buttons(1)[0].icon,
            name
        );
    }
    for bad in [
        json!("https://example.org/icon.png"),
        json!(""),
        json!("<svg/>"),
        json!(null),
        json!({"timer":null}),
    ] {
        plugin["ui"]["toolbar"][0]["icon"] = bad;
        assert!(Manifest::parse(&plugin.to_string()).is_err());
    }
}
