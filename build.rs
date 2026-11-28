//! Embeds the app icon and version details in the Windows executable, so Explorer, the
//! taskbar and shortcuts show the icon. Other platforms take the icon from their packages.
//! Also lists the stock client's flag pictures in `data/flags` for `flags.rs` to embed.
fn main() {
    flag_pictures();
    println!("cargo:rerun-if-changed=packaging/icons/xmage-rust.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("packaging/icons/xmage-rust.ico");
        if let Err(error) = resource.compile() {
            panic!("could not embed the Windows icon: {error}");
        }
    }
}

/// Writes `flag_pngs.rs` to the build folder: each flag picture's code and bytes, from the
/// stock client's `/flags` folder copied to `data/flags`.
fn flag_pictures() {
    println!("cargo:rerun-if-changed=data/flags");
    let mut names: Vec<String> = std::fs::read_dir("data/flags")
        .expect("data/flags holds the flag pictures")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".png"))
        .collect();
    names.sort();
    let mut table = String::from("&[\n");
    for name in names {
        let code = name.trim_end_matches(".png");
        table.push_str(&format!(
            "    ({code:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/data/flags/{name}\"))),\n"
        ));
    }
    table.push(']');
    let out = std::path::Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"))
        .join("flag_pngs.rs");
    std::fs::write(out, table).expect("the flag table is written");
}
