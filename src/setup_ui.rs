//! The first start's question: where the client keeps its files. It suggests the program's own
//! folder (portable, as the stock client keeps everything in its folder), offers the user's data
//! folder or any other, and lists the folders it will make, each changeable. An install from
//! before keeps its folder unless another is chosen, and then moves there.
use crate::theme::ShowScroll;
use std::path::PathBuf;

use eframe::egui::{self, RichText};

use crate::locations::{self, Layout, Place};
use crate::native_file::{self, Answer, Pending};
use crate::theme;

/// Where the folders go, as the screen offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Home {
    /// An install from before stays where it is.
    Keep,
    Program,
    User,
    Other,
}

pub struct SetupScreen {
    /// An install from before, in this folder.
    existing: Option<PathBuf>,
    /// A catalogue a pointer named that isn't there now.
    missing: Option<PathBuf>,
    /// Whether the client may write beside the program, probed once.
    program_writable: bool,
    home: Home,
    /// The chosen folder for Other.
    other: Option<PathBuf>,
    /// The catalogue of XMage Rust's files already in the Other folder, used as they are.
    adopt: Option<PathBuf>,
    layout: Layout,
    /// A folder picker open for the home (None) or one of the folders.
    picking: Option<(Option<Place>, Pending)>,
    pub error: Option<String>,
}

/// What the screen settled on.
#[derive(Clone)]
pub struct Chosen {
    pub layout: Layout,
    /// An install from before to move into the layout.
    pub move_from: Option<PathBuf>,
    /// The layout's home holds XMage Rust's files already, used as they are.
    pub adopt: bool,
}

impl SetupScreen {
    pub fn new(existing: Option<PathBuf>, missing: Option<PathBuf>) -> Self {
        let program_writable = locations::program_folder()
            .as_deref()
            .is_some_and(locations::writable);
        let (home, layout) = match &existing {
            Some(folder) => (
                Home::Keep,
                existing_layout(folder, Layout::one_folder(folder)),
            ),
            None => match locations::program_folder().filter(|_| program_writable) {
                Some(folder) => (Home::Program, Layout::under(&folder)),
                None => (
                    Home::User,
                    Layout::under(&locations::user_folder().unwrap_or_else(|_| PathBuf::from("."))),
                ),
            },
        };
        Self {
            existing,
            missing,
            program_writable,
            home,
            other: None,
            adopt: None,
            layout,
            picking: None,
            error: None,
        }
    }

    fn home_folder(&self, home: Home) -> Option<PathBuf> {
        match home {
            Home::Keep => self.existing.clone(),
            Home::Program => locations::program_folder(),
            Home::User => locations::user_folder().ok(),
            Home::Other => self.other.clone(),
        }
    }

    fn choose_home(&mut self, home: Home) {
        self.home = home;
        if let Some(folder) = self.home_folder(home) {
            self.layout = match (home, &self.existing) {
                (Home::Keep, Some(existing)) => {
                    existing_layout(existing, Layout::one_folder(existing))
                }
                (_, Some(existing)) => existing_layout(existing, Layout::under(&folder)),
                _ => Layout::under(&folder),
            };
        }
    }

    /// Draws the screen; the choice once the player continues.
    pub fn show(&mut self, context: &egui::Context) -> Option<Chosen> {
        self.poll_picker();
        let mut chosen = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::palette().background)
                    .inner_margin(egui::Margin::same(32)),
            )
            .show(context, |ui| {
                egui::ScrollArea::vertical().scroll_source(crate::theme::SCROLL).show_scroll(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(760.0));
                    ui.heading("Welcome to XMage Rust");
                    ui.add_space(6.0);
                    if let Some(missing) = &self.missing {
                        ui.colored_label(
                            theme::palette().warning,
                            format!(
                                "The catalogue was in {} and isn't there now: a drive \
                                 unplugged, or the folder moved without it. Plug the drive \
                                 in and start again, or choose where to begin anew.",
                                missing.display()
                            ),
                        );
                        ui.add_space(6.0);
                    }
                    ui.label(if self.existing.is_some() {
                        "This version keeps its files in folders of their own, which you can \
                         place anywhere. Your files are where they were; keep them there, or \
                         choose a new place and they move."
                    } else {
                        "Where should the client keep its files? It makes the folders below \
                         there. Beside the program, everything stays in one folder you can \
                         move or copy, as the stock XMage client keeps its own."
                    });
                    ui.add_space(12.0);
                    self.home_choices(ui);
                    ui.add_space(14.0);
                    if self.home == Home::Other && self.adopt.is_some() {
                        ui.colored_label(
                            theme::palette().accent,
                            "XMage Rust's files are there already: the client uses them as \
                             they are, with their folders, settings and decks. Change any \
                             folder later in Preferences, under Cards and folders.",
                        );
                    } else {
                        ui.label(RichText::new("The folders").strong());
                        ui.weak(
                            "Each can be changed now, and later in Preferences, under Cards and folders.",
                        );
                        ui.add_space(4.0);
                        self.folder_rows(ui);
                    }
                    ui.add_space(16.0);
                    if let Some(error) = &self.error {
                        ui.colored_label(theme::palette().danger, error);
                        ui.add_space(6.0);
                    }
                    let ready = self.picking.is_none() && self.home_folder(self.home).is_some();
                    let adopting = self.home == Home::Other && self.adopt.is_some();
                    let moving = self.existing.is_some() && self.home != Home::Keep && !adopting;
                    let label = if adopting {
                        "Use them and continue"
                    } else if moving {
                        "Move my files there and continue"
                    } else {
                        "Continue"
                    };
                    if ui.add_enabled(ready, theme::primary(label)).clicked() {
                        chosen = Some(Chosen {
                            layout: self.layout.clone(),
                            move_from: self.existing.clone().filter(|_| moving && !adopting),
                            adopt: adopting,
                        });
                    }
                    if moving {
                        ui.weak(
                            "The catalogue, its pictures and your draft logs move; on another \
                             drive that copies them first, which takes a while for many \
                             pictures.",
                        );
                    }
                });
            });
        chosen
    }

    fn home_choices(&mut self, ui: &mut egui::Ui) {
        let program = locations::program_folder();
        let program_writable = self.program_writable;
        let mut choices: Vec<(Home, String, Option<String>)> = Vec::new();
        if let Some(existing) = &self.existing {
            choices.push((
                Home::Keep,
                "Where they are now".to_owned(),
                Some(existing.display().to_string()),
            ));
        }
        if let Some(program) = &program {
            choices.push((
                Home::Program,
                "Beside the program".to_owned(),
                Some(if program_writable {
                    program.display().to_string()
                } else {
                    format!("{} (the client may not write there)", program.display())
                }),
            ));
        }
        // The user folder is offered unless the files are there now (then it is the first
        // choice already).
        let user = locations::user_folder().ok();
        if self.existing.is_none() || self.existing != user {
            choices.push((
                Home::User,
                "In my user folder".to_owned(),
                user.map(|folder| folder.display().to_string()),
            ));
        }
        choices.push((
            Home::Other,
            "Somewhere else…".to_owned(),
            self.other
                .as_ref()
                .map(|folder| folder.display().to_string()),
        ));
        for (home, label, detail) in choices {
            ui.horizontal_wrapped(|ui| {
                let enabled = home != Home::Program || program_writable;
                let picked = ui
                    .add_enabled(enabled, egui::RadioButton::new(self.home == home, label))
                    .clicked();
                if picked {
                    if home == Home::Other {
                        self.picking = Some((
                            None,
                            native_file::folder(
                                ui.ctx(),
                                "Choose where XMage Rust keeps its files",
                            ),
                        ));
                    } else {
                        self.choose_home(home);
                    }
                }
            });
            // The folder on a line of its own under its choice, wrapping as a long path needs.
            if let Some(detail) = detail {
                ui.indent(("setup-home-detail", home as u8), |ui| {
                    ui.add(egui::Label::new(RichText::new(detail).monospace().weak()).wrap());
                });
            }
        }
    }

    /// Each folder as a block, as Preferences shows them: its name, its path wrapping as a
    /// long one needs, and Choose… under it.
    fn folder_rows(&mut self, ui: &mut egui::Ui) {
        let path = |ui: &mut egui::Ui, folder: &std::path::Path| {
            ui.add(
                egui::Label::new(RichText::new(folder.display().to_string()).monospace()).wrap(),
            );
        };
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new("Catalogue and settings").strong());
            path(ui, &self.layout.catalogue);
            ui.add_space(8.0);
            for place in Place::ALL {
                ui.label(RichText::new(place.label()).strong());
                path(ui, self.layout.folder(place));
                if ui
                    .add_enabled(self.picking.is_none(), egui::Button::new("Choose…"))
                    .clicked()
                {
                    self.picking = Some((
                        Some(place),
                        native_file::folder(
                            ui.ctx(),
                            &format!("Choose a folder for {}", place.label().to_lowercase()),
                        ),
                    ));
                }
                ui.add_space(8.0);
            }
        });
    }

    fn poll_picker(&mut self) {
        let Some((place, pending)) = &self.picking else {
            return;
        };
        match pending.answer() {
            Answer::Waiting => {}
            Answer::Cancelled => self.picking = None,
            Answer::Chosen(folder) => {
                match place {
                    None => {
                        // A folder holding XMage Rust's files already (a pointer file with its
                        // catalogue) is used as it is.
                        self.adopt = locations::pointer_in(&folder)
                            .filter(|catalogue| catalogue.join("catalogue.sqlite3").is_file());
                        self.other = Some(folder);
                        self.choose_home(Home::Other);
                        if let Some(catalogue) = &self.adopt {
                            self.layout.catalogue.clone_from(catalogue);
                        }
                    }
                    Some(place) => *self.layout.folder_mut(*place) = folder,
                }
                self.picking = None;
            }
        }
    }
}

/// A layout for an install from before: its pictures stay in a folder of their own when it has
/// one (chosen under Preferences) and that folder is there now, wherever the rest goes.
fn existing_layout(existing: &std::path::Path, mut layout: Layout) -> Layout {
    if let Some(folder) =
        crate::catalogue::peek_picture_folder(existing).filter(|folder| folder.is_dir())
    {
        layout.pictures = folder;
    }
    layout
}

/// Makes the chosen folders, moves an install from before into them, opens the catalogue there
/// and keeps the folders in it, and only then writes the pointer file: a failure on the way
/// puts moved files back and leaves no pointer, so the next start asks again. Returns the
/// catalogue's folder.
pub fn apply(chosen: &Chosen) -> anyhow::Result<PathBuf> {
    let layout = &chosen.layout;
    if chosen.adopt {
        locations::adopt(&layout.home, &layout.catalogue)?;
        locations::set_home(&layout.home);
        return Ok(layout.catalogue.clone());
    }
    anyhow::ensure!(
        locations::writable(&layout.catalogue),
        "the client can't write in {}; choose another place",
        layout.catalogue.display()
    );
    if let Some(old) = &chosen.move_from {
        locations::move_one_folder(old, layout)?;
    }
    let opened = (|| -> anyhow::Result<()> {
        for place in Place::ALL {
            std::fs::create_dir_all(layout.folder(place))?;
        }
        locations::set_home(&layout.home);
        crate::catalogue::use_pictures_in(&layout.catalogue, &layout.pictures);
        let store = crate::catalogue::Store::open(&layout.catalogue)?;
        keep_folders(&store, layout)?;
        drop(store);
        locations::write_pointer(layout)
    })();
    if let Err(error) = opened {
        if let Some(old) = &chosen.move_from {
            locations::move_back(old, layout);
        }
        return Err(error);
    }
    Ok(layout.catalogue.clone())
}

/// Keeps the chosen folders in the newly opened catalogue.
pub fn keep_folders(store: &crate::catalogue::Store, layout: &Layout) -> anyhow::Result<()> {
    for place in Place::ALL {
        let folder = layout.folder(place);
        // Pictures beside the catalogue need no setting: that is their default.
        if place == Place::Pictures && folder == layout.catalogue.as_path() {
            continue;
        }
        store.set_folder(place, folder)?;
    }
    Ok(())
}
