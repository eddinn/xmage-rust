//! Embeds the app icon and version details in the Windows executable, so Explorer, the
//! taskbar and shortcuts show the icon. Other platforms take the icon from their packages.
fn main() {
    println!("cargo:rerun-if-changed=packaging/icons/xmage-rust.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("packaging/icons/xmage-rust.ico");
        if let Err(error) = resource.compile() {
            panic!("could not embed the Windows icon: {error}");
        }
    }
}
