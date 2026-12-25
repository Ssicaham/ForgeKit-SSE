//! Значок и сведения о версии в `ForgeKit.exe`: их показывают свойства файла и предупреждения Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        r.set("ProductName", "ForgeKit");
        r.set("FileDescription", "ForgeKit: plugin editor for Skyrim Special Edition");
        r.set("LegalCopyright", "© 2026 Ssicaham and ForgeKit contributors. MIT or Apache-2.0");
        r.set("OriginalFilename", "ForgeKit.exe");
        if let Err(e) = r.compile() {
            println!("cargo:warning=значок не встроен: {e}");
        }
    }
}
