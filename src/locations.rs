//! Where the client keeps its files. A small pointer file, `xmage-rust.json`, names the
//! catalogue's folder; it sits beside the program (portable, the default, as the stock client
//! keeps everything in its own folder) or in the user's own data folder. The first start asks
//! where to put the folders the client makes:
//!
//! - `catalogue`: the card catalogue, settings and game history (`catalogue.sqlite3`);
//! - `pictures`: downloaded card pictures (`pictures.sqlite3`);
//! - `decks`: saved decks as XMage `.dck` files;
//! - `logs`: draft logs;
//! - `replays`: saved replays.
//!
//! Every folder but the catalogue's is a setting in the catalogue, kept relative to the
//! pointer's folder when it lies under it, so a portable folder still works when moved.
//! `--data-dir` bypasses all of this and keeps everything in one folder, as before.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The pointer file's name.
pub const POINTER: &str = "xmage-rust.json";

/// The folder relative paths are kept against: the pointer file's, or `--data-dir`.
static HOME: OnceLock<PathBuf> = OnceLock::new();

/// The folders the client makes, by their setting in the catalogue (all but the catalogue's
/// own, which the pointer file names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Pictures,
    Decks,
    Logs,
    Replays,
}

impl Place {
    pub const ALL: [Self; 4] = [Self::Pictures, Self::Decks, Self::Logs, Self::Replays];

    /// The setting the folder is kept under in the catalogue.
    pub fn setting(self) -> &'static str {
        match self {
            // The pictures' setting predates the others and keeps its name.
            Self::Pictures => "picture-folder",
            Self::Decks => "deck-folder",
            Self::Logs => "log-folder",
            Self::Replays => "replay-folder",
        }
    }

    /// The folder's name when the client makes it.
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Pictures => "pictures",
            Self::Decks => "decks",
            Self::Logs => "logs",
            Self::Replays => "replays",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pictures => "Downloaded pictures",
            Self::Decks => "Decks",
            Self::Logs => "Draft logs",
            Self::Replays => "Replays",
        }
    }
}

/// What the pointer file holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Pointer {
    /// The catalogue's folder, relative to the pointer file's when it lies under it.
    catalogue: String,
}

/// The folders chosen on the first start, before the catalogue exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Where the pointer file goes; relative paths are kept against it.
    pub home: PathBuf,
    pub catalogue: PathBuf,
    pub pictures: PathBuf,
    pub decks: PathBuf,
    pub logs: PathBuf,
    pub replays: PathBuf,
}

impl Layout {
    /// The client's folders made under `home`.
    pub fn under(home: &Path) -> Self {
        Self {
            home: home.to_owned(),
            catalogue: home.join("catalogue"),
            pictures: home.join(Place::Pictures.folder_name()),
            decks: home.join(Place::Decks.folder_name()),
            logs: home.join(Place::Logs.folder_name()),
            replays: home.join(Place::Replays.folder_name()),
        }
    }

    /// An install from before the pointer file: everything in one folder, draft logs in its
    /// `draft-logs`, pictures where the catalogue's setting says.
    pub fn one_folder(folder: &Path) -> Self {
        Self {
            home: folder.to_owned(),
            catalogue: folder.to_owned(),
            pictures: folder.to_owned(),
            decks: folder.join(Place::Decks.folder_name()),
            logs: folder.join(crate::draft_log::FOLDER),
            replays: folder.join(Place::Replays.folder_name()),
        }
    }

    pub fn folder(&self, place: Place) -> &Path {
        match place {
            Place::Pictures => &self.pictures,
            Place::Decks => &self.decks,
            Place::Logs => &self.logs,
            Place::Replays => &self.replays,
        }
    }

    pub fn folder_mut(&mut self, place: Place) -> &mut PathBuf {
        match place {
            Place::Pictures => &mut self.pictures,
            Place::Decks => &mut self.decks,
            Place::Logs => &mut self.logs,
            Place::Replays => &mut self.replays,
        }
    }
}

/// The run's folders, for places without the catalogue at hand (the game screen's replays).
static FOLDERS: std::sync::Mutex<Vec<(Place, PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// Notes a folder for the run, as it is now.
pub fn remember(place: Place, folder: &Path) {
    let mut folders = FOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    folders.retain(|(kept, _)| *kept != place);
    folders.push((place, folder.to_owned()));
}

/// A folder of the run, once noted.
pub fn remembered(place: Place) -> Option<PathBuf> {
    FOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(kept, _)| *kept == place)
        .map(|(_, folder)| folder.clone())
}

/// Sets the folder relative paths are kept against, once at start.
pub fn set_home(home: &Path) {
    let _ = HOME.set(home.to_owned());
}

/// The folder relative paths are kept against.
pub fn home() -> Option<&'static Path> {
    HOME.get().map(PathBuf::as_path)
}

/// A kept path made whole: a relative one is under the home folder.
pub fn resolve(kept: &str) -> PathBuf {
    let path = PathBuf::from(kept);
    match home() {
        Some(home) if path.is_relative() => home.join(path),
        _ => path,
    }
}

/// A path as it is kept: relative when it lies under the home folder, so a portable folder
/// still works when it is moved or its drive letter changes.
pub fn to_kept(path: &Path) -> String {
    match home().and_then(|home| path.strip_prefix(home).ok()) {
        Some(relative) if !relative.as_os_str().is_empty() => relative.display().to_string(),
        _ => path.display().to_string(),
    }
}

/// The program's own folder, where a portable install keeps its files; none inside a macOS
/// app bundle, which mustn't be written into.
pub fn program_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?.to_owned();
    let in_bundle = folder
        .components()
        .any(|part| part.as_os_str().to_string_lossy().ends_with(".app"));
    (!in_bundle).then_some(folder)
}

/// The user's own data folder for the client: `%LOCALAPPDATA%\xmage-rust`, `~/Library/Application
/// Support/xmage-rust` or `~/.local/share/xmage-rust`.
pub fn user_folder() -> Result<PathBuf> {
    crate::catalogue::default_directory()
}

/// Whether the client may make files in `folder` (made if missing).
pub fn writable(folder: &Path) -> bool {
    if std::fs::create_dir_all(folder).is_err() {
        return false;
    }
    let probe = folder.join(format!(".xmage-rust-write-test-{}", std::process::id()));
    let made = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

/// What the start finds.
pub enum Found {
    /// A pointer file: the catalogue's folder, and the folder it lies in.
    Pointer { home: PathBuf, catalogue: PathBuf },
    /// An install from before the pointer file, everything in this folder.
    OneFolder(PathBuf),
    /// Nothing yet: a first start.
    Nothing,
}

/// Looks for the client's files: a pointer beside the program, then one in the user's folder,
/// then an install from before the pointer file in the user's folder.
pub fn find() -> Result<Found> {
    let user = user_folder()?;
    for folder in program_folder().into_iter().chain(Some(user.clone())) {
        let file = folder.join(POINTER);
        if let Ok(text) = std::fs::read_to_string(&file) {
            let pointer: Pointer = serde_json::from_str(&text)
                .with_context(|| format!("reading {}", file.display()))?;
            let catalogue = PathBuf::from(&pointer.catalogue);
            let catalogue = if catalogue.is_relative() {
                folder.join(catalogue)
            } else {
                catalogue
            };
            return Ok(Found::Pointer {
                home: folder,
                catalogue,
            });
        }
    }
    if user.join("catalogue.sqlite3").is_file() {
        return Ok(Found::OneFolder(user));
    }
    Ok(Found::Nothing)
}

/// Writes the pointer file for a layout, naming its catalogue folder.
pub fn write_pointer(layout: &Layout) -> Result<()> {
    let catalogue = match layout.catalogue.strip_prefix(&layout.home) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.display().to_string(),
        _ => layout.catalogue.display().to_string(),
    };
    let text = serde_json::to_string_pretty(&Pointer { catalogue })?;
    std::fs::create_dir_all(&layout.home)?;
    std::fs::write(layout.home.join(POINTER), text + "\n")
        .with_context(|| format!("writing {}", layout.home.join(POINTER).display()))
}

/// Moves a file, across drives too (copied, then the original removed); a missing file is
/// left alone.
pub fn move_file(from: &Path, to: &Path) -> Result<()> {
    if !from.exists() || from == to {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    anyhow::ensure!(!to.exists(), "{} is there already", to.display());
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)
            .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
        std::fs::remove_file(from)?;
    }
    Ok(())
}

/// Moves every file of a folder into another, keeping the folders inside; names already
/// taken there are left where they are and returned.
pub fn move_folder(from: &Path, to: &Path) -> Result<Vec<PathBuf>> {
    let mut left = Vec::new();
    if !from.is_dir() || from == to {
        return Ok(left);
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            left.extend(move_folder(&source, &target)?);
        } else if target.exists() {
            left.push(source);
        } else {
            move_file(&source, &target)?;
        }
    }
    // The emptied folder goes; one still holding what couldn't move stays.
    let _ = std::fs::remove_dir(from);
    Ok(left)
}

/// Moves an install from before the pointer file into a new layout: the catalogue (with its
/// write-ahead files), the pictures file when it sits beside the catalogue, and the draft
/// logs. Pictures in a folder of their own stay there.
pub fn move_one_folder(old: &Path, layout: &Layout) -> Result<()> {
    for name in [
        "catalogue.sqlite3",
        "catalogue.sqlite3-wal",
        "catalogue.sqlite3-shm",
    ] {
        move_file(&old.join(name), &layout.catalogue.join(name))?;
    }
    for name in [
        crate::catalogue::PICTURES_FILE,
        "pictures.sqlite3-wal",
        "pictures.sqlite3-shm",
    ] {
        move_file(&old.join(name), &layout.pictures.join(name))?;
    }
    move_folder(&old.join(crate::draft_log::FOLDER), &layout.logs)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_names_its_catalogue_relative_to_itself() -> Result<()> {
        let home = tempfile::tempdir()?;
        let layout = Layout::under(home.path());
        write_pointer(&layout)?;
        let text = std::fs::read_to_string(home.path().join(POINTER))?;
        assert!(text.contains("\"catalogue\": \"catalogue\""), "{text}");
        Ok(())
    }

    #[test]
    fn an_old_install_moves_into_a_layout() -> Result<()> {
        let old = tempfile::tempdir()?;
        std::fs::write(old.path().join("catalogue.sqlite3"), b"c")?;
        std::fs::write(old.path().join("pictures.sqlite3"), b"p")?;
        std::fs::create_dir_all(old.path().join("draft-logs"))?;
        std::fs::write(old.path().join("draft-logs/one.draft"), b"d")?;
        let new = tempfile::tempdir()?;
        let layout = Layout::under(new.path());
        move_one_folder(old.path(), &layout)?;
        assert_eq!(
            std::fs::read(layout.catalogue.join("catalogue.sqlite3"))?,
            b"c"
        );
        assert_eq!(
            std::fs::read(layout.pictures.join("pictures.sqlite3"))?,
            b"p"
        );
        assert_eq!(std::fs::read(layout.logs.join("one.draft"))?, b"d");
        assert!(!old.path().join("catalogue.sqlite3").exists());
        assert!(
            !old.path().join("draft-logs").exists(),
            "emptied and removed"
        );
        Ok(())
    }

    #[test]
    fn writable_folders_are_told_apart() -> Result<()> {
        let folder = tempfile::tempdir()?;
        assert!(writable(&folder.path().join("made")));
        Ok(())
    }
}
