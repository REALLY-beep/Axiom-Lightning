use lightning_resource_package_prototype::validate;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lightning-package-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn manifest(&self, m: &Value) {
        self.write(
            "manifest.json",
            serde_json::to_string(m).unwrap().as_bytes(),
        );
    }
    fn sample(&self) -> Value {
        let css = b"body { color: #123456; }";
        let png = [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 1, 2, 3];
        self.write("styles/main.css", css);
        self.write("images/icon.png", &png);
        let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let m = json!({"format_version":1,
            "stylesheet":{"path":"styles/main.css","sha256":hash(css)},
            "assets":[{"id":"icon","path":"images/icon.png","sha256":hash(&png),"media_type":"image/png"}]});
        self.manifest(&m);
        m
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn validates_and_returns_owned_bytes() {
    let f = Fixture::new();
    f.sample();
    let p = validate(&f.0).unwrap();
    assert!(p.stylesheet.contains("color"));
    assert_eq!(p.assets["icon"].media_type, "image/png");
    fs::remove_file(f.0.join("images/icon.png")).unwrap();
    assert_eq!(p.assets["icon"].bytes.len(), 11);
}

#[test]
fn requires_objects_for_manifest_stylesheet_and_each_asset() {
    let f = Fixture::new();
    let m = f.sample();
    let s = &m["stylesheet"];
    let a = &m["assets"][0];
    let mut tuple_stylesheet = m.clone();
    tuple_stylesheet["stylesheet"] = json!([s["path"], s["sha256"]]);
    let mut tuple_asset = m.clone();
    tuple_asset["assets"][0] = json!([a["id"], a["path"], a["sha256"], a["media_type"]]);
    for invalid in [json!([1, s, m["assets"]]), tuple_stylesheet, tuple_asset] {
        f.manifest(&invalid);
        assert!(validate(&f.0).is_err(), "{invalid}");
    }
}

#[test]
fn rejects_duplicate_fields_even_when_the_values_agree() {
    let f = Fixture::new();
    let raw = f.sample().to_string();
    for field in [
        r#""format_version":1"#,
        r#""path":"styles/main.css""#,
        r#""id":"icon""#,
    ] {
        let duplicate = raw.replacen(field, &format!("{field},{field}"), 1);
        assert_ne!(raw, duplicate);
        f.write("manifest.json", duplicate.as_bytes());
        assert!(validate(&f.0).is_err(), "{field}");
    }
}

#[test]
fn rejects_paths_before_opening_them() {
    let f = Fixture::new();
    let m = f.sample();
    for path in [
        "../outside.png",
        "/absolute.png",
        "C:/file.png",
        "images\\\\icon.png",
        "images//icon.png",
        "images/CON.png",
        "images/LPT1.png",
        "images/file.png.",
        "images/a:stream.png",
        "images/./icon.png",
    ] {
        let mut bad = m.clone();
        bad["assets"][0]["path"] = json!(path);
        f.manifest(&bad);
        assert!(validate(&f.0).is_err(), "{path}");
    }
}

#[test]
fn rejects_tampering_duplicates_and_wrong_types() {
    let f = Fixture::new();
    let m = f.sample();
    f.write("styles/main.css", b"modified");
    assert!(validate(&f.0).is_err());
    f.sample();
    let mut bad = m.clone();
    bad["assets"][0]["media_type"] = json!("image/jpeg");
    f.manifest(&bad);
    assert!(validate(&f.0).is_err());
    let mut bad = m.clone();
    let mut duplicate = bad["assets"][0].clone();
    duplicate["id"] = json!("second");
    duplicate["path"] = json!("IMAGES/ICON.PNG");
    bad["assets"].as_array_mut().unwrap().push(duplicate);
    f.manifest(&bad);
    assert!(validate(&f.0).is_err());
    let mut bad = m;
    bad["assets"][0]["sha256"] = json!("0".repeat(64));
    f.manifest(&bad);
    assert!(validate(&f.0).is_err());
}

#[test]
fn rejects_oversize_and_unknown_fields() {
    let f = Fixture::new();
    let mut m = f.sample();
    m["extra"] = json!(true);
    f.manifest(&m);
    assert!(validate(&f.0).is_err());
    f.sample();
    f.write("styles/main.css", &vec![b'x'; 32769]);
    assert!(validate(&f.0).is_err());
    f.write("manifest.json", &vec![b' '; 16385]);
    assert!(validate(&f.0).is_err());
}

#[test]
fn rejects_hardlinked_files() {
    let f = Fixture::new();
    f.sample();
    fs::hard_link(f.0.join("images/icon.png"), f.0.join("other.png")).unwrap();
    assert!(validate(&f.0).is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_directory() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    f.sample();
    fs::rename(f.0.join("images"), f.0.join("other")).unwrap();
    symlink(f.0.join("other"), f.0.join("images")).unwrap();
    assert!(validate(&f.0).is_err());
}
