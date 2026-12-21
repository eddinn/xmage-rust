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

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The pointer file's name.
pub const POINTER: &str = "xmage-rust.json";

/// The folder relative paths are kept against: the pointer file's, or `--data-dir`. Set at
/// start, and again when a first start's retry chooses another place.
static HOME: std::sync::RwLock<Option<&'static Path>> = std::sync::RwLock::new(None);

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

    /// Whether a file is one the client keeps in this folder, which a move takes along:
    /// decks in the formats the deck list reads, draft logs, replays. Pictures are kept in
    /// a database and never moved file by file.
    pub fn holds(self, file: &Path) -> bool {
        let extension = || {
            file.extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
        };
        match self {
            Self::Pictures => false,
            Self::Decks => crate::deck_list::Format::of_path(file).is_some(),
            // Draft logs, and the game logs and Limited decks saved by themselves, by the
            // names the client gives them, so a logs folder shared with other files (decks,
            // a stock client's folder) gives up only those.
            Self::Logs => {
                let name = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                let in_json = file
                    .parent()
                    .and_then(Path::file_name)
                    // Stock's JSON game logs, which 0.2.0-rc.12 and before could write.
                    .is_some_and(|folder| folder == "json");
                match extension().as_deref() {
                    Some(crate::draft_log::EXTENSION) => true,
                    Some("html") => stamped(name),
                    Some("dck") => stamped(name) && name.ends_with("_limited.dck"),
                    Some("json") => in_json && name.starts_with("game-"),
                    _ => false,
                }
            }
            Self::Replays => extension().as_deref() == Some(crate::replay::EXTENSION),
        }
    }
}

/// Whether a file name starts as the client stamps its saves, `yyyyMMdd_HHmmss_`.
fn stamped(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 16
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'_'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'_'
}

/// What the pointer file holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Pointer {
    /// The catalogue's folder, relative to the pointer file's when it lies under it.
    catalogue: String,
    /// In the user's folder, for files kept somewhere else: the folder holding them and their
    /// own pointer file, which the start follows. (The start looks only beside the program and
    /// in the user's folder.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    home: Option<String>,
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

/// Sets the folder relative paths are kept against.
pub fn set_home(home: &Path) {
    // Leaked once a run or so (a retry of the first start may set it again): a few bytes.
    let home: &'static Path = Box::leak(home.to_path_buf().into_boxed_path());
    *HOME
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(home);
}

/// The folder relative paths are kept against.
pub fn home() -> Option<&'static Path> {
    *HOME
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A kept path made whole: a relative one is under the home folder.
pub fn resolve(kept: &str) -> PathBuf {
    let path = plain(PathBuf::from(kept));
    match home() {
        Some(home) if path.is_relative() => home.join(path),
        _ => path,
    }
}

/// A Windows path without the `\\?\` an earlier client kept from resolving it (`\\?\D:\…`), as
/// Explorer shows it; other paths as they are.
pub fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.get(1..2) == Some(":") => PathBuf::from(rest),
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
/// app bundle (`….app/Contents/MacOS`), which mustn't be written into.
pub fn program_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?.to_owned();
    let in_bundle = cfg!(target_os = "macos")
        && folder.ends_with("Contents/MacOS")
        && folder
            .parent()
            .and_then(Path::parent)
            .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"));
    (!in_bundle).then_some(folder)
}

/// The user's own data folder for the client: `%LOCALAPPDATA%\xmage-rust`, `~/Library/Application
/// Support/xmage-rust` or `~/.local/share/xmage-rust`.
pub fn user_folder() -> Result<PathBuf> {
    // The tests never write the player's own folder: a pointer they leave there would lead the
    // client to a temporary folder at its next start.
    if cfg!(test) {
        return Ok(std::env::temp_dir().join(format!("xmage-rust-tests-{}", std::process::id())));
    }
    crate::catalogue::default_directory()
}

/// Whether the client may make files in `folder` (made if missing): a file of its own is
/// made there, exclusively, and removed.
pub fn writable(folder: &Path) -> bool {
    if std::fs::create_dir_all(folder).is_err() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let probe = folder.join(format!(
        ".xmage-rust-write-test-{}-{nanos}",
        std::process::id()
    ));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

/// What the start finds.
pub enum Found {
    /// A pointer file: the catalogue's folder, and the folder it lies in.
    Pointer { home: PathBuf, catalogue: PathBuf },
    /// A pointer whose catalogue isn't there (a drive unplugged, a folder copied without it).
    Missing { catalogue: PathBuf },
    /// An install from before the pointer file, everything in this folder.
    OneFolder(PathBuf),
    /// Nothing yet: a first start.
    Nothing,
}

/// The catalogue folder a pointer file in `folder` names; none without a readable one.
pub fn pointer_in(folder: &Path) -> Option<PathBuf> {
    read_pointer(folder).map(|pointer| catalogue_of(folder, &pointer))
}

fn read_pointer(folder: &Path) -> Option<Pointer> {
    let file = folder.join(POINTER);
    let text = std::fs::read_to_string(&file).ok()?;
    serde_json::from_str::<Pointer>(&text)
        // An unreadable pointer is passed over, as if it weren't there.
        .map_err(|error| eprintln!("Passing over {}: {error}", file.display()))
        .ok()
}

fn catalogue_of(folder: &Path, pointer: &Pointer) -> PathBuf {
    let catalogue = plain(PathBuf::from(&pointer.catalogue));
    if catalogue.is_relative() {
        folder.join(catalogue)
    } else {
        catalogue
    }
}

/// The client's home and catalogue as a pointer file in `folder` names them: its own, or,
/// for files kept somewhere else, those of the pointer file in the folder it leads to.
fn followed(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let pointer = read_pointer(folder)?;
    Some(match &pointer.home {
        Some(home) => {
            let home = plain(PathBuf::from(home));
            // A drive that isn't there now still names the catalogue it held.
            let catalogue = pointer_in(&home).unwrap_or_else(|| catalogue_of(&home, &pointer));
            (home, catalogue)
        }
        None => (folder.to_owned(), catalogue_of(folder, &pointer)),
    })
}

/// Looks for the client's files: a pointer beside the program, then one in the user's folder,
/// then an install from before the pointer file in the user's folder.
pub fn find() -> Result<Found> {
    let user = user_folder()?;
    for folder in program_folder().into_iter().chain(Some(user.clone())) {
        if let Some((home, catalogue)) = followed(&folder) {
            return Ok(if catalogue.join("catalogue.sqlite3").is_file() {
                Found::Pointer { home, catalogue }
            } else {
                Found::Missing { catalogue }
            });
        }
    }
    if user.join("catalogue.sqlite3").is_file() {
        return Ok(Found::OneFolder(user));
    }
    Ok(Found::Nothing)
}

/// The home folder and catalogue for `--data-dir`: a pointer file there (or a catalogue
/// folder its parent's pointer names) keeps its layout; else everything is in that folder.
pub fn data_dir(folder: &Path) -> (PathBuf, PathBuf) {
    if let Some(catalogue) = pointer_in(folder) {
        return (folder.to_owned(), catalogue);
    }
    if let Some(parent) = folder.parent()
        && pointer_in(parent).is_some_and(|catalogue| catalogue == folder)
    {
        return (parent.to_owned(), folder.to_owned());
    }
    (folder.to_owned(), folder.to_owned())
}

/// Writes the pointer file for a layout, naming its catalogue folder.
pub fn write_pointer(layout: &Layout) -> Result<()> {
    let catalogue = match layout.catalogue.strip_prefix(&layout.home) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.display().to_string(),
        _ => layout.catalogue.display().to_string(),
    };
    let text = serde_json::to_string_pretty(&Pointer {
        catalogue,
        home: None,
    })?;
    std::fs::create_dir_all(&layout.home)?;
    std::fs::write(layout.home.join(POINTER), text + "\n")
        .with_context(|| format!("writing {}", layout.home.join(POINTER).display()))?;
    // Files kept neither beside the program nor in the user's folder are found from a pointer
    // in the user's folder that leads to them.
    let elsewhere = !program_folder().is_some_and(|folder| same_folder(&folder, &layout.home))
        && !user_folder().is_ok_and(|folder| same_folder(&folder, &layout.home));
    if elsewhere {
        lead_to(&layout.home, &layout.catalogue)?;
    }
    Ok(())
}

/// Uses files already kept in `home` (a pointer file there naming `catalogue`) as they are:
/// they're found from the next start on, with a pointer in the user's folder when they're
/// neither there nor beside the program.
pub fn adopt(home: &Path, catalogue: &Path) -> Result<()> {
    let elsewhere = !program_folder().is_some_and(|folder| same_folder(&folder, home))
        && !user_folder().is_ok_and(|folder| same_folder(&folder, home));
    if elsewhere {
        lead_to(home, catalogue)?;
    }
    Ok(())
}

/// Writes the pointer in the user's folder that leads to files kept in `home`.
fn lead_to(home: &Path, catalogue: &Path) -> Result<()> {
    let user = user_folder()?;
    let text = serde_json::to_string_pretty(&Pointer {
        catalogue: catalogue.display().to_string(),
        home: Some(home.display().to_string()),
    })?;
    std::fs::create_dir_all(&user)?;
    std::fs::write(user.join(POINTER), text + "\n")
        .with_context(|| format!("writing {}", user.join(POINTER).display()))
}

/// Whether two paths name the same folder, resolved when both are there.
fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Files moved so far, to put back if a later step fails.
#[derive(Default)]
struct Moves(Vec<(PathBuf, PathBuf)>);

impl Moves {
    /// Moves a file: renamed on the same drive; across drives copied to a `.part` file first,
    /// renamed into place and only then the original removed. A missing file is left alone.
    fn file(&mut self, from: &Path, to: &Path) -> Result<()> {
        if !from.exists() || from == to {
            return Ok(());
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        anyhow::ensure!(!to.exists(), "{} is there already", to.display());
        match std::fs::rename(from, to) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
                let part = PathBuf::from(format!("{}.part", to.display()));
                let copied = std::fs::copy(from, &part)
                    .map_err(anyhow::Error::from)
                    .and_then(|_| std::fs::rename(&part, to).map_err(anyhow::Error::from));
                if let Err(error) = copied {
                    let _ = std::fs::remove_file(&part);
                    return Err(error.context(format!(
                        "copying {} to {}",
                        from.display(),
                        to.display()
                    )));
                }
                // The original stays until the copy is in place; if it can't go (held open),
                // the copy goes instead and nothing has moved.
                if let Err(error) = std::fs::remove_file(from) {
                    let _ = std::fs::remove_file(to);
                    return Err(anyhow::Error::from(error)
                        .context(format!("removing {} after copying it", from.display())));
                }
            }
            Err(error) => {
                return Err(anyhow::Error::from(error).context(format!(
                    "moving {} to {}",
                    from.display(),
                    to.display()
                )));
            }
        }
        self.0.push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    /// Moves the files of a folder that `keep` takes into another, keeping the folders
    /// inside; a name taken there already stops the move. Symbolic links (and Windows
    /// junctions) are neither followed nor moved, and other files stay where they are.
    fn folder(&mut self, from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) -> Result<()> {
        if !from.is_dir() || from == to {
            return Ok(());
        }
        anyhow::ensure!(
            !inside(to, from),
            "{} is inside {}; choose a folder outside it",
            to.display(),
            from.display()
        );
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let source = entry.path();
            let target = to.join(entry.file_name());
            // The entry's own type: a link reports itself, not what it points at.
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.folder(&source, &target, keep)?;
            } else if kind.is_file() && keep(&source) {
                self.file(&source, &target)?;
            }
        }
        Ok(())
    }

    /// Puts every file moved so far back where it was, across drives through a `.part`
    /// file so a failed copy never leaves a cut-off original.
    fn undo(self) {
        for (from, to) in self.0.into_iter().rev() {
            if std::fs::rename(&to, &from).is_ok() {
                continue;
            }
            let part = PathBuf::from(format!("{}.part", from.display()));
            let copied = std::fs::copy(&to, &part).is_ok() && std::fs::rename(&part, &from).is_ok();
            if copied {
                let _ = std::fs::remove_file(&to);
            } else {
                let _ = std::fs::remove_file(&part);
            }
        }
    }
}

/// Folds a database's write-ahead log into it and empties it, so the database moves as one
/// file; refused while another program writes to it.
fn settle_database(file: &Path) -> Result<()> {
    if !file.exists() {
        return Ok(());
    }
    let connection = rusqlite::Connection::open(file)?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    let in_use = || format!("{} is in use; close the other client first", file.display());
    connection
        .execute_batch("BEGIN IMMEDIATE; COMMIT;")
        .with_context(in_use)?;
    // The checkpoint answers whether it was held up (a reader) and how much of the log it
    // folded in; anything short of all of it stops the move, as the log is left behind.
    let (busy, log, folded): (i64, i64, i64) = connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .with_context(in_use)?;
    anyhow::ensure!(busy == 0 && log <= folded, "{}", in_use());
    Ok(())
}

/// Moves the files a place keeps (`Place::holds`) from its folder into another, all or
/// nothing; folders left empty go, and anything else stays where it was.
pub fn move_contents(place: Place, from: &Path, to: &Path) -> Result<()> {
    if from == to {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    let mut moves = Moves::default();
    if let Err(error) = moves.folder(from, to, &|file| place.holds(file)) {
        moves.undo();
        return Err(error);
    }
    remove_empty(from);
    Ok(())
}

/// Whether `folder` is `outer` or lies inside it, compared as given and, where both exist,
/// with links resolved.
fn inside(folder: &Path, outer: &Path) -> bool {
    if folder.starts_with(outer) {
        return true;
    }
    // The folder may not exist yet: its nearest existing parent decides.
    let existing = folder.ancestors().find(|path| path.exists());
    match (
        existing.map(std::fs::canonicalize),
        std::fs::canonicalize(outer),
    ) {
        (Some(Ok(folder)), Ok(outer)) => folder.starts_with(outer),
        _ => false,
    }
}

/// Removes a folder and the folders inside it while they are empty; a link to a folder is
/// never followed.
fn remove_empty(folder: &Path) {
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                remove_empty(&entry.path());
            }
        }
    }
    let _ = std::fs::remove_dir(folder);
}

/// Points the pointer file in the home folder at another catalogue folder; false when there
/// is no pointer file (`--data-dir` keeping everything in one folder).
pub fn point_to(catalogue: &Path) -> Result<bool> {
    let Some(home) = home() else {
        return Ok(false);
    };
    if pointer_in(home).is_none() {
        return Ok(false);
    }
    let kept = match catalogue.strip_prefix(home) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.display().to_string(),
        _ => catalogue.display().to_string(),
    };
    let text = serde_json::to_string_pretty(&Pointer {
        catalogue: kept,
        home: None,
    })?;
    std::fs::write(home.join(POINTER), text + "\n")
        .with_context(|| format!("writing {}", home.join(POINTER).display()))?;
    // A pointer in the user's folder leading here names the catalogue too, for a drive that
    // isn't there; it follows this home's pointer first anyway.
    if let Ok(user) = user_folder()
        && read_pointer(&user).is_some_and(|pointer| {
            pointer
                .home
                .is_some_and(|led| same_folder(&PathBuf::from(led), home))
        })
    {
        lead_to(home, catalogue)?;
    }
    Ok(true)
}

/// Opens a folder in the system's file manager.
pub fn open_folder(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    // Tests never start the file manager on the desktop running them.
    if cfg!(test) {
        return Ok(());
    }
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program)
        .arg(folder)
        .spawn()
        .with_context(|| format!("opening {}", folder.display()))?;
    // Waited for on a thread of its own, so the finished opener doesn't stay behind as a
    // zombie process until the client ends.
    std::thread::Builder::new()
        .name("open-folder".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}

/// Whether another client runs now: it takes invite links on its own port.
pub fn another_client_runs() -> bool {
    crate::invite::listening()
}

/// Moves an install from before the pointer file into a new layout: the catalogue, the
/// pictures file when it sits beside the catalogue, and the draft logs. Either everything
/// moves or nothing does; pictures in a folder of their own stay there.
pub fn move_one_folder(old: &Path, layout: &Layout) -> Result<()> {
    move_if_idle(old, layout, another_client_runs())
}

// Keep the invite listener probe out of temporary-folder tests. A desktop running
// on the same machine has no relationship to those folders.
fn move_if_idle(old: &Path, layout: &Layout, another_client: bool) -> Result<()> {
    anyhow::ensure!(
        !another_client,
        "another XMage Rust window is open; close it first"
    );
    settle_database(&old.join("catalogue.sqlite3"))?;
    settle_database(&old.join(crate::catalogue::PICTURES_FILE))?;
    let mut moves = Moves::default();
    let moved = (|| -> Result<()> {
        for (name, folder) in [
            ("catalogue.sqlite3", &layout.catalogue),
            (crate::catalogue::PICTURES_FILE, &layout.pictures),
        ] {
            moves.file(&old.join(name), &folder.join(name))?;
            // The emptied log and index go with their database.
            for side in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(old.join(format!("{name}{side}")));
            }
        }
        moves.folder(&old.join(crate::draft_log::FOLDER), &layout.logs, &|file| {
            Place::Logs.holds(file)
        })
    })();
    match moved {
        Ok(()) => {
            // Emptied folders go; one still holding anything else stays.
            remove_empty(&old.join(crate::draft_log::FOLDER));
            let _ = std::fs::remove_dir(old);
            Ok(())
        }
        Err(error) => {
            moves.undo();
            Err(error)
        }
    }
}

/// Puts back what `move_one_folder` moved, as when the moved catalogue won't open.
pub fn move_back(old: &Path, layout: &Layout) {
    let mut moves = Moves::default();
    for (name, folder) in [
        ("catalogue.sqlite3", &layout.catalogue),
        (crate::catalogue::PICTURES_FILE, &layout.pictures),
    ] {
        let _ = moves.file(&folder.join(name), &old.join(name));
    }
    let _ = moves.folder(&layout.logs, &old.join(crate::draft_log::FOLDER), &|file| {
        Place::Logs.holds(file)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_in_the_user_folder_leads_to_files_kept_elsewhere() -> Result<()> {
        let user = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        std::fs::write(
            home.path().join(POINTER),
            serde_json::to_string(&Pointer {
                catalogue: "catalogue".into(),
                home: None,
            })?,
        )?;
        std::fs::write(
            user.path().join(POINTER),
            serde_json::to_string(&Pointer {
                catalogue: home.path().join("old").display().to_string(),
                home: Some(home.path().display().to_string()),
            })?,
        )?;
        // The home's own pointer wins over the catalogue the user folder's pointer names.
        assert_eq!(
            followed(user.path()),
            Some((home.path().to_owned(), home.path().join("catalogue")))
        );
        // A home's own pointer is read as before.
        assert_eq!(
            followed(home.path()),
            Some((home.path().to_owned(), home.path().join("catalogue")))
        );
        // A pointer from before the home field still reads.
        std::fs::write(user.path().join(POINTER), r#"{"catalogue": "catalogue"}"#)?;
        assert_eq!(
            followed(user.path()),
            Some((user.path().to_owned(), user.path().join("catalogue")))
        );
        Ok(())
    }

    #[test]
    fn a_kept_verbatim_drive_path_reads_plain() {
        assert_eq!(
            resolve(r"\\?\D:\Stuff\xmage\images"),
            PathBuf::from(r"D:\Stuff\xmage\images")
        );
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\?\UNC\server\share"),
            "a share's verbatim form stays"
        );
    }

    /// The tests that write a pointer, so they don't overwrite each other's lead in the tests'
    /// one user folder.
    static POINTER_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_tests_leave_the_players_own_pointer_alone() -> Result<()> {
        let _pointers = POINTER_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let own = crate::catalogue::default_directory()?.join(POINTER);
        let before = std::fs::read(&own).ok();
        // Files kept elsewhere: the lead to them goes to the tests' own user folder.
        let home = tempfile::tempdir()?;
        write_pointer(&Layout::under(home.path()))?;
        let led = read_pointer(&user_folder()?).and_then(|pointer| pointer.home);
        assert_eq!(led.map(PathBuf::from), Some(home.path().to_owned()));
        assert_eq!(std::fs::read(&own).ok(), before);
        Ok(())
    }

    #[test]
    fn a_pointer_names_its_catalogue_relative_to_itself() -> Result<()> {
        let _pointers = POINTER_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let home = tempfile::tempdir()?;
        let layout = Layout::under(home.path());
        write_pointer(&layout)?;
        let text = std::fs::read_to_string(home.path().join(POINTER))?;
        assert!(text.contains("\"catalogue\": \"catalogue\""), "{text}");
        Ok(())
    }

    #[test]
    fn a_running_client_stops_a_move_before_it_touches_the_install() -> Result<()> {
        let old = tempfile::tempdir()?;
        let new = tempfile::tempdir()?;
        let layout = Layout::under(new.path());
        let database = old.path().join("catalogue.sqlite3");
        std::fs::write(&database, b"still in use")?;
        let error = move_if_idle(old.path(), &layout, true).unwrap_err();
        assert!(error.to_string().contains("another XMage Rust window"));
        assert_eq!(std::fs::read(database)?, b"still in use");
        assert!(!layout.catalogue.join("catalogue.sqlite3").exists());
        Ok(())
    }

    #[test]
    fn an_old_install_moves_into_a_layout() -> Result<()> {
        let old = tempfile::tempdir()?;
        for name in ["catalogue.sqlite3", "pictures.sqlite3"] {
            let database = rusqlite::Connection::open(old.path().join(name))?;
            database.execute_batch(&format!(
                "PRAGMA journal_mode = WAL; CREATE TABLE marker (name TEXT); \
                 INSERT INTO marker VALUES ('{name}');"
            ))?;
        }
        std::fs::create_dir_all(old.path().join("draft-logs"))?;
        std::fs::write(old.path().join("draft-logs/one.draft"), b"d")?;
        let new = tempfile::tempdir()?;
        let layout = Layout::under(new.path());
        move_if_idle(old.path(), &layout, false)?;
        for (folder, name) in [
            (&layout.catalogue, "catalogue.sqlite3"),
            (&layout.pictures, "pictures.sqlite3"),
        ] {
            let database = rusqlite::Connection::open(folder.join(name))?;
            let marker: String =
                database.query_row("SELECT name FROM marker", [], |row| row.get(0))?;
            assert_eq!(marker, name, "moved whole, its log folded in");
        }
        assert_eq!(std::fs::read(layout.logs.join("one.draft"))?, b"d");
        assert!(!old.path().join("catalogue.sqlite3").exists());
        assert!(!old.path().join("catalogue.sqlite3-wal").exists());
        assert!(
            !old.path().join("draft-logs").exists(),
            "emptied and removed"
        );
        // Back again, as when the moved catalogue won't open.
        move_back(old.path(), &layout);
        assert!(old.path().join("catalogue.sqlite3").is_file());
        assert!(old.path().join("draft-logs/one.draft").is_file());
        Ok(())
    }

    #[test]
    fn a_failed_move_puts_back_what_moved() -> Result<()> {
        let old = tempfile::tempdir()?;
        rusqlite::Connection::open(old.path().join("catalogue.sqlite3"))?
            .execute_batch("CREATE TABLE marker (name TEXT);")?;
        std::fs::create_dir_all(old.path().join("draft-logs"))?;
        std::fs::write(old.path().join("draft-logs/one.draft"), b"d")?;
        let new = tempfile::tempdir()?;
        let layout = Layout::under(new.path());
        // A draft log of that name is there already: the move stops.
        std::fs::create_dir_all(&layout.logs)?;
        std::fs::write(layout.logs.join("one.draft"), b"other")?;
        assert!(move_if_idle(old.path(), &layout, false).is_err());
        assert!(old.path().join("catalogue.sqlite3").is_file(), "put back");
        assert!(!layout.catalogue.join("catalogue.sqlite3").exists());
        Ok(())
    }

    #[test]
    fn a_folder_move_takes_only_the_folders_own_files() -> Result<()> {
        let old = tempfile::tempdir()?;
        let decks = old.path().join("decks");
        std::fs::create_dir_all(decks.join("modern"))?;
        std::fs::write(decks.join("Tron.dck"), b"deck")?;
        std::fs::write(decks.join("modern/Burn.DEK"), b"deck")?;
        std::fs::write(decks.join("notes.docx"), b"not a deck")?;
        std::fs::create_dir_all(decks.join("photos"))?;
        std::fs::write(decks.join("photos/cat.jpg"), b"not a deck")?;
        let new = tempfile::tempdir()?;
        let to = new.path().join("decks");
        move_contents(Place::Decks, &decks, &to)?;
        assert!(to.join("Tron.dck").is_file());
        assert!(to.join("modern/Burn.DEK").is_file());
        assert!(!decks.join("modern").exists(), "the emptied folder goes");
        assert!(decks.join("notes.docx").is_file(), "other files stay");
        assert!(decks.join("photos/cat.jpg").is_file());
        assert!(
            !to.join("photos").exists(),
            "no folder made for files that stay"
        );
        // Replays and draft logs take only their own kind.
        assert!(Place::Replays.holds(Path::new("a.xreplay")));
        assert!(!Place::Replays.holds(Path::new("a.dck")));
        assert!(Place::Logs.holds(Path::new("Draft_1.DRAFT")));
        assert!(!Place::Logs.holds(Path::new("server.log")));
        assert!(Place::Logs.holds(Path::new("20261209_140512_Two Player Duel_1.html")));
        assert!(Place::Logs.holds(Path::new("json/game-1.json")));
        assert!(Place::Logs.holds(Path::new("20261209_142247_limited.dck")));
        // A shared folder's other files stay.
        assert!(!Place::Logs.holds(Path::new("My deck.dck")));
        assert!(!Place::Logs.holds(Path::new("20261209_142247_mine.dck")));
        assert!(!Place::Logs.holds(Path::new("index.html")));
        assert!(!Place::Logs.holds(Path::new("settings.json")));
        assert!(!Place::Logs.holds(Path::new("json/notes.json")));
        Ok(())
    }

    #[test]
    fn a_folder_move_refuses_a_folder_inside_itself() -> Result<()> {
        let old = tempfile::tempdir()?;
        std::fs::write(old.path().join("a.xreplay"), b"r")?;
        let error = move_contents(Place::Replays, old.path(), &old.path().join("new"))
            .expect_err("a folder inside the old one");
        assert!(error.to_string().contains("choose a folder outside it"));
        assert!(old.path().join("a.xreplay").is_file());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_move_never_follows_links() -> Result<()> {
        let outside = tempfile::tempdir()?;
        std::fs::write(outside.path().join("elsewhere.dck"), b"someone else's")?;
        std::fs::create_dir_all(outside.path().join("empty"))?;
        let old = tempfile::tempdir()?;
        std::os::unix::fs::symlink(outside.path(), old.path().join("linked"))?;
        std::os::unix::fs::symlink(
            outside.path().join("elsewhere.dck"),
            old.path().join("link.dck"),
        )?;
        std::fs::write(old.path().join("mine.dck"), b"deck")?;
        let new = tempfile::tempdir()?;
        move_contents(Place::Decks, old.path(), new.path())?;
        assert!(new.path().join("mine.dck").is_file());
        assert!(outside.path().join("elsewhere.dck").is_file(), "not moved");
        assert!(
            outside.path().join("empty").is_dir(),
            "not removed through the link"
        );
        assert!(!new.path().join("linked").exists());
        assert!(!new.path().join("link.dck").exists());
        assert!(
            old.path().join("link.dck").is_symlink(),
            "the link itself stays"
        );
        Ok(())
    }

    #[test]
    fn data_dir_keeps_a_pointers_layout() -> Result<()> {
        let _pointers = POINTER_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let home = tempfile::tempdir()?;
        let layout = Layout::under(home.path());
        write_pointer(&layout)?;
        assert_eq!(
            data_dir(home.path()),
            (home.path().to_owned(), layout.catalogue.clone())
        );
        assert_eq!(
            data_dir(&layout.catalogue),
            (home.path().to_owned(), layout.catalogue.clone())
        );
        let plain = tempfile::tempdir()?;
        assert_eq!(
            data_dir(plain.path()),
            (plain.path().to_owned(), plain.path().to_owned())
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
