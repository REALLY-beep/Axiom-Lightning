use super::{PluginRequest as Request, Registry, manifest::Manifest, page_css};
use serde_json::{Value, json};
use std::fs;
use tempfile::TempDir;
use url::Url;

const EXAMPLE: &str = include_str!("../../sdk/tab-counter.json");
const FILE: &str = "plugins/plugin-tab-counter.json";
const INDEX: &str = "plugins/index.json";
const SHORTS: &str = include_str!("../../sdk/examples/hide-youtube-shorts.json");
const SHORTS_ID: &str = "hide-youtube-shorts";
const WATCH: &str = include_str!("../../sdk/examples/watch-takeover.json");
const WATCH_ID: &str = "watch-takeover";

#[test]
fn invalid_metadata_never_enters_catalog() {
    for raw in [EXAMPLE, SHORTS] {
        for (key, value) in [
            ("id", json!("Bad ID")),
            ("name", json!("\n")),
            ("version", json!("bad")),
        ] {
            let mut manifest: Value = serde_json::from_str(raw).unwrap();
            manifest[key] = value;
            let raw = manifest.to_string();
            assert!(Manifest::parse(&raw).is_err(), "{key}");
            let dir = TempDir::new().unwrap();
            let mut registry = Registry::open(dir.path());
            assert!(
                registry
                    .apply(Request::Install { manifest: raw }, 0)
                    .is_err()
            );
            assert!(Registry::open(dir.path()).views(0).is_empty());
        }
    }
}

#[test]
fn validation_reports_normalized_scope() {
    let mut manifest: Value = serde_json::from_str(SHORTS).unwrap();
    manifest["page"]["css"][0]["domains"] = json!(["*.YouTube.COM"]);
    let info = super::validate_manifest(&manifest.to_string()).unwrap();
    assert_eq!(info["api_version"], "0.2");
    assert_eq!(info["scopes"][0]["domains"], json!(["youtube.com"]));
    assert_eq!(info["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn reviewed_enable_rejects_stale_or_modified_manifest_and_preserves_disabled_state() {
    let dir = TempDir::new().unwrap();
    let mut registry = Registry::open(dir.path());
    registry
        .apply(
            Request::Install {
                manifest: SHORTS.into(),
            },
            0,
        )
        .unwrap();
    let info = registry.manifest_info(SHORTS_ID).unwrap();
    let digest = info["sha256"].as_str().unwrap();
    let grants = || vec!["page.css".to_owned()];
    assert_eq!(info["scopes"][0]["domains"], json!(["youtube.com"]));
    assert!(
        registry
            .enable_reviewed(SHORTS_ID.into(), grants(), &"0".repeat(64), 0)
            .is_err()
    );
    assert!(!registry.views(0)[0].enabled);
    fs::write(
        dir.path().join("plugins/plugin-hide-youtube-shorts.json"),
        b"{}",
    )
    .unwrap();
    assert!(registry.manifest_info(SHORTS_ID).is_err());
    assert!(
        registry
            .enable_reviewed(SHORTS_ID.into(), grants(), digest, 0)
            .is_err()
    );
    let reopened = Registry::open(dir.path());
    assert!(!reopened.views(0)[0].enabled);
    assert!(reopened.page_css().is_empty());
}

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
        ("/api_version", json!("0.3")),
        ("/api_version", json!("1.0")),
        ("/api_version", json!(0.2)),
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

fn page_only(id: &str, domains: Value, paths: Option<Value>, css: &str) -> Value {
    let mut rule = json!({"domains": domains, "css": css});
    if let Some(paths) = paths {
        rule["paths"] = paths;
    }
    json!({
        "api_version": "0.2",
        "id": id,
        "name": "Page style",
        "version": "1.0.0",
        "permissions": ["page.css"],
        "page": {"css": [rule]}
    })
}

fn parse_page(value: &Value) -> Result<Manifest, String> {
    Manifest::parse(&value.to_string())
}

fn page_snapshot(value: &Value) -> page_css::Snapshot {
    let manifest = parse_page(value).unwrap();
    let mut snapshot = page_css::Snapshot::default();
    snapshot.extend(manifest.page_css());
    snapshot
}

fn css_ok(css: &str) -> bool {
    parse_page(&page_only("css-check", json!(["example.org"]), None, css)).is_ok()
}

#[test]
fn api_02_examples_css_only_and_01_compatibility() {
    let shorts = Manifest::parse(SHORTS).unwrap();
    assert_eq!(shorts.id, SHORTS_ID);
    assert_eq!(shorts.permissions, vec!["page.css"]);
    assert_eq!(shorts.page_css().len(), 2);
    assert!(shorts.buttons(5).is_empty());

    let watch = Manifest::parse(WATCH).unwrap();
    assert_eq!(watch.id, WATCH_ID);
    assert_eq!(watch.page_css().len(), 1);
    assert_eq!(watch.page_css()[0].paths, vec!["/watch"]);
    assert!(watch.page_css()[0].css.contains("data:image/svg+xml"));
    assert!(watch.buttons(1).is_empty());

    // 0.2 does not require commands, events, ui or empty collections.
    let minimal = parse_page(&page_only(
        "css-only",
        json!(["example.org"]),
        None,
        "body{color:red}",
    ))
    .unwrap();
    assert!(minimal.buttons(3).is_empty());
    assert!(minimal.invoke("anything", 3).is_err());
    assert_eq!(minimal.page_css().len(), 1);

    // An explicit empty toolbar and commands list is also valid when no UI permissions are requested.
    let mut explicit_empty = page_only(
        "empty-lists",
        json!(["example.org"]),
        None,
        "body{color:red}",
    );
    explicit_empty["commands"] = json!([]);
    explicit_empty["events"] = json!([]);
    explicit_empty["ui"] = json!({"toolbar": []});
    assert!(parse_page(&explicit_empty).is_ok());

    // API 0.1 content relabelled 0.2 remains valid; a pure 0.1 plugin is untouched.
    let mut relabelled = counter();
    relabelled["api_version"] = json!("0.2");
    let upgraded = parse_page(&relabelled).unwrap();
    assert_eq!(upgraded.buttons(4)[0].badge.as_deref(), Some("4"));
    assert_eq!(
        upgraded.invoke("show-count", 4).unwrap(),
        "Вкладок в этом окне — 4"
    );
    assert!(upgraded.page_css().is_empty());
    let original = Manifest::parse(EXAMPLE).unwrap();
    assert_eq!(
        original.invoke("show-count", 2).unwrap(),
        "Вкладок в этом окне — 2"
    );

    // 0.2 keeps toolbar commands and may combine them with page.css.
    let mut combined = relabelled.clone();
    combined["permissions"] = json!([
        "ui.toolbar",
        "ui.toast",
        "ui.badge",
        "tabs.count",
        "page.css"
    ]);
    combined["page"] = json!({"css": [{"domains": ["example.org"], "css": ".x{display:none}"}]});
    let both = parse_page(&combined).unwrap();
    assert_eq!(both.buttons(9)[0].badge.as_deref(), Some("9"));
    assert_eq!(both.page_css().len(), 1);

    let mut css_and_toast = page_only(
        "css-and-toast",
        json!(["example.org"]),
        None,
        ".x{color:red}",
    );
    css_and_toast["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
    css_and_toast["commands"] = json!([{"id": "ping", "action": "toast", "text": "Готово"}]);
    css_and_toast["ui"] =
        json!({"toolbar": [{"command": "ping", "label": "Пинг", "icon": "note"}]});
    let both = parse_page(&css_and_toast).unwrap();
    assert_eq!(both.buttons(1).len(), 1);
    assert_eq!(both.invoke("ping", 1).unwrap(), "Готово");
    assert_eq!(both.page_css().len(), 1);

    // 0.2 UI-only plugin with the old four permissions still works without page.
    let mut ui_only = relabelled.clone();
    ui_only["permissions"] = json!(["ui.toolbar", "ui.toast", "ui.badge", "tabs.count"]);
    assert!(parse_page(&ui_only).is_ok());
}

#[test]
fn api_02_permission_consistency_and_closed_schema() {
    let base = page_only("page-only", json!(["example.org"]), None, ".x{color:red}");
    assert!(parse_page(&base).is_ok());

    for permissions in [
        json!([]),
        json!(["page.css", "page.css"]),
        json!(["page.css", "ui.toolbar"]),
        json!(["page.css", "ui.badge"]),
        json!(["page.css", "tabs.count"]),
        json!(["page.css", "filesystem"]),
        json!(["page.css", "ui.toolbar", "ui.toast", "ui.badge"]),
        json!([
            "page.css",
            "ui.toolbar",
            "ui.toast",
            "tabs.count",
            "ui.badge"
        ]),
    ] {
        let mut plugin = base.clone();
        plugin["permissions"] = permissions.clone();
        assert!(parse_page(&plugin).is_err(), "{permissions}");
    }
    // Those combinations become valid as soon as the matching UI declarations exist.
    let mut plugin = base.clone();
    plugin["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
    plugin["commands"] = json!([{"id": "ping", "action": "toast", "text": "Готово"}]);
    plugin["ui"] = json!({"toolbar": [{"command": "ping", "label": "Пинг"}]});
    assert!(parse_page(&plugin).is_ok());
    plugin["ui"] = json!({"toolbar": []});
    assert!(parse_page(&plugin).is_err());

    let mut plugin = base.clone();
    plugin["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
    assert!(parse_page(&plugin).is_err());

    let mut plugin = base.clone();
    plugin.as_object_mut().unwrap().remove("page");
    assert!(parse_page(&plugin).is_err()); // page.css permission without rules

    let mut plugin = base.clone();
    plugin["page"]["css"] = json!([]);
    assert!(parse_page(&plugin).is_err()); // page object must contain rules

    let mut plugin = base.clone();
    plugin.as_object_mut().unwrap().remove("permissions");
    assert!(parse_page(&plugin).is_err());

    // Unknown fields anywhere are rejected.
    for (pointer, value) in [
        ("/script", json!("alert(1)")),
        ("/js", json!("x.js")),
        ("/page/js", json!("x.js")),
        ("/page/css/0/style", json!(".x{}")),
        ("/page/css/0/url", json!("https://example.org")),
        ("/page/css/0/selector", json!("body")),
    ] {
        let mut plugin = base.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        if pointer.starts_with("/page/css/0/") {
            plugin["page"]["css"][0]
                .as_object_mut()
                .unwrap()
                .insert(key.into(), value);
        } else {
            let target = plugin.pointer_mut(parent).unwrap();
            target.as_object_mut().unwrap().insert(key.into(), value);
        }
        assert!(parse_page(&plugin).is_err(), "{pointer}");
    }

    // Missing or mistyped rule fields.
    let mut plugin = base.clone();
    plugin["page"]["css"][0]
        .as_object_mut()
        .unwrap()
        .remove("domains");
    assert!(parse_page(&plugin).is_err());
    let mut plugin = base.clone();
    plugin["page"]["css"][0]
        .as_object_mut()
        .unwrap()
        .remove("css");
    assert!(parse_page(&plugin).is_err());
    for (field, bad) in [
        ("domains", json!("example.org")),
        ("domains", json!([1])),
        ("domains", json!(null)),
        ("paths", json!("/watch")),
        ("paths", json!([1])),
        ("paths", json!(null)),
        ("css", json!(1)),
        ("css", json!(null)),
        ("domains", json!({"a": "example.org"})),
    ] {
        let mut plugin = base.clone();
        plugin["page"]["css"][0][field] = bad;
        assert!(parse_page(&plugin).is_err(), "{field}");
    }

    // Serde's tuple/unit-enum/null shortcuts are not part of the public schema.
    for invalid in [
        {
            let mut p = base.clone();
            p["page"] = json!(null);
            p
        },
        {
            let mut p = base.clone();
            p["page"]["css"][0] = json!([["example.org"], [], ".x{color:red}"]);
            p
        },
        {
            let mut p = base.clone();
            p["page"] = json!([{"domains": ["example.org"], "css": ".x{}"}]);
            p
        },
        {
            let mut p = base.clone();
            p["page"] = json!({"css": {}});
            p
        },
        {
            let mut p = base.clone();
            p["page"] = json!({"css": [{"domains": ["example.org"], "css": ".x{}"}], "js": ""});
            p
        },
        {
            let mut p = base.clone();
            p["ui"] = json!([]);
            p
        },
        {
            let mut p = base.clone();
            p["ui"] = json!({"toolbar": [["ping", "Пинг"]]});
            p
        },
        {
            let mut p = base.clone();
            p["events"] = json!(null);
            p
        },
        {
            let mut p = base.clone();
            p["commands"] = json!([["ping", "toast", "Готово"]]);
            p["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
            p["ui"] = json!({"toolbar": [{"command": "ping", "label": "Пинг"}]});
            p
        },
        {
            let mut p = base.clone();
            p["commands"] = json!([{"id": "ping", "action": {"toast": null}, "text": "Готово"}]);
            p["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
            p["ui"] = json!({"toolbar": [{"command": "ping", "label": "Пинг"}]});
            p
        },
        {
            let mut p = base.clone();
            p["api_version"] = json!(0.2);
            p
        },
    ] {
        assert!(parse_page(&invalid).is_err(), "{invalid}");
    }

    // Duplicate keys are rejected by serde even though JSON parsers usually collapse them.
    let duplicate = r#"{"api_version":"0.2","id":"one","id":"two","name":"Page style","version":"1.0.0","permissions":["page.css"],"page":{"css":[{"domains":["example.org"],"css":".x{color:red}"}]}}"#;
    assert!(Manifest::parse(duplicate).is_err());

    // API 0.1 stays closed: no page object, no page.css permission, required fields intact.
    let mut old = counter();
    old["page"] = json!({"css": [{"domains": ["example.org"], "css": ".x{color:red}"}]});
    assert!(parse_page(&old).is_err());
    let mut old = counter();
    old["page"] = json!(null);
    assert!(parse_page(&old).is_err());
    let mut old = counter();
    old["permissions"] = json!([
        "ui.toolbar",
        "ui.toast",
        "ui.badge",
        "tabs.count",
        "page.css"
    ]);
    assert!(parse_page(&old).is_err());
    let mut old = counter();
    old["permissions"] = json!(["ui.toolbar", "ui.toast", "page.css"]);
    assert!(parse_page(&old).is_err());
    for field in ["commands", "ui"] {
        let mut old = counter();
        old.as_object_mut().unwrap().remove(field);
        assert!(parse_page(&old).is_err(), "{field}");
    }
    let mut old = counter();
    old["commands"] = json!([]);
    assert!(parse_page(&old).is_err());
}

#[test]
fn api_02_domain_path_and_size_limits() {
    let domains = |list: Vec<String>| -> Value { json!(list) };
    for (input, normalized) in [
        ("youtube.com", "youtube.com"),
        ("YouTube.COM", "youtube.com"),
        ("*.YouTube.com", "youtube.com"),
        ("*.example.org", "example.org"),
        ("www.youtube.com", "www.youtube.com"),
        ("localhost", "localhost"),
        ("xn--e1afmkfd.xn--p1ai", "xn--e1afmkfd.xn--p1ai"),
        ("a-b.example.org", "a-b.example.org"),
        (
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.ccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc.ddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.ccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc.ddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        ),
    ] {
        let manifest = parse_page(&page_only("domain-ok", json!([input]), None, ".x{}")).unwrap();
        assert_eq!(manifest.page_css()[0].domains, vec![normalized], "{input}");
    }
    let long_label = format!("{}.com", "a".repeat(64));
    let too_long = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(62)
    );
    assert_eq!(too_long.len(), 254);
    for bad in [
        "",
        " ",
        " youtube.com",
        "youtube.com ",
        "https://youtube.com",
        "youtube.com/watch",
        "youtube.com:443",
        "youtube.com.",
        "*.example.com.",
        "*.",
        "*",
        "**",
        "*.*.example.com",
        "a.*.example.com",
        "-a.com",
        "a-.com",
        "a..b",
        ".example.com",
        "a b.com",
        "пример.рф",
        "user@example.com",
        "example.com?x",
        "example.com#x",
        long_label.as_str(),
        too_long.as_str(),
    ] {
        assert!(
            parse_page(&page_only("domain-bad", json!([bad]), None, ".x{}")).is_err(),
            "{bad:?}"
        );
    }

    for path in [
        "/",
        "/watch",
        "/watch/",
        "/feed/subscriptions",
        "/a%20b",
        "/~user",
    ] {
        assert!(
            parse_page(&page_only(
                "path-ok",
                json!(["example.org"]),
                Some(json!([path])),
                ".x{}"
            ))
            .is_ok(),
            "{path}"
        );
    }
    let too_long_path = format!("/{}", "a".repeat(256));
    for bad in [
        "",
        "watch",
        " /watch",
        "/watch ",
        "/watch?x=1",
        "/watch#top",
        "/a*b",
        "/a\\b",
        "/путь",
        "/a\tb",
        too_long_path.as_str(),
    ] {
        assert!(
            parse_page(&page_only(
                "path-bad",
                json!(["example.org"]),
                Some(json!([bad])),
                ".x{}"
            ))
            .is_err(),
            "{bad:?}"
        );
    }

    // Count limits: 1..=16 rules, 1..=16 domains, 0..=16 paths.
    let rule = json!({"domains": ["example.org"], "css": ".x{}"});
    let mut sixteen = base_rules(&rule, 16);
    let mut plugin = page_only("rules", json!(["example.org"]), None, ".x{}");
    plugin["page"]["css"] = json!(sixteen.clone());
    assert!(parse_page(&plugin).is_ok());
    sixteen.push(rule.clone());
    plugin["page"]["css"] = json!(sixteen);
    assert!(parse_page(&plugin).is_err());

    let names = |count: usize| -> Value {
        domains((0..count).map(|i| format!("d{i}.example.org")).collect())
    };
    let mut plugin = page_only("domains", names(16), None, ".x{}");
    assert!(parse_page(&plugin).is_ok());
    plugin["page"]["css"][0]["domains"] = names(17);
    assert!(parse_page(&plugin).is_err());
    plugin["page"]["css"][0]["domains"] = json!([]);
    assert!(parse_page(&plugin).is_err());

    let paths =
        |count: usize| -> Value { json!((0..count).map(|i| format!("/p{i}")).collect::<Vec<_>>()) };
    let mut plugin = page_only("paths", json!(["example.org"]), Some(paths(16)), ".x{}");
    assert!(parse_page(&plugin).is_ok());
    plugin["page"]["css"][0]["paths"] = paths(17);
    assert!(parse_page(&plugin).is_err());

    // CSS byte limit: exactly 32 KiB passes, one extra byte fails.
    let css_limit = format!("{}{}", "a{color:red}".repeat(2730), " ".repeat(8));
    assert_eq!(css_limit.len(), 32 * 1024);
    let ok = parse_page(&page_only(
        "css-size",
        json!(["example.org"]),
        None,
        &css_limit,
    ))
    .unwrap();
    assert_eq!(ok.page_css()[0].css.len(), 32 * 1024);
    let over = format!("{css_limit} ");
    assert!(parse_page(&page_only("css-size", json!(["example.org"]), None, &over)).is_err());

    // Manifest byte limits: 16 KiB for 0.1, 64 KiB for 0.2.
    let old_limit = format!("{EXAMPLE}{}", " ".repeat(16 * 1024 - EXAMPLE.len()));
    assert_eq!(old_limit.len(), 16 * 1024);
    assert!(Manifest::parse(&old_limit).is_ok());
    assert!(Manifest::parse(&format!("{old_limit} ")).is_err());

    let large_css = "a{color:red}".repeat(1600);
    let large = page_only("large", json!(["example.org"]), None, &large_css).to_string();
    assert!(large.len() > 16 * 1024 && large.len() < 64 * 1024);
    assert!(Manifest::parse(&large).is_ok());
    let limit_02 = format!("{large}{}", " ".repeat(64 * 1024 - large.len()));
    assert_eq!(limit_02.len(), 64 * 1024);
    assert!(Manifest::parse(&limit_02).is_ok());
    assert!(Manifest::parse(&format!("{limit_02} ")).is_err());
    assert!(Manifest::parse(&format!("{large}{}", " ".repeat(64 * 1024))).is_err());
}

fn base_rules(rule: &Value, count: usize) -> Vec<Value> {
    (0..count)
        .map(|i| {
            let mut rule = rule.clone();
            rule["css"] = json!(format!(".r{i}{{display:none}}"));
            rule
        })
        .collect()
}

#[test]
fn api_02_css_policy_blocks_network_and_code() {
    for good in [
        "body { color: red; }",
        "/* @import url(https://evil.example/x.css); */ .a { color: red; }",
        ".a::after { content: \"https://example.org\"; }",
        "background-image: url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E\");",
        "background-image: url(data:image/png;base64,AAAA);",
        "background-image: url( DATA:image/png;base64,AAAA );",
        "background-image: url('data:image/gif;base64,R0lGODlhAQABAAAAACw=');",
        "@font-face { font-family: X; src: local(\"X\"), url(data:font/woff2;base64,AA==); }",
        "@media (min-width: 600px) { .a:has(> a[href^=\"/shorts/\"]) { display: none !important; } }",
        "@supports (display: grid) { .grid { display: grid; } }",
        "yt-tab-shape[tab-title=\"Shorts\"] { display: none !important; }",
        ".x { --accent: #f5b301; color: var(--accent); }",
        "@charset \"utf-8\"; body { margin: 0; }",
    ] {
        assert!(css_ok(good), "should accept: {good}");
    }

    for bad in [
        "@import \"https://evil.example/x.css\";",
        "@import url(data:text/css,body{});",
        "@IMPORT 'theme.css';",
        "@\\69 mport \"theme.css\";",
        "@\\000069mport \"theme.css\";",
        "background: url(https://evil.example/x.png);",
        "background: URL( \"http://evil.example/x.png\" );",
        "background: url(//evil.example/x.png);",
        "background: url(/local.png);",
        "background: url(\"data:image/png;base64,AA==\") url(https://evil.example/x.png);",
        "u\\72 l(https://evil.example/x.png);",
        "\\75\\72\\6c(https://evil.example/x.png);",
        "u/**/rl(https://evil.example/x.png);",
        "background: url(javascript:alert(1));",
        "background: url('java\\73 cript:alert(1)');",
        "color: red; x: javascript:alert(1);",
        "width: expression(alert(1));",
        "width: EXPRESSION(alert(1));",
        "background-image: image-set(\"https://evil.example/x.png\" 1x);",
        "background-image: -webkit-image-set(\"data:image/png;base64,AA==\" 1x);",
        "@font-face { src: url(https://evil.example/f.woff2); }",
        "content: \"</style><script>alert(1)</script>\";",
        "content: \"\\3c /style\\3e\";",
        "content: \"\\\"; background: url(http://evil.example/x)\"",
        "/* comment */ background: url(https://evil.example/x.png);",
        "/* unclosed comment url(https://evil.example) ",
        "content: \"unterminated",
        "content: 'unterminated",
        "body { color: red; }\u{0007}",
        "body { color: red; }\u{0000}",
    ] {
        assert!(!css_ok(bad), "should reject: {bad}");
    }
    for blank in ["", "   \n\t  "] {
        assert!(!css_ok(blank));
    }
}

#[test]
fn host_and_path_matching_rules() {
    for host in [
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "music.youtube.com",
        "a.b.youtube.com",
        "YouTube.COM.",
    ] {
        assert!(page_css::host_matches(host, "youtube.com"), "{host}");
    }
    for host in [
        "notyoutube.com",
        "youtube.com.evil",
        "youtube.co",
        "youtube.computer",
        ".youtube.com.evil",
        "",
    ] {
        assert!(!page_css::host_matches(host, "youtube.com"), "{host}");
    }
    assert!(!page_css::host_matches("youtube.com", "www.youtube.com"));
    assert!(page_css::host_matches("www.youtube.com", "www.youtube.com"));
    assert!(!page_css::host_matches("youtube.com", ""));
    for host in [
        "lightning.localhost",
        "LIGHTNING.LOCALHOST.",
        "sub.lightning.localhost",
    ] {
        assert!(
            !page_css::host_matches(host, "lightning.localhost"),
            "{host}"
        );
        assert!(!page_css::host_matches(host, "localhost"), "{host}");
    }

    for (prefix, path, expected) in [
        ("/watch", "/watch", true),
        ("/watch", "/watch/", true),
        ("/watch", "/watch/abc", true),
        ("/watch", "/watcher", false),
        ("/watch", "/watchlist", false),
        ("/watch", "/watch-other", false),
        ("/watch", "/", false),
        ("/watch", "/Watch", false),
        ("/watch/", "/watch", false),
        ("/watch/", "/watch/", true),
        ("/watch/", "/watch/abc", true),
        ("/watch/", "/watcher", false),
        ("/", "/", true),
        ("/", "/anything/else", true),
        ("/feed/subscriptions", "/feed/subscriptions", true),
        ("/feed/subscriptions", "/feed/subscriptions/videos", true),
        ("/feed/subscriptions", "/feed/subscription", false),
        ("/a b", "/a b", true),
    ] {
        assert_eq!(
            page_css::path_matches(prefix, path),
            expected,
            "{prefix} vs {path}"
        );
    }

    let snapshot = page_snapshot(&page_only(
        "watch-only",
        json!(["*.YouTube.com"]),
        Some(json!(["/watch"])),
        ".watch{color:red}",
    ));
    for good in [
        "https://www.youtube.com:8443/watch?v=1",
        "http://youtube.com/watch",
        "https://youtube.com./watch",
        "https://m.youtube.com/watch/extra",
        "https://YouTube.COM/watch?list=PL1",
    ] {
        assert_eq!(
            snapshot.css_for(&Url::parse(good).unwrap()),
            ".watch{color:red}",
            "{good}"
        );
    }
    for bad in [
        "https://www.youtube.com/watcher",
        "https://www.youtube.com/watchlist",
        "https://www.youtube.com/",
        "https://www.youtube.com/feed/subscriptions",
        "https://notyoutube.com/watch",
        "https://youtube.com.evil/watch",
        "https://example.org/watch",
        "ftp://youtube.com/watch",
        "about:blank",
    ] {
        assert_eq!(snapshot.css_for(&Url::parse(bad).unwrap()), "", "{bad}");
    }
}

#[test]
fn css_assembly_script_shape_and_json_escaping() {
    let first = page_only("first", json!(["example.org"]), None, ".first{color:red}");
    let second = page_only(
        "second",
        json!(["*.example.org"]),
        Some(json!(["/watch", "/feed/"])),
        ".second::after{content:\"Цитата \\\"x\\\" \\\\ y\"}",
    );
    let mut snapshot = page_snapshot(&first);
    let manifest = parse_page(&second).unwrap();
    snapshot.extend(manifest.page_css());
    assert_eq!(snapshot.rules(), 2);

    let feed = Url::parse("https://sub.example.org/feed/videos").unwrap();
    let css_second = &manifest.page_css()[0].css;
    assert_eq!(
        snapshot.css_for(&feed),
        format!(".first{{color:red}}\n{css_second}")
    );
    let other = Url::parse("https://example.org/other").unwrap();
    assert_eq!(snapshot.css_for(&other), ".first{color:red}");
    assert_eq!(
        snapshot.css_for(&Url::parse("https://unrelated.test/feed/").unwrap()),
        ""
    );

    let script = snapshot.script_for(&feed);
    for token in [
        "Symbol.for('lightning.page-css')",
        "window.top !== window",
        "new CSSStyleSheet()",
        "adoptedStyleSheets",
        "CSSStyleSheet",
        "replaceSync",
        "AbortController",
        "'yt-navigate-finish'",
        "'popstate'",
        "'hashchange'",
        "'pageshow'",
        "'pagehide'",
    ] {
        assert!(script.contains(token), "{token}");
    }
    for forbidden in [
        "window.chrome",
        "postMessage",
        "ipc",
        "fetch(",
        "XMLHttpRequest",
        "eval(",
    ] {
        assert!(!script.contains(forbidden), "{forbidden}");
    }
    // serde_json escapes quotes, backslashes, newlines and non-ASCII safely.
    assert!(script.contains(&serde_json::to_string(&css_second).unwrap()));
    assert!(script.contains("\"d\":[\"example.org\"]"));
    assert!(script.contains("\"p\":[\"/watch\",\"/feed/\"]"));

    // A non-matching site gets an empty payload: no rule text reaches the page.
    let foreign = Url::parse("https://unrelated.test/feed/").unwrap();
    let empty = snapshot.script_for(&foreign);
    assert!(empty.ends_with("([])"), "{empty}");
    assert!(!empty.contains(".first"));
    assert!(!empty.contains(".second"));
    assert!(!empty.contains("example.org"));

    // An empty snapshot still clears a previously installed sheet.
    let disabled = page_css::Snapshot::default().script_for(&feed);
    assert!(disabled.ends_with("([])"));
    assert!(disabled.contains("Symbol.for('lightning.page-css')"));
    assert!(!disabled.contains(".first"));

    // A host match with a non-matching path embeds the rule for SPA updates, while
    // the pure URL assembly above applies nothing until /watch is reached.
    let path_only = page_snapshot(&page_only(
        "watch",
        json!(["youtube.com"]),
        Some(json!(["/watch"])),
        ".watch{color:red}",
    ));
    let home = Url::parse("https://www.youtube.com/").unwrap();
    assert_eq!(path_only.css_for(&home), "");
    let script = path_only.script_for(&home);
    assert!(script.contains(".watch{color:red}"));
    assert!(script.contains("\"p\":[\"/watch\"]"));
    let foreign = path_only.script_for(&Url::parse("https://example.org/").unwrap());
    assert!(!foreign.contains(".watch"));
    assert!(foreign.ends_with("([])"));
}

#[test]
fn page_css_registry_install_enable_disable_unload_remove() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::open(dir.path());
    let yt = Url::parse("https://www.youtube.com/shorts/abc").unwrap();
    assert!(!registry.has_page_css());
    assert!(registry.page_css().is_empty());
    assert!(registry.page_css().css_for(&yt).is_empty());

    registry
        .apply(
            Request::Install {
                manifest: SHORTS.into(),
            },
            1,
        )
        .unwrap();
    // Installed but disabled: metadata is listed, rules and files are not loaded.
    assert!(!registry.has_page_css());
    assert!(registry.page_css().css_for(&yt).is_empty());
    let view = &registry.views(1)[0];
    assert_eq!(view.id, SHORTS_ID);
    assert_eq!(view.name, "Скрыть Shorts на YouTube");
    assert_eq!(view.version, "1.0.0");
    assert_eq!(view.permissions, vec!["page.css"]);
    assert!(!view.enabled && !view.loaded && view.error.is_none() && view.buttons.is_empty());
    assert!(
        registry
            .apply(
                Request::Invoke {
                    id: SHORTS_ID.into(),
                    command: "x".into()
                },
                1
            )
            .is_err()
    );

    // Consent must list exactly page.css.
    for grants in [
        json!([]),
        json!(["page.css", "page.css"]),
        json!(["page.css", "ui.toast"]),
        json!(["ui.toolbar", "ui.toast"]),
    ] {
        let request =
            serde_json::from_value(json!({"action": "enable", "id": SHORTS_ID, "grants": grants}))
                .unwrap();
        assert!(registry.apply(request, 1).is_err());
        assert!(!registry.views(1)[0].enabled);
        assert!(!registry.has_page_css());
    }

    let enable = || Request::Enable {
        id: SHORTS_ID.into(),
        grants: vec!["page.css".into()],
    };
    registry.apply(enable(), 1).unwrap();
    let view = &registry.views(1)[0];
    assert!(view.enabled && view.loaded && view.error.is_none() && view.buttons.is_empty());
    assert!(registry.has_page_css());
    let snapshot = registry.page_css();
    let css = snapshot.css_for(&yt);
    assert!(css.contains("ytd-reel-shelf-renderer"));
    assert!(css.contains("ytm-reel-shelf-renderer"));
    assert!(css.contains("grid-shelf-view-model"));
    assert!(css.contains("ytm-shorts-lockup-view-model"));
    assert!(css.contains("ytd-rich-shelf-renderer[is-shorts]"));
    assert!(css.contains("ytd-guide-entry-renderer:has(a[title=\"Shorts\"])"));
    assert!(css.contains("ytd-mini-guide-entry-renderer[aria-label=\"Shorts\"]"));
    assert!(css.contains("yt-tab-shape[tab-title=\"Shorts\"]"));
    assert!(css.contains("tp-yt-paper-tab:has(> .tab-content[title=\"Shorts\"])"));
    assert!(css.contains("ytd-reel-item-renderer"));
    assert!(css.contains("a[href^=\"/shorts/\"]"));
    assert!(css.contains("display: none !important"));
    assert!(
        !snapshot
            .css_for(&Url::parse("https://example.org/").unwrap())
            .contains("ytd-")
    );
    assert!(
        !snapshot
            .css_for(&Url::parse("https://notyoutube.com/").unwrap())
            .contains("ytd-")
    );
    assert!(
        snapshot
            .css_for(&Url::parse("https://m.youtube.com/watch?v=1").unwrap())
            .contains("ytd-")
    );

    let on_youtube = snapshot.script_for(&Url::parse("https://www.youtube.com/").unwrap());
    assert!(on_youtube.contains("Symbol.for('lightning.page-css')"));
    assert!(on_youtube.contains("ytd-reel-shelf-renderer"));
    assert!(!on_youtube.contains("example.org"));
    let elsewhere = snapshot.script_for(&Url::parse("https://example.org/").unwrap());
    assert!(!elsewhere.contains("ytd-"));
    assert!(!elsewhere.contains("youtube.com"));
    assert!(elsewhere.ends_with("([])"));

    // Enabled plugins reload on restart with identical contribution.
    let mut registry = Registry::open(dir.path());
    assert!(registry.has_page_css());
    assert_eq!(registry.page_css(), snapshot);
    assert_eq!(registry.page_css().css_for(&yt), css);

    // Unload hides rules until re-enabled; enable reloads them.
    registry
        .apply(
            Request::Unload {
                id: SHORTS_ID.into(),
            },
            1,
        )
        .unwrap();
    assert!(!registry.has_page_css());
    assert!(registry.page_css().is_empty());
    let view = &registry.views(1)[0];
    assert!(view.enabled && !view.loaded && view.buttons.is_empty());
    let cleared = registry.page_css().script_for(&yt);
    assert!(!cleared.contains("ytd-"));
    assert!(cleared.ends_with("([])"));
    registry.apply(enable(), 1).unwrap();
    assert!(registry.has_page_css());

    // Disable revokes rules and never reads the manifest file again.
    registry
        .apply(
            Request::Disable {
                id: SHORTS_ID.into(),
            },
            1,
        )
        .unwrap();
    assert!(!registry.has_page_css());
    assert!(registry.page_css().is_empty());
    fs::remove_file(dir.path().join("plugins/plugin-hide-youtube-shorts.json")).unwrap();
    let mut registry = Registry::open(dir.path());
    let view = &registry.views(1)[0];
    assert!(!view.enabled && !view.loaded && view.error.is_none());
    assert!(registry.page_css().is_empty());
    assert!(registry.apply(enable(), 1).is_err());
    assert!(!registry.has_page_css());

    // Remove deletes metadata and leaves nothing behind.
    registry
        .apply(
            Request::Remove {
                id: SHORTS_ID.into(),
            },
            1,
        )
        .unwrap();
    assert!(registry.views(1).is_empty());
    assert!(Registry::open(dir.path()).views(1).is_empty());
}

#[test]
fn tampered_or_broken_css_plugins_contribute_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::open(dir.path());
    registry
        .apply(
            Request::Install {
                manifest: WATCH.into(),
            },
            1,
        )
        .unwrap();
    let enable = || Request::Enable {
        id: WATCH_ID.into(),
        grants: vec!["page.css".into()],
    };
    registry.apply(enable(), 1).unwrap();
    let watch = Url::parse("https://www.youtube.com/watch?v=1").unwrap();
    assert!(
        registry
            .page_css()
            .css_for(&watch)
            .contains("Tung Tung Sahur")
    );

    // A changed file fails the digest check on restart and contributes no CSS,
    // even though the catalog still lists the plugin and its permissions.
    let path = dir.path().join("plugins/plugin-watch-takeover.json");
    let altered = WATCH.replace("Tung Tung Sahur", "Подмена");
    fs::write(&path, altered).unwrap();
    let mut registry = Registry::open(dir.path());
    let view = &registry.views(1)[0];
    assert!(view.enabled && !view.loaded && view.error.is_some());
    assert!(registry.page_css().is_empty());
    assert!(!registry.has_page_css());
    let script = registry.page_css().script_for(&watch);
    assert!(!script.contains("Tung Tung Sahur"));
    assert!(script.ends_with("([])"));
    assert!(registry.apply(enable(), 1).is_err());
    assert!(registry.page_css().is_empty());

    // Corrupt index metadata is rejected entirely instead of trusted.
    let index = dir.path().join(INDEX);
    let mut records: Value = serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
    records[0]["permissions"] = json!(["page.css", "ui.toolbar"]);
    fs::write(&index, records.to_string()).unwrap();
    let mut registry = Registry::open(dir.path());
    assert!(registry.views(1).is_empty());
    assert!(registry.page_css().is_empty());
    assert!(registry.apply(enable(), 1).is_err());
}

#[test]
fn page_css_path_scoped_example_and_multiple_plugins_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::open(dir.path());
    // A 0.1 toolbar plugin coexists with 0.2 page CSS plugins.
    registry.apply(install(), 1).unwrap();
    registry.apply(enable(), 1).unwrap();
    assert!(registry.page_css().is_empty());
    assert_eq!(
        registry.apply(invoke(), 3).unwrap().as_deref(),
        Some("Вкладок в этом окне — 3")
    );

    registry
        .apply(
            Request::Install {
                manifest: WATCH.into(),
            },
            1,
        )
        .unwrap();
    let enable_watch = || Request::Enable {
        id: WATCH_ID.into(),
        grants: vec!["page.css".into()],
    };
    registry.apply(enable_watch(), 1).unwrap();
    let css_for =
        |registry: &Registry, url: &str| registry.page_css().css_for(&Url::parse(url).unwrap());
    for matching in [
        "https://youtube.com/watch?v=abc",
        "https://www.youtube.com/watch/extra",
        "https://m.youtube.com:443/watch",
        "https://youtube.com./watch",
    ] {
        let css = css_for(&registry, matching);
        assert!(css.contains("Tung Tung Sahur"), "{matching}");
        assert!(css.contains("data:image/svg+xml"), "{matching}");
    }
    for non_matching in [
        "https://youtube.com/",
        "https://www.youtube.com/watcher",
        "https://www.youtube.com/watchlist",
        "https://www.youtube.com/feed/subscriptions",
        "https://example.org/watch",
        "https://notyoutube.com/watch",
    ] {
        assert_eq!(css_for(&registry, non_matching), "", "{non_matching}");
    }
    // The page script carries host-matching rules so SPA navigation from / to
    // /watch applies them; other hosts receive an empty payload.
    let home_script = registry
        .page_css()
        .script_for(&Url::parse("https://youtube.com/").unwrap());
    assert!(home_script.contains("Tung Tung Sahur"));
    assert!(home_script.contains("\"p\":[\"/watch\"]"));
    let foreign_script = registry
        .page_css()
        .script_for(&Url::parse("https://example.org/").unwrap());
    assert!(!foreign_script.contains("Tung Tung Sahur"));
    assert!(foreign_script.ends_with("([])"));

    // Deterministic concatenation in install order across plugins.
    let zeta = page_only(
        "zeta-style",
        json!(["example.org"]),
        None,
        ".zeta{color:red}",
    );
    let alpha = page_only(
        "alpha-style",
        json!(["example.org"]),
        None,
        ".alpha{color:blue}",
    );
    registry
        .apply(
            Request::Install {
                manifest: zeta.to_string(),
            },
            1,
        )
        .unwrap();
    registry
        .apply(
            Request::Install {
                manifest: alpha.to_string(),
            },
            1,
        )
        .unwrap();
    for id in ["zeta-style", "alpha-style"] {
        registry
            .apply(
                Request::Enable {
                    id: id.into(),
                    grants: vec!["page.css".into()],
                },
                1,
            )
            .unwrap();
    }
    let target = "https://sub.example.org/page";
    assert_eq!(
        css_for(&registry, target),
        ".zeta{color:red}\n.alpha{color:blue}"
    );
    let script = registry.page_css().script_for(&Url::parse(target).unwrap());
    let zeta_at = script.find(".zeta{color:red}").unwrap();
    let alpha_at = script.find(".alpha{color:blue}").unwrap();
    assert!(zeta_at < alpha_at);
    // Other active plugins (the 0.1 counter) contribute no CSS.
    assert_eq!(registry.page_css().rules(), 3);
    assert_eq!(registry.views(1).len(), 4);

    // Restart reproduces the same snapshot and order.
    let snapshot = registry.page_css();
    let reopened = Registry::open(dir.path());
    assert_eq!(reopened.page_css(), snapshot);
    assert_eq!(
        css_for(&reopened, target),
        ".zeta{color:red}\n.alpha{color:blue}"
    );

    // Disabling only zeta leaves alpha and the 0.1 plugin intact.
    registry
        .apply(
            Request::Disable {
                id: "zeta-style".into(),
            },
            1,
        )
        .unwrap();
    assert_eq!(css_for(&registry, target), ".alpha{color:blue}");
    assert_eq!(
        registry.apply(invoke(), 2).unwrap().as_deref(),
        Some("Вкладок в этом окне — 2")
    );
    // Unloading alpha leaves only watch rules; unloading watch empties the snapshot.
    registry
        .apply(
            Request::Unload {
                id: "alpha-style".into(),
            },
            1,
        )
        .unwrap();
    assert!(css_for(&registry, "https://example.org/").is_empty());
    assert!(registry.has_page_css());
    registry
        .apply(
            Request::Remove {
                id: WATCH_ID.into(),
            },
            1,
        )
        .unwrap();
    assert!(!registry.has_page_css());
    assert!(registry.page_css().is_empty());
}

#[test]
fn large_02_manifest_installs_and_reloads_while_size_limits_hold() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = Registry::open(dir.path());
    let large_css = ".a{color:red}\n".repeat(1300);
    assert!(large_css.len() > 16 * 1024 && large_css.len() < 32 * 1024);
    let manifest = page_only("big-style", json!(["big.example"]), None, &large_css).to_string();
    assert!(manifest.len() > 16 * 1024 && manifest.len() < 64 * 1024);
    registry
        .apply(
            Request::Install {
                manifest: manifest.clone(),
            },
            1,
        )
        .unwrap();
    registry
        .apply(
            Request::Enable {
                id: "big-style".into(),
                grants: vec!["page.css".into()],
            },
            1,
        )
        .unwrap();
    let url = Url::parse("https://big.example/home").unwrap();
    assert_eq!(registry.page_css().css_for(&url), large_css);
    // Reloading reads the full 64 KiB-capable manifest, not the 0.1 limit.
    let mut registry = Registry::open(dir.path());
    assert_eq!(registry.page_css().css_for(&url), large_css);
    assert!(registry.views(1)[0].loaded);

    // A 0.2 manifest beyond 64 KiB is rejected at install and writes nothing.
    let oversized = format!("{manifest}{}", " ".repeat(64 * 1024));
    let err = registry
        .apply(
            Request::Install {
                manifest: oversized,
            },
            1,
        )
        .unwrap_err();
    assert!(err.contains("64"));
    assert_eq!(registry.views(1).len(), 1);
    assert_eq!(
        fs::read_to_string(dir.path().join("plugins/plugin-big-style.json")).unwrap(),
        manifest
    );

    // 0.1 manifests keep their 16 KiB ceiling and cannot be installed through 0.2 rules.
    let padded_01 = format!("{EXAMPLE}{}", " ".repeat(16 * 1024));
    assert!(
        registry
            .apply(
                Request::Install {
                    manifest: padded_01
                },
                1
            )
            .is_err()
    );
    assert_eq!(registry.views(1).len(), 1);
}
