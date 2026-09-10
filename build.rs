fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();

    resource
        .set_icon("assets/icon.ico")
        .set_manifest_file("app.manifest")
        .set_language(0x0409)
        .set("CompanyName", "Paulo Pontarolo")
        .set("FileDescription", "AutoClicker")
        .set("InternalName", "autoclicker")
        .set("OriginalFilename", "autoclicker.exe")
        .set("ProductName", "AutoClicker")
        .set("LegalCopyright", "Copyright © 2026 Paulo Pontarolo");

    resource
        .compile()
        .expect("failed to compile Windows resources");
}
