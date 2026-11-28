//! Embeds the app icon and version details in the Windows executable, so Explorer, the
//! taskbar and shortcuts show the icon. Other platforms take the icon from their packages.
//! Also lists the stock client's flag pictures in `data/flags` for `flags.rs` to embed, and its
//! avatars in `data/avatars` for `avatars.rs`.
fn main() {
    flag_pictures();
    avatar_pictures();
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
    embed_pictures("data/flags", &["png"], "flag_pngs.rs");
}

/// Writes `avatar_pictures.rs`: the stock client's avatars, from its `/avatars` folder copied
/// to `data/avatars`, by name (`10`, `i64`, `special/1`).
fn avatar_pictures() {
    embed_pictures("data/avatars", &["jpg", "gif"], "avatar_pictures.rs");
}

/// A table of the pictures in a folder and its subfolders, by their path without extension,
/// for `include!`.
fn embed_pictures(folder: &str, extensions: &[&str], output: &str) {
    println!("cargo:rerun-if-changed={folder}");
    let mut names = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(sub) = folders.pop() {
        let path = if sub.is_empty() {
            folder.to_owned()
        } else {
            format!("{folder}/{sub}")
        };
        for entry in std::fs::read_dir(&path).unwrap_or_else(|_| panic!("{path} holds pictures")) {
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let relative = if sub.is_empty() {
                name.clone()
            } else {
                format!("{sub}/{name}")
            };
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(relative);
            } else if extensions
                .iter()
                .any(|extension| name.ends_with(&format!(".{extension}")))
            {
                names.push(relative);
            }
        }
    }
    names.sort();
    let mut table = String::from("&[\n");
    for name in names {
        let key = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        table.push_str(&format!(
            "    ({key:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{folder}/{name}\"))),\n"
        ));
    }
    table.push(']');
    let out =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join(output);
    std::fs::write(out, table).expect("the picture table is written");
}
