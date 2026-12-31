fn main() {
    if std::env::var_os("CARGO_FEATURE_ADBLOCK").is_some() {
        use sha2::{Digest, Sha256};
        for (path, marker) in [
            ("plugins/lightning-adblock.json", "LIGHTNING_ADBLOCK_SHA256"),
            (
                "resources/adblock/easylist-lightning.txt",
                "LIGHTNING_ADBLOCK_EASYLIST_SHA256",
            ),
            (
                "resources/adblock/easyprivacy-lightning.txt",
                "LIGHTNING_ADBLOCK_EASYPRIVACY_SHA256",
            ),
            (
                "resources/adblock/sources.json",
                "LIGHTNING_ADBLOCK_SOURCES_SHA256",
            ),
        ] {
            println!("cargo:rerun-if-changed={path}");
            let data = std::fs::read(path)
                .unwrap_or_else(|_| panic!("Missing official AdBlock data: {path}"));
            println!("cargo:rustc-env={marker}={:x}", Sha256::digest(data));
        }
        for (path, marker) in [
            (
                "resources/adblock-dnr/extension/manifest.json",
                "LIGHTNING_DNR_MANIFEST_SHA256",
            ),
            (
                "resources/adblock-dnr/extension/control.html",
                "LIGHTNING_DNR_CONTROL_SHA256",
            ),
            (
                "resources/adblock-dnr/extension/rules/allow.json",
                "LIGHTNING_DNR_ALLOW_SHA256",
            ),
            (
                "resources/adblock-dnr/extension/rules/blocks.json",
                "LIGHTNING_DNR_BLOCKS_SHA256",
            ),
            (
                "resources/adblock-dnr/metadata.json",
                "LIGHTNING_DNR_METADATA_SHA256",
            ),
        ] {
            println!("cargo:rerun-if-changed={path}");
            if let Ok(data) = std::fs::read(path) {
                println!("cargo:rustc-env={marker}={:x}", Sha256::digest(data));
            }
        }
    }
    println!("cargo:rerun-if-changed=ui/lightning.ico");
    let mut res = winresource::WindowsResource::new();
    // Windows requires a compatibility declaration for layered child HWNDs.
    res.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
      <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
        <application>
          <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
          <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
          <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
        </application>
      </compatibility>
    </assembly>"#,
    );
    res.set("FileDescription", "Axiom Lightning")
        .set("ProductName", "Axiom Lightning")
        .set("LegalCopyright", "Axiom contributors");
    if std::path::Path::new("ui/lightning.ico").is_file() {
        res.set_icon("ui/lightning.ico");
    }
    res.compile().expect("Не удалось собрать ресурсы Windows");
}
