//! Preferences → Cards and folders (its folders): where the client keeps each kind of file, each with Open folder and
//! Choose folder…. Decks, draft logs and replays change at once, their files moved there or
//! the folder used as it is (as the stock client's own decks folder); the catalogue and the
//! downloaded pictures are copied and used from the next start.
use std::path::PathBuf;

use eframe::egui::{self, RichText};

use crate::locations::Place;
use crate::native_file::{self, Answer, Pending};
use crate::preferences_ui::Change;
use crate::theme;

/// The folders as they are now, measured when Preferences opens.
#[derive(Clone, Debug, Default)]
pub struct FoldersNow {
    pub catalogue: PathBuf,
    pub places: Vec<(Place, PathBuf)>,
    /// Where the pictures go from the next start, when chosen.
    pub next_pictures: Option<PathBuf>,
    /// Where the catalogue goes from the next start, when chosen.
    pub next_catalogue: Option<PathBuf>,
    /// A copy under way.
    pub busy: bool,
    /// The stock XMage client's picture folder in use, read only.
    pub stock: Option<PathBuf>,
    /// What the last change did, or why it couldn't.
    pub notice: Option<(String, egui::Color32)>,
}

/// What a folder row's Choose folder… is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Catalogue,
    Place(Place),
    Stock,
}

#[derive(Default)]
pub struct FoldersState {
    picking: Option<(Target, Pending)>,
    /// A folder chosen for decks, draft logs or replays, waiting for move or use.
    asking: Option<(Place, PathBuf)>,
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut FoldersState,
    now: Option<&FoldersNow>,
) -> Option<Change> {
    let mut change = None;
    ui.label(
        "Where the client keeps its files. Decks, draft logs and replays change at once; the \
         catalogue and the downloaded pictures are copied and used from the next start.",
    );
    ui.add_space(8.0);
    let Some(now) = now else {
        ui.spinner();
        return None;
    };
    if let Some((notice, colour)) = &now.notice {
        ui.colored_label(*colour, notice);
        ui.add_space(6.0);
    }
    let idle = state.picking.is_none() && state.asking.is_none() && !now.busy;
    let mut rows: Vec<(Target, &str, PathBuf)> = vec![(
        Target::Catalogue,
        "Catalogue and settings",
        now.catalogue.clone(),
    )];
    rows.extend(
        now.places
            .iter()
            .map(|(place, folder)| (Target::Place(*place), place.label(), folder.clone())),
    );
    egui::Grid::new("folders")
        .num_columns(4)
        .spacing([14.0, 10.0])
        .show(ui, |ui| {
            for (target, label, folder) in rows {
                ui.label(label);
                ui.label(RichText::new(folder.display().to_string()).monospace());
                if ui.button("Open folder").clicked() {
                    change = Some(Change::OpenFolder(folder.clone()));
                }
                let hover = match target {
                    Target::Catalogue => {
                        "The catalogue with your settings and game history is copied there and \
                         used from the next start; the copy here is removed then."
                    }
                    Target::Place(Place::Pictures) => {
                        "The pictures are copied there and used from the next start; the copy \
                         here is removed then. Choose a folder on this computer: the file can \
                         be damaged on a network share."
                    }
                    Target::Place(_) => {
                        "Move the files there, or use that folder as it is, such as the stock \
                         XMage client's own decks folder."
                    }
                    Target::Stock => "",
                };
                if ui
                    .add_enabled(idle, egui::Button::new("Choose folder…"))
                    .on_hover_text(hover)
                    .clicked()
                {
                    state.picking = Some((
                        target,
                        native_file::folder(
                            ui.ctx(),
                            &format!("Choose a folder for {}", label.to_lowercase()),
                        ),
                    ));
                }
                ui.end_row();
            }
            stock_row(ui, state, now, idle, &mut change);
        });
    if now.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Copying…");
        });
    }
    for (what, next) in [
        ("the catalogue", &now.next_catalogue),
        ("the pictures", &now.next_pictures),
    ] {
        if let Some(next) = next {
            ui.colored_label(
                theme::palette().accent,
                format!(
                    "From the next start, {what} are kept in {}. Restart the client to use \
                     them there.",
                    next.display()
                ),
            );
        }
    }
    if let Some((target, pending)) = &state.picking {
        match pending.answer() {
            Answer::Waiting => {}
            Answer::Cancelled => state.picking = None,
            Answer::Chosen(folder) => {
                match *target {
                    Target::Catalogue => change = Some(Change::CatalogueFolder(folder)),
                    Target::Place(Place::Pictures) => change = Some(Change::PictureFolder(folder)),
                    Target::Place(place) => state.asking = Some((place, folder)),
                    Target::Stock => change = Some(Change::StockPictures(Some(folder))),
                }
                state.picking = None;
            }
        }
    }
    if let Some((place, folder)) = state.asking.clone() {
        let modal = crate::theme::modal(ui.ctx(), egui::Id::new("folder-move-or-use"), |ui| {
            crate::theme::dialog_heading(ui, place.label());
            ui.label(format!(
                "Move the {} files there, or use {} as it is?",
                place.label().to_lowercase(),
                folder.display()
            ));
            ui.weak(format!(
                "Only the {} themselves move; any other files, and links to other folders, \
                 stay where they are.",
                place.label().to_lowercase()
            ));
            ui.horizontal(|ui| {
                (
                    ui.add(theme::primary("Move them there")).clicked(),
                    ui.button("Use that folder").clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        match modal.inner {
            (true, _, _) => {
                change = Some(Change::FolderMove(place, folder));
                state.asking = None;
            }
            (_, true, _) => {
                change = Some(Change::FolderUse(place, folder));
                state.asking = None;
            }
            (_, _, true) => state.asking = None,
            _ if modal.should_close() => state.asking = None,
            _ => {}
        }
    }
    change
}

/// The stock XMage client's picture folder: its pictures show before any download, and it is
/// only read, never written.
fn stock_row(
    ui: &mut egui::Ui,
    state: &mut FoldersState,
    now: &FoldersNow,
    idle: bool,
    change: &mut Option<Change>,
) {
    ui.label("Stock XMage pictures");
    match &now.stock {
        Some(folder) => {
            ui.label(RichText::new(folder.display().to_string()).monospace());
        }
        None => {
            ui.weak("None (read only: its set zips and folders, never written to)");
        }
    }
    // The same columns as the other rows: Open folder, then Choose folder… (with Stop using
    // beside it, in the last column, which may grow).
    match &now.stock {
        Some(folder) => {
            if ui.button("Open folder").clicked() {
                *change = Some(Change::OpenFolder(folder.clone()));
            }
        }
        None => {
            ui.label("");
        }
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(idle, egui::Button::new("Choose folder…"))
            .on_hover_text(
                "The stock client's picture folder (mage-client/plugins/images, or the XMage \
                 folder itself): its pictures show here before any download, and the download \
                 dialog leaves them out. The client only reads that folder; new downloads go to \
                 its own pictures.",
            )
            .clicked()
        {
            state.picking = Some((
                Target::Stock,
                native_file::folder(ui.ctx(), "Choose the stock XMage client's picture folder"),
            ));
        }
        if now.stock.is_some()
            && ui
                .add_enabled(idle, egui::Button::new("Stop using"))
                .clicked()
        {
            *change = Some(Change::StockPictures(None));
        }
    });
    ui.end_row();
}
