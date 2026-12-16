//! Windows: embeds the logo (`assets/brand/generated/deezrust.ico`) and the version info in
//! `deezrust.exe`, which is what Explorer, the taskbar, Alt-Tab, pins and shortcuts show.
//!
//! Regenerate the .ico with `cargo run -p deezrust --example gen_brand`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/brand/generated/deezrust.ico");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/brand/generated/deezrust.ico")
            .set("ProductName", "DeezRust")
            .set("FileDescription", "DeezRust")
            .set("CompanyName", "Dyskolos_")
            .set("OriginalFilename", "deezrust.exe")
            .set("InternalName", "deezrust")
            .set(
                "LegalCopyright",
                "Made with \u{2764} by Dyskolos_ \u{2014} https://dyskolos.fr",
            );
        // ProductVersion / FileVersion come from CARGO_PKG_VERSION.
        if let Err(e) = res.compile() {
            panic!("could not embed the exe icon and version info: {e}");
        }
    }
}
