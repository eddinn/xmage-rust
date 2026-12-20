//! The system's own open and save dialogs: Explorer's on Windows, Finder's on macOS, and the
//! desktop portal's (or zenity's) on Linux.
//!
//! A screen asks with [`open`] or [`save`] and keeps the [`Pending`] it gets back until the
//! answer comes. At the end of each frame the app calls [`show`], which opens the waiting
//! dialogs with the app window as their parent so they stay on top of it. The dialog runs
//! beside the app, which keeps drawing; the answer arrives on a channel and wakes the app.
//! Where Linux has neither the portal nor zenity, a typed path stands in for the dialog.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

use eframe::egui;

use crate::deck::local_path;
use crate::theme;

/// A file type the dialog offers: its name and its extensions without the dot.
pub type Filter = (&'static str, &'static [&'static str]);

pub const DECK_FILES: Filter = ("XMage deck", &["dck"]);
pub const TEXT_FILES: Filter = ("Text file", &["txt"]);

enum Kind {
    Open,
    /// Save, suggesting this file name.
    Save(String),
    Folder,
}

struct Request {
    title: String,
    filters: Vec<Filter>,
    kind: Kind,
    /// Where the dialog opens, ahead of the folder of the last file chosen.
    start: Option<PathBuf>,
    answer: mpsc::Sender<Option<PathBuf>>,
}

/// A path typed by hand, where no system dialog exists.
struct Typed {
    request: Request,
    /// Only raise the path field over the dialog that opened it.
    parent: Option<egui::LayerId>,
    path: String,
    error: Option<String>,
    /// A file to save over that the player was told exists: chosen again, it is replaced.
    warned: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    waiting: Vec<Request>,
    typed: Option<Typed>,
    /// The folder of the last file chosen, where the next dialog opens.
    folder: Option<PathBuf>,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<State>>);

impl Shared {
    fn of(context: &egui::Context) -> Self {
        context.data_mut(|data| {
            data.get_temp_mut_or_default::<Shared>(egui::Id::new("native-file-dialogs"))
                .clone()
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A dialog that's open or about to open.
pub struct Pending(mpsc::Receiver<Option<PathBuf>>);

pub enum Answer {
    Waiting,
    Cancelled,
    Chosen(PathBuf),
}

impl Pending {
    /// The person's answer once they've given it. Each answer comes once.
    pub fn answer(&self) -> Answer {
        match self.0.try_recv() {
            Ok(Some(path)) => Answer::Chosen(path),
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => Answer::Cancelled,
            Err(mpsc::TryRecvError::Empty) => Answer::Waiting,
        }
    }
}

/// Asks the person for a file to open.
pub fn open(context: &egui::Context, title: &str, filters: &[Filter]) -> Pending {
    ask(context, title, filters, Kind::Open, None)
}

/// Asks the person for a file to open, the dialog opening in `start`.
pub fn open_in(context: &egui::Context, title: &str, filters: &[Filter], start: &Path) -> Pending {
    ask(context, title, filters, Kind::Open, Some(start))
}

/// Asks the person for a folder.
pub fn folder(context: &egui::Context, title: &str) -> Pending {
    ask(context, title, &[], Kind::Folder, None)
}

/// Asks the person where to save a file, suggesting `file_name`.
pub fn save(context: &egui::Context, title: &str, filters: &[Filter], file_name: &str) -> Pending {
    ask(
        context,
        title,
        filters,
        Kind::Save(file_name.to_owned()),
        None,
    )
}

/// Asks the person where to save a file, suggesting `file_name` in `start`.
pub fn save_in(
    context: &egui::Context,
    title: &str,
    filters: &[Filter],
    file_name: &str,
    start: &Path,
) -> Pending {
    ask(
        context,
        title,
        filters,
        Kind::Save(file_name.to_owned()),
        Some(start),
    )
}

fn ask(
    context: &egui::Context,
    title: &str,
    filters: &[Filter],
    kind: Kind,
    start: Option<&Path>,
) -> Pending {
    let (answer, receiver) = mpsc::channel();
    Shared::of(context).lock().waiting.push(Request {
        title: title.to_owned(),
        filters: filters.to_vec(),
        kind,
        start: start.map(Path::to_path_buf),
        answer,
    });
    context.request_repaint();
    Pending(receiver)
}

/// A name for a file made from free text, such as a deck name, without the characters file
/// systems refuse.
pub fn file_name(text: &str, extension: &str) -> String {
    let name: String = text
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let name = if name.is_empty() { "deck" } else { name };
    format!("{name}.{extension}")
}

/// Opens the dialogs screens asked for, and draws a typed path where there's no system dialog.
pub fn show(context: &egui::Context, parent: &eframe::Frame) {
    let shared = Shared::of(context);
    let mut state = shared.lock();
    for request in std::mem::take(&mut state.waiting) {
        if !system_dialogs() {
            if state.typed.is_none() {
                let folder = request.start.as_ref().or(state.folder.as_ref());
                let path = match &request.kind {
                    Kind::Open | Kind::Folder => String::new(),
                    Kind::Save(name) => folder.map_or_else(
                        || name.clone(),
                        |folder| folder.join(name).display().to_string(),
                    ),
                };
                state.typed = Some(Typed {
                    request,
                    parent: context.memory(|memory| memory.top_modal_layer()),
                    path,
                    error: None,
                    warned: None,
                });
            }
            // A second request while one is typed is dropped, which answers it as cancelled.
            continue;
        }
        let folder = request.start.clone().or_else(|| state.folder.clone());
        spawn(context, &shared, folder.as_deref(), request, parent);
    }
    if let Some(mut typed) = state.typed.take() {
        drop(state);
        if let Some(answer) = typed_path(context, &mut typed) {
            if let Some(folder) = answer.as_deref().and_then(Path::parent) {
                shared.lock().folder = Some(folder.to_path_buf());
            }
            let _ = typed.request.answer.send(answer);
        } else {
            shared.lock().typed = Some(typed);
        }
    }
}

type Chosen = Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

/// Opens one system dialog. It starts here, on the app's thread, as macOS wants, and a worker
/// waits for the answer.
fn spawn(
    context: &egui::Context,
    shared: &Shared,
    folder: Option<&Path>,
    request: Request,
    parent: &eframe::Frame,
) {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(&request.title)
        .set_parent(parent);
    for (name, extensions) in &request.filters {
        dialog = dialog.add_filter(*name, extensions);
    }
    if let Some(folder) = folder {
        dialog = dialog.set_directory(folder);
    }
    let chosen: Chosen = match request.kind {
        Kind::Open => Box::pin(dialog.pick_file()),
        Kind::Folder => Box::pin(dialog.pick_folder()),
        Kind::Save(name) => Box::pin(dialog.set_file_name(name).save_file()),
    };
    let context = context.clone();
    let shared = shared.clone();
    let answer = request.answer;
    // If the worker can't start, the dropped sender answers the screen as cancelled.
    let _ = std::thread::Builder::new()
        .name("file-dialog".into())
        .spawn(move || {
            let path = pollster::block_on(chosen).map(|file| file.path().to_path_buf());
            if let Some(folder) = path.as_deref().and_then(Path::parent) {
                shared.lock().folder = Some(folder.to_path_buf());
            }
            let _ = answer.send(path);
            context.request_repaint();
        });
}

/// Whether the system can show file dialogs. Windows and macOS always can. Linux needs the
/// desktop portal, which D-Bus starts on demand from its service file, or zenity.
/// Tests never open one: the test harness draws the app as it runs, and a system dialog would
/// open on the desktop of whoever runs them (dozens on the owner's screen, 2026-12-08); they
/// get the typed path instead.
fn system_dialogs() -> bool {
    if cfg!(test) {
        return false;
    }
    if !cfg!(target_os = "linux") {
        return true;
    }
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let mut data = var("XDG_DATA_DIRS")
            .map(|dirs| std::env::split_paths(&dirs).collect::<Vec<_>>())
            .unwrap_or_else(|| vec!["/usr/local/share".into(), "/usr/share".into()]);
        if let Some(home) = var("XDG_DATA_HOME") {
            data.push(home.into());
        } else if let Some(home) = var("HOME") {
            data.push(PathBuf::from(home).join(".local/share"));
        }
        let portal = data.iter().any(|dir| {
            dir.join("dbus-1/services/org.freedesktop.portal.Desktop.service")
                .is_file()
        });
        let zenity = var("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join("zenity").is_file())
        });
        portal || zenity
    })
}

/// At small zoom a slash can extend a pixel past the cursor. Reserve that pixel
/// on every wrapped row, including a continuation that starts with a separator.
/// Offset the rows themselves so cursor hit testing follows the visible glyphs.
fn wrapped_path(ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32) -> Arc<egui::Galley> {
    let ppp = ui.pixels_per_point();
    let inset = if ppp < 0.5 { 1.0 / ppp } else { 0.0 };
    // One pixel on the left, two on the right for overhang and rounding.
    let job = egui::text::LayoutJob::simple(
        text.as_str().to_owned(),
        egui::FontSelection::default().resolve(ui.style()),
        ui.visuals().widgets.inactive.text_color(),
        (width - 3.0 * inset).max(0.0),
    );
    let mut galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    if inset > 0.0 {
        let shifted = Arc::make_mut(&mut galley);
        // The themed minimum field height only protects the first line. Keep the
        // final wrapped baseline clear of the lower edge when snapping to pixels.
        let offset = egui::Vec2::splat(inset);
        for row in &mut shifted.rows {
            row.pos += offset;
        }
        shifted.rect.max += egui::vec2(inset, 2.0 * inset);
        shifted.mesh_bounds = shifted.mesh_bounds.translate(offset);
    }
    galley
}

/// The typed stand-in. Returns the answer once there is one.
fn typed_path(context: &egui::Context, typed: &mut Typed) -> Option<Option<PathBuf>> {
    let id = egui::Id::new("typed-file-path");
    if let Some(parent) = typed.parent {
        crate::theme::above_modal(context, parent, id);
    }
    let modal = crate::theme::modal(context, id, |ui| {
        ui.set_width(crate::theme::dialog_width(ui, 495.0));
        crate::theme::dialog_heading(ui, &typed.request.title);
        ui.label(
            egui::RichText::new(
                "No system file dialog was found. Install xdg-desktop-portal or zenity to \
                 browse for files, or type the file's path.",
            )
            .color(theme::palette().muted),
        );
        ui.add_space(4.0);
        // A long path wraps, so the file's name at its end stays in view; the field is still
        // one line to type in, and Enter still saves.
        let field = ui.add(
            crate::theme::singleline(ui, &mut typed.path)
                .layouter(&mut wrapped_path)
                .hint_text(match typed.request.kind {
                    Kind::Open => "/path/to/file",
                    Kind::Save(_) => "/path/to/new-file",
                    Kind::Folder => "/path/to/folder",
                })
                .desired_width(480.0),
        );
        if let Some(error) = &typed.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(7.0);
        ui.horizontal(|ui| {
            let ready = !typed.path.trim().is_empty();
            let verb = match typed.request.kind {
                Kind::Open => "Open",
                Kind::Save(_) => "Save",
                Kind::Folder => "Choose",
            };
            let submit = ui.add_enabled(ready, egui::Button::new(verb)).clicked()
                || (ready
                    && field.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            (submit, ui.button("Cancel").clicked())
        })
        .inner
    });
    let (submit, cancel) = modal.inner;
    if cancel || modal.should_close() {
        return Some(None);
    }
    if !submit {
        return None;
    }
    match local_path(&typed.path) {
        Ok(path) => checked(typed, path).map(Some),
        Err(error) => {
            typed.error = Some(format!("{error:#}"));
            None
        }
    }
}

/// The typed path, when it fits the request: a file to open, a folder, or a file to save that
/// doesn't exist yet or that the player chose again after being told it does, as system
/// dialogs ask before replacing one. Otherwise None, with the reason shown.
fn checked(typed: &mut Typed, path: PathBuf) -> Option<PathBuf> {
    match typed.request.kind {
        Kind::Open if !path.is_file() => {
            typed.error = Some(format!("{} isn't a file", path.display()));
            None
        }
        Kind::Folder if !path.is_dir() => {
            typed.error = Some(format!("{} isn't a folder", path.display()));
            None
        }
        Kind::Save(_) if path.exists() && typed.warned.as_ref() != Some(&path) => {
            typed.error = Some(format!(
                "{} exists already. Choose Save again to replace it.",
                path.display()
            ));
            typed.warned = Some(path);
            None
        }
        _ => Some(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_paths_keep_every_row_inside_the_field_at_small_zoom() {
        let context = egui::Context::default();
        context.set_zoom_factor(0.7 * 1120.0 / 1920.0);
        let path = "/private/var/folders/ab/long-temporary-path-/0/T/project/decks/A deck of long names.dck".to_owned();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(ui.pixels_per_point() < 0.5);
                let mut wrapped_slash = false;
                for width in (180..=480).step_by(5).map(|w| w as f32) {
                    let layout = wrapped_path(ui, &path, width);
                    assert!(layout.rows.len() > 1);
                    assert_eq!(layout.text(), path);
                    wrapped_slash |= layout.rows[1..]
                        .iter()
                        .any(|row| row.text().starts_with('/'));
                    for row in &layout.rows {
                        let ink = row.visuals.mesh_bounds.translate(row.pos.to_vec2());
                        assert!(
                            ink.left() >= 0.0 && ink.right() <= width,
                            "{ink:?} at {width}"
                        );
                        assert!(
                            ink.top() >= 0.0 && ink.bottom() <= layout.rect.bottom(),
                            "{ink:?}"
                        );
                    }
                }
                assert!(
                    wrapped_slash,
                    "expected a wrapped row to start with a slash"
                );
            });
        });
    }

    #[test]
    fn file_names_drop_what_file_systems_refuse() {
        assert_eq!(file_name("Mono Red", "dck"), "Mono Red.dck");
        assert_eq!(file_name("R/G: Aggro?", "dck"), "R-G- Aggro-.dck");
        assert_eq!(file_name("  ..  ", "dck"), "deck.dck");
        assert_eq!(file_name("Tabs\tand\nlines", "txt"), "Tabs-and-lines.txt");
    }

    #[test]
    fn a_typed_file_to_save_over_is_replaced_only_when_chosen_again() {
        let folder = tempfile::tempdir().unwrap();
        let existing = folder.path().join("Tron.dck");
        std::fs::write(&existing, "4 [M10:146] Lightning Bolt").unwrap();
        let context = egui::Context::default();
        let _pending = save(&context, "Export", &[DECK_FILES], "Tron.dck");
        let request = Shared::of(&context).lock().waiting.pop().expect("queued");
        let mut typed = Typed {
            request,
            parent: None,
            path: String::new(),
            error: None,
            warned: None,
        };
        let new = folder.path().join("New.dck");
        assert_eq!(checked(&mut typed, new.clone()), Some(new));
        assert_eq!(checked(&mut typed, existing.clone()), None, "told first");
        assert!(
            typed
                .error
                .as_deref()
                .is_some_and(|error| error.contains("exists"))
        );
        assert_eq!(checked(&mut typed, existing.clone()), Some(existing));
    }

    #[test]
    fn a_new_confirmation_stays_above_the_file_prompt() {
        let context = egui::Context::default();
        let create = egui::Id::new("create tournament");
        let exit = egui::Id::new("confirm disconnect");
        let _pending = open(&context, "Choose cube", &[DECK_FILES]);
        let request = Shared::of(&context).lock().waiting.pop().unwrap();
        let mut typed = Typed {
            request,
            parent: Some(egui::LayerId::new(egui::Order::Foreground, create)),
            path: String::new(),
            error: None,
            warned: None,
        };
        for frame in 0..12 {
            let _ = context.run(egui::RawInput::default(), |ctx| {
                crate::theme::note_pass(ctx);
                crate::theme::modal(ctx, create, |ui| ui.label("Create tournament"));
                if frame >= 6 {
                    crate::theme::modal(ctx, exit, |ui| ui.label("Disconnect?"));
                }
                if frame >= 3 {
                    assert!(typed_path(ctx, &mut typed).is_none());
                }
            });
        }
        assert_eq!(context.memory(|m| m.top_modal_layer()).unwrap().id, exit);
    }

    #[test]
    fn answers_come_once_and_a_dropped_dialog_is_cancelled() {
        let context = egui::Context::default();
        let pending = open(&context, "Import", &[DECK_FILES]);
        assert!(matches!(pending.answer(), Answer::Waiting));
        let request = Shared::of(&context).lock().waiting.pop().expect("queued");
        assert_eq!(request.filters, vec![DECK_FILES]);
        request
            .answer
            .send(Some(PathBuf::from("deck.dck")))
            .expect("open");
        assert!(matches!(pending.answer(), Answer::Chosen(path) if path == Path::new("deck.dck")));
        drop(request);
        assert!(matches!(pending.answer(), Answer::Cancelled));
    }
}
