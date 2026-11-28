//! Downloading a list of card pictures ahead of time, as the stock client's Download images
//! dialog does: choose a source and a list (all cards, a format, your decks, basic lands,
//! tokens or one set), see how many are not kept yet, and download them one at a time with
//! progress, stopping whenever you like. Pictures are kept in the catalogue, as the ones the
//! board downloads are.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use anyhow::Result;
use eframe::egui;

use crate::card_images;
use crate::catalogue::{self, PictureList, PictureSource, Store};
use crate::theme;

/// The lists the dialog offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListChoice {
    #[default]
    Decks,
    All,
    Standard,
    Pioneer,
    Modern,
    Legacy,
    Vintage,
    Pauper,
    Historic,
    Commander,
    BasicLands,
    Tokens,
    OneSet,
}

impl ListChoice {
    const ALL: [Self; 13] = [
        Self::Decks,
        Self::All,
        Self::Standard,
        Self::Pioneer,
        Self::Modern,
        Self::Legacy,
        Self::Vintage,
        Self::Pauper,
        Self::Historic,
        Self::Commander,
        Self::BasicLands,
        Self::Tokens,
        Self::OneSet,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Decks => "The cards in my decks",
            Self::All => "Every card (slow, many gigabytes)",
            Self::Standard => "Cards legal in Standard",
            Self::Pioneer => "Cards legal in Pioneer",
            Self::Modern => "Cards legal in Modern",
            Self::Legacy => "Cards legal in Legacy",
            Self::Vintage => "Cards legal in Vintage",
            Self::Pauper => "Cards legal in Pauper",
            Self::Historic => "Cards legal in Historic",
            Self::Commander => "Cards legal in Commander",
            Self::BasicLands => "Basic lands",
            Self::Tokens => "Tokens, emblems, planes and dungeons",
            Self::OneSet => "One set",
        }
    }

    fn list(self, set: Option<&str>) -> Option<PictureList> {
        Some(match self {
            Self::Decks => PictureList::Decks,
            Self::All => PictureList::All,
            Self::Standard => PictureList::Format("standard"),
            Self::Pioneer => PictureList::Format("pioneer"),
            Self::Modern => PictureList::Format("modern"),
            Self::Legacy => PictureList::Format("legacy"),
            Self::Vintage => PictureList::Format("vintage"),
            Self::Pauper => PictureList::Format("pauper"),
            Self::Historic => PictureList::Format("historic"),
            Self::Commander => PictureList::Format("commander"),
            Self::BasicLands => PictureList::BasicLands,
            Self::Tokens => PictureList::Tokens,
            Self::OneSet => PictureList::Set(set?.to_owned()),
        })
    }
}

/// About how large one picture is from each source, for the estimate before a download.
fn picture_bytes(source: &PictureSource) -> u64 {
    match source {
        PictureSource::ScryfallLarge => 190_000,
        PictureSource::ScryfallSmall => 13_000,
        PictureSource::Gatherer => 120_000,
        PictureSource::ScryfallNormal | PictureSource::Custom(_) => 95_000,
    }
}

/// A count with thousands apart: 20,525.
pub fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes.div_ceil(1_000)),
        1_000_000..1_000_000_000 => format!("{} MB", bytes.div_ceil(1_000_000)),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// A count of pictures: the list, the set, missing only, and the count or why it failed.
type Counted = (ListChoice, Option<String>, bool, Result<usize, String>);

pub struct DownloadDialog {
    source: PictureSource,
    choice: ListChoice,
    set: Option<String>,
    set_search: String,
    missing_only: bool,
    /// How many pictures the choice above covers, and for which choice it was counted.
    counted: Option<Counted>,
    /// What the last download did, shown until the next one starts.
    last: Option<String>,
}

impl DownloadDialog {
    pub fn new(source: PictureSource) -> Self {
        Self {
            source,
            choice: ListChoice::default(),
            set: None,
            set_search: String::new(),
            missing_only: true,
            counted: None,
            last: None,
        }
    }

    /// A download ended: say how it went, and count the list again.
    pub fn finished(&mut self, summary: String) {
        self.last = Some(summary);
        self.counted = None;
    }
}

/// What the dialog asks for this frame.
pub enum Outcome {
    Open,
    Close,
    Start {
        list: PictureList,
        source: PictureSource,
        missing_only: bool,
    },
    Stop,
}

/// A download in the background: how far it is, and a way to stop it.
pub struct Download {
    pub progress: Arc<Progress>,
    stop: Arc<AtomicBool>,
    started: Instant,
}

#[derive(Default)]
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    pub failed: AtomicUsize,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
}

impl Download {
    pub fn start(
        directory: PathBuf,
        list: PictureList,
        source: PictureSource,
        missing_only: bool,
        context: &egui::Context,
    ) -> Result<Self> {
        let progress = Arc::new(Progress::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopping, context) =
            (Arc::clone(&progress), Arc::clone(&stop), context.clone());
        thread::Builder::new()
            .name("picture-download".into())
            .spawn(move || {
                if let Err(error) = run(
                    &directory,
                    &list,
                    &source,
                    missing_only,
                    &shared,
                    &stopping,
                    &context,
                ) && let Ok(mut slot) = shared.error.lock()
                {
                    *slot = Some(format!("{error:#}"));
                }
                shared.finished.store(true, Ordering::Release);
                context.request_repaint();
            })?;
        Ok(Self {
            progress,
            stop,
            started: Instant::now(),
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn finished(&self) -> bool {
        self.progress.finished.load(Ordering::Acquire)
    }

    /// Whether it ended because Stop was pressed.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// "1,234 of 5,678 pictures" with the time left at the pace so far.
    pub fn status(&self) -> String {
        let total = self.progress.total.load(Ordering::Relaxed);
        let done = self.progress.done.load(Ordering::Relaxed);
        let failed = self.progress.failed.load(Ordering::Relaxed);
        let handled = done + failed;
        let mut text = format!("Pictures: {} of {}", grouped(handled), grouped(total));
        if handled > 20 && total > handled {
            let each = self.started.elapsed().as_secs_f64() / handled as f64;
            let left = (each * (total - handled) as f64 / 60.0).ceil();
            text.push_str(&format!(", about {left} min left"));
        }
        text
    }
}

fn run(
    directory: &std::path::Path,
    list: &PictureList,
    source: &PictureSource,
    missing_only: bool,
    progress: &Progress,
    stop: &AtomicBool,
    context: &egui::Context,
) -> Result<()> {
    let store = Store::open(directory)?;
    let arts = store.picture_list(list, missing_only)?;
    progress.total.store(arts.len(), Ordering::Relaxed);
    context.request_repaint();
    let mut last_fetch = None;
    for (index, art) in arts.iter().enumerate() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let fetched = catalogue::art_address(art, source).and_then(|(address, any_host)| {
            card_images::fetch(&address, any_host, &mut last_fetch)
        });
        match fetched {
            Some(bytes) if store.cache_art(art, &bytes).is_ok() => {
                progress.done.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                progress.failed.fetch_add(1, Ordering::Relaxed);
            }
        }
        if index % 5 == 0 {
            context.request_repaint();
        }
    }
    Ok(())
}

/// The dialog: source, list, the count and size to download, and the progress of a download
/// under way.
pub fn show(
    context: &egui::Context,
    dialog: &mut DownloadDialog,
    store: &Store,
    sets: &[(String, String)],
    running: Option<&Download>,
) -> Outcome {
    let mut outcome = Outcome::Open;
    let modal = egui::Modal::new(egui::Id::new("picture-download")).show(context, |ui| {
        ui.set_width(520.0);
        ui.heading("Download pictures");
        ui.weak(
            "Fetch a whole list of card pictures ahead of time, as the stock client's Download \
             images does. They are kept in the catalogue; cards on the table and in the \
             catalogue show them at once.",
        );
        ui.add_space(6.0);
        egui::Grid::new("picture-download-grid")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label("Pictures from");
                egui::ComboBox::from_id_salt("download-source")
                    .selected_text(dialog.source.label())
                    .width(330.0)
                    .show_ui(ui, |ui| {
                        let options = [
                            PictureSource::ScryfallNormal,
                            PictureSource::ScryfallLarge,
                            PictureSource::ScryfallSmall,
                            PictureSource::Gatherer,
                        ];
                        for option in options {
                            let selected = dialog.source == option;
                            if ui.selectable_label(selected, option.label()).clicked() {
                                dialog.source = option;
                            }
                        }
                        if let PictureSource::Custom(_) = &dialog.source {
                            let _ = ui.selectable_label(true, dialog.source.label());
                        }
                    });
                ui.end_row();
                ui.label("List");
                egui::ComboBox::from_id_salt("download-list")
                    .selected_text(dialog.choice.label())
                    .width(330.0)
                    .show_ui(ui, |ui| {
                        for choice in ListChoice::ALL {
                            ui.selectable_value(&mut dialog.choice, choice, choice.label());
                        }
                    });
                ui.end_row();
                if dialog.choice == ListChoice::OneSet {
                    ui.label("Set");
                    ui.vertical(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut dialog.set_search)
                                .hint_text("Find a set")
                                .desired_width(330.0),
                        );
                        let wanted = dialog.set_search.to_lowercase();
                        egui::ScrollArea::vertical()
                            .id_salt("download-sets")
                            .max_height(160.0)
                            .show(ui, |ui| {
                                for (code, name) in sets.iter().filter(|(code, name)| {
                                    wanted.is_empty()
                                        || name.to_lowercase().contains(&wanted)
                                        || code.to_lowercase() == wanted
                                }) {
                                    let selected = dialog.set.as_deref() == Some(code.as_str());
                                    if ui
                                        .selectable_label(selected, format!("{name} ({code})"))
                                        .clicked()
                                    {
                                        dialog.set = Some(code.clone());
                                    }
                                }
                            });
                    });
                    ui.end_row();
                }
                ui.label("");
                ui.checkbox(&mut dialog.missing_only, "Only pictures not kept yet")
                    .on_hover_text("Off, every picture of the list is downloaded again.");
                ui.end_row();
            });
        // Count once for each choice, as the stock dialog shows the missing images.
        let key = (dialog.choice, dialog.set.clone(), dialog.missing_only);
        let list = dialog.choice.list(dialog.set.as_deref());
        if running.is_none()
            && dialog
                .counted
                .as_ref()
                .is_none_or(|(choice, set, missing, _)| (*choice, set.clone(), *missing) != key)
        {
            let count = match &list {
                Some(list) => store
                    .picture_list(list, dialog.missing_only)
                    .map(|arts| arts.len())
                    .map_err(|error| format!("{error:#}")),
                None => Ok(0),
            };
            dialog.counted = Some((key.0, key.1, key.2, count));
        }
        ui.add_space(6.0);
        match running {
            Some(download) => {
                let total = download.progress.total.load(Ordering::Relaxed).max(1);
                let handled = download.progress.done.load(Ordering::Relaxed)
                    + download.progress.failed.load(Ordering::Relaxed);
                ui.add(
                    egui::ProgressBar::new(handled as f32 / total as f32)
                        .text(download.status()),
                );
                let failed = download.progress.failed.load(Ordering::Relaxed);
                if failed > 0 {
                    ui.weak(format!("{failed} could not be downloaded so far."));
                }
            }
            None => {
                if let Some(last) = &dialog.last {
                    ui.colored_label(theme::palette().accent, last);
                }
                match dialog.counted.as_ref().map(|counted| &counted.3) {
                Some(Ok(0)) if list.is_some() => {
                    ui.label("Every picture of this list is kept already.");
                }
                Some(Ok(count)) if list.is_some() => {
                    ui.label(format!(
                        "{} pictures to download, about {} at {} each.",
                        grouped(*count),
                        size_text(*count as u64 * picture_bytes(&dialog.source)),
                        size_text(picture_bytes(&dialog.source)),
                    ));
                    if *count > 2_000 {
                        ui.weak(format!(
                            "One at a time, that takes about {} minutes; you can go on using \
                             the client, and stop it whenever you like.",
                            (*count as f64 * 0.25 / 60.0).ceil()
                        ));
                    }
                }
                Some(Err(error)) => {
                    ui.colored_label(theme::palette().danger, error);
                }
                _ => {
                    ui.weak("Choose a set.");
                }
            }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            match running {
                Some(_) => {
                    if ui.button("Stop").clicked() {
                        outcome = Outcome::Stop;
                    }
                }
                None => {
                    let ready = list.is_some()
                        && matches!(dialog.counted.as_ref().map(|c| &c.3), Some(Ok(count)) if *count > 0);
                    if ui
                        .add_enabled(ready, theme::primary("Download"))
                        .clicked()
                        && let Some(list) = list.clone()
                    {
                        dialog.last = None;
                        outcome = Outcome::Start {
                            list,
                            source: dialog.source.clone(),
                            missing_only: dialog.missing_only,
                        };
                    }
                }
            }
            if ui.button("Close").clicked() {
                outcome = Outcome::Close;
            }
        });
        if running.is_some() {
            ui.weak("Closing this keeps the download going; its progress shows at the top.");
        }
    });
    if modal.should_close() && matches!(outcome, Outcome::Open) {
        outcome = Outcome::Close;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sizes_read_easily() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(20_525), "20,525");
        assert_eq!(grouped(115_271), "115,271");
        assert_eq!(grouped(1_000_000), "1,000,000");
        assert_eq!(size_text(95_000), "95 kB");
        assert_eq!(size_text(1_140_000), "2 MB");
        assert_eq!(size_text(1_949_875_000), "1.9 GB");
    }
}
