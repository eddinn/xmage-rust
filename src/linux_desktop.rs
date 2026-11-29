//! Linux: the client's icon and menu entry in the user's own folders, kept by the client itself
//! (the owner, 2026-11-29). Under Wayland a desktop shows a window's icon only from the menu
//! entry named after its app ID (`xmage-rust`), so without one a client started from its folder
//! shows a generic icon. At each start, in the background:
//!
//! - the icon goes to `~/.local/share/icons/hicolor/{64x64,256x256}/apps/xmage-rust.png` when it
//!   is missing or another picture;
//! - `~/.local/share/applications/xmage-rust.desktop` is written when missing, and rewritten
//!   when it is the client's own (marked `X-XMage-Rust-Managed`) and names another program, as
//!   after moving the client. An entry made by hand, as the guide's install steps make one, is
//!   left as it is.
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

const ICONS: [(&str, &[u8]); 2] = [
    (
        "64x64",
        include_bytes!("../packaging/icons/xmage-rust-64.png"),
    ),
    (
        "256x256",
        include_bytes!("../packaging/icons/xmage-rust-256.png"),
    ),
];
const MARK: &str = "X-XMage-Rust-Managed=true";

/// Puts the icon and menu entry in place; what it did, for the log.
pub fn integrate() -> Result<Vec<PathBuf>> {
    let program = std::env::current_exe().context("finding the running program")?;
    integrate_in(&local_data()?, &program)
}

/// The user's data folder: `$XDG_DATA_HOME`, else `~/.local/share`.
pub fn local_data() -> Result<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
        .context("could not find your local data directory")
}

fn integrate_in(data: &Path, program: &Path) -> Result<Vec<PathBuf>> {
    let mut written = Vec::new();
    for (size, picture) in ICONS {
        let path = data.join(format!("icons/hicolor/{size}/apps/xmage-rust.png"));
        if std::fs::read(&path).ok().as_deref() != Some(picture) {
            write(&path, picture)?;
            written.push(path);
        }
    }
    let path = data.join("applications/xmage-rust.desktop");
    let wanted = entry(program);
    let replace = match std::fs::read_to_string(&path) {
        Ok(present) => present.contains(MARK) && present != wanted,
        Err(_) => true,
    };
    if replace {
        write(&path, wanted.as_bytes())?;
        written.push(path);
    }
    Ok(written)
}

/// Writes a file whole: a copy beside it, then renamed over it.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("a file in a folder")?;
    std::fs::create_dir_all(folder)?;
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
}

/// The menu entry, as packaging/linux/xmage-rust.desktop with the running program.
fn entry(program: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=XMage Rust\nGenericName=Card game client\n\
         Comment=Play on XMage servers and keep a local card catalogue\nExec={} %u\n\
         Icon=xmage-rust\nTerminal=false\nCategories=Game;CardGame;\nStartupWMClass=xmage-rust\n\
         {MARK}\n",
        crate::invite::quoted_exec(program)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_and_entry_are_written_once_and_follow_the_program() -> Result<()> {
        let data = tempfile::tempdir()?;
        let program = Path::new("/opt/xmage rust/xmage-rust");
        assert_eq!(integrate_in(data.path(), program)?.len(), 3);
        assert!(
            integrate_in(data.path(), program)?.is_empty(),
            "nothing twice"
        );
        let desktop = data.path().join("applications/xmage-rust.desktop");
        assert!(
            std::fs::read_to_string(&desktop)?.contains("Exec=\"/opt/xmage rust/xmage-rust\" %u")
        );
        // Moved: the client's own entry follows.
        assert_eq!(
            integrate_in(data.path(), Path::new("/home/me/xmage-rust"))?,
            std::slice::from_ref(&desktop)
        );
        // One made by hand stays.
        std::fs::write(&desktop, "[Desktop Entry]\nExec=xmage-rust\n")?;
        assert!(integrate_in(data.path(), program)?.is_empty());
        Ok(())
    }
}
