fn main() {
    println!("cargo:rerun-if-changed=ui/lightning.ico");
    let mut res = winresource::WindowsResource::new();
    res.set("FileDescription", "Axiom Lightning")
        .set("ProductName", "Axiom Lightning")
        .set("LegalCopyright", "Axiom contributors");
    if std::path::Path::new("ui/lightning.ico").is_file() {
        res.set_icon("ui/lightning.ico");
    }
    res.compile().expect("Не удалось собрать ресурсы Windows");
}
