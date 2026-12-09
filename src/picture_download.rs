//! Downloading card pictures ahead of time, as the stock client's Download images dialog does,
//! with its sources and its lists: ALL, MODERN, STANDARD, BASIC LAND and TOKEN images, or one
//! set. The queue is XMage's own cards and tokens from the picture index (Refresh catalogue
//! fetches it), those not kept yet unless re-downloading; they download one at a time in the
//! background with progress, and Stop ends it whenever you like. Pictures are kept in the
//! catalogue, as the ones the board downloads are.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use anyhow::Result;
use eframe::egui;

use crate::card_images;
use crate::catalogue::{self, DownloadQueue, PictureList, PictureSource, Store};
use crate::theme;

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

/// The dialog's counts, and for which source, list and mode they were made. The count runs in
/// the background, as the stock dialog's "Finding missing images...", and arrives when done.
struct Counted {
    source: PictureSource,
    language: String,
    list: PictureList,
    redownload: bool,
    result: Option<Result<DownloadQueue, String>>,
    receiver: Option<std::sync::mpsc::Receiver<Result<DownloadQueue, String>>>,
}

pub struct DownloadDialog {
    source: PictureSource,
    /// The language to download Scryfall's pictures in, by its code.
    language: String,
    list: PictureList,
    /// Re-download all selected images, as the stock checkbox does.
    redownload: bool,
    counted: Option<Counted>,
    /// What the last download did, shown until the next one starts.
    last: Option<String>,
}

impl DownloadDialog {
    /// Opens on the ALL list, as the stock dialog does, with the player's picture source when
    /// it is a Scryfall size or their own address, else Scryfall's large size; in the player's
    /// picture language.
    pub fn new(source: PictureSource, language: &str) -> Self {
        let source = match source {
            PictureSource::Custom(_)
            | PictureSource::ScryfallLarge
            | PictureSource::ScryfallNormal
            | PictureSource::ScryfallSmall => source,
            PictureSource::Gatherer | PictureSource::GrabBag => PictureSource::ScryfallLarge,
        };
        Self {
            source,
            language: language.to_owned(),
            list: PictureList::All,
            redownload: false,
            counted: None,
            last: None,
        }
    }

    /// A download ended: say how it went, and count again.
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
        language: String,
        redownload: bool,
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
        language: String,
        redownload: bool,
        context: &egui::Context,
    ) -> Result<Self> {
        let progress = Arc::new(Progress::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopping, context) =
            (Arc::clone(&progress), Arc::clone(&stop), context.clone());
        thread::Builder::new()
            .name("picture-download".into())
            .spawn(move || {
                let order = Order {
                    list: &list,
                    source: &source,
                    language: &language,
                    redownload,
                };
                if let Err(error) = run(&directory, &order, &shared, &stopping, &context)
                    && let Ok(mut slot) = shared.error.lock()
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

    /// A download part way through that nothing runs, for tests of how it shows.
    #[cfg(test)]
    pub fn under_way(total: usize, done: usize) -> Self {
        let progress = Arc::new(Progress::default());
        progress.total.store(total, Ordering::Relaxed);
        progress.done.store(done, Ordering::Relaxed);
        Self {
            progress,
            stop: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
        }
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

/// Pictures fetched at once from Scryfall's file hosts during a download.
const PARALLEL_DOWNLOADS: usize = 6;

/// What to download: the list, the source, the language and whether kept pictures come again.
struct Order<'a> {
    list: &'a PictureList,
    source: &'a PictureSource,
    language: &'a str,
    redownload: bool,
}

fn run(
    directory: &std::path::Path,
    order: &Order<'_>,
    progress: &Progress,
    stop: &AtomicBool,
    context: &egui::Context,
) -> Result<()> {
    let mut store = Store::open(directory)?;
    // The size limit holds during a download too: past it, the pictures shown longest ago go,
    // as when pictures come one by one (keep no limit to hold a whole list).
    let limit = u64::from(
        store
            .setting::<u32>(crate::viewer::PICTURE_CACHE_LIMIT)?
            .unwrap_or(0),
    ) * 1_000_000;
    let source = order.source;
    let arts = store
        .download_queue(order.list, source, order.language, order.redownload)?
        .arts;
    progress.total.store(arts.len(), Ordering::Relaxed);
    context.request_repaint();
    // English pictures from Scryfall's file hosts, which have no rate limit, come several at
    // once over kept-open connections; the rest (other languages through Scryfall's API, other
    // sources) one at a time with a pause between them, alongside.
    let (fast, slow): (Vec<_>, Vec<_>) = arts.into_iter().partition(|art| {
        art.localized.is_none()
            && catalogue::art_address(art, source)
                .is_some_and(|(address, _)| catalogue::is_unlimited_picture_host(&address))
    });
    let next = AtomicUsize::new(0);
    let counted = |fetched: bool| {
        let counter = if fetched {
            &progress.done
        } else {
            &progress.failed
        };
        if counter.fetch_add(1, Ordering::Relaxed) % 5 == 0 {
            context.request_repaint();
        }
    };
    // Each worker keeps its own connection to the catalogue, opened here one after another so
    // the openings don't race; writes take turns. With none, the main connection does it all.
    let worker_stores: Vec<Store> = (0..PARALLEL_DOWNLOADS.min(fast.len()))
        .map_while(|_| {
            Store::open(directory)
                .map_err(|error| {
                    eprintln!("A download worker couldn't open the catalogue: {error:#}")
                })
                .ok()
        })
        .collect();
    let (fast, slow) = if worker_stores.is_empty() {
        (Vec::new(), fast.into_iter().chain(slow).collect())
    } else {
        (fast, slow)
    };
    thread::scope(|scope| {
        for mut store in worker_stores {
            let (fast, next) = (&fast, &next);
            scope.spawn(move || {
                let mut last_fetch = None;
                let mut kept = 0;
                while !stop.load(Ordering::Acquire) {
                    let Some(art) = fast.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        return;
                    };
                    let fetched = fetch_and_keep(&store, art, source, &mut last_fetch, stop);
                    within_limit(&mut store, limit, &mut kept, fetched);
                    counted(fetched);
                }
            });
        }
        let mut last_fetch = None;
        let mut kept = 0;
        for art in &slow {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let fetched = fetch_and_keep(&store, art, source, &mut last_fetch, stop);
            within_limit(&mut store, limit, &mut kept, fetched);
            counted(fetched);
        }
    });
    within_limit(&mut store, limit, &mut 0, true);
    context.request_repaint();
    Ok(())
}

/// Keeps the pictures within `limit` bytes (0 for none) every 200 kept, and once at the end; a
/// failed trim only means it is tried again.
fn within_limit(store: &mut Store, limit: u64, kept: &mut usize, fetched: bool) {
    if fetched {
        *kept += 1;
        if limit > 0 && (*kept % 200 == 1) {
            let _ = store.trim_picture_cache(limit);
        }
    }
}

/// Fetches one picture and keeps it: in another language, the language's picture, or the
/// English one (kept or fetched) where Scryfall has none in it. True when it was kept.
fn fetch_and_keep(
    store: &Store,
    art: &catalogue::CardArt,
    source: &PictureSource,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
) -> bool {
    if art.localized.is_some() {
        card_images::fetch_art(store, art, source, last_fetch, stop).is_some()
    } else {
        catalogue::art_address(art, source)
            .and_then(|(address, any_host)| {
                card_images::fetch(&address, any_host, last_fetch, stop).bytes()
            })
            .is_some_and(|bytes| card_images::keep(store, art, &bytes))
    }
}

/// The dialog, as the stock one: the source, the sets to download, re-downloading, the missing
/// count and the queue's size, and the progress of a download under way.
pub fn show(
    context: &egui::Context,
    dialog: &mut DownloadDialog,
    store: &Store,
    running: Option<&Download>,
) -> Outcome {
    let mut outcome = Outcome::Open;
    let modal = crate::theme::modal(context, egui::Id::new("picture-download"), |ui| {
        ui.set_width(crate::theme::dialog_width(ui, 560.0));
        crate::theme::dialog_heading(ui, "Download images");
        ui.add_space(4.0);
        let offered = PictureList::offered(&dialog.source);
        egui::Grid::new("picture-download-grid")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label("Images source to download:");
                egui::ComboBox::from_id_salt("download-source")
                    .selected_text(dialog.source.label())
                    .width(380.0)
                    .show_ui(ui, |ui| {
                        let pattern = match &dialog.source {
                            PictureSource::Custom(pattern) => pattern.clone(),
                            _ => String::new(),
                        };
                        for option in PictureSource::all(&pattern) {
                            let selected = std::mem::discriminant(&option)
                                == std::mem::discriminant(&dialog.source);
                            if ui.selectable_label(selected, option.label()).clicked() {
                                dialog.source = option;
                            }
                        }
                    });
                ui.end_row();
                if let PictureSource::Custom(pattern) = &mut dialog.source {
                    ui.label("Address:");
                    ui.add(
                        egui::TextEdit::singleline(pattern)
                            .hint_text("https://example.com/{set}/{number}.jpg")
                            .desired_width(380.0)
                            .char_limit(512),
                    );
                    ui.end_row();
                }
                // The stock dialog's language choice, for the sources that have languages.
                let languages = dialog.source.is_scryfall();
                ui.add_enabled(languages, egui::Label::new("Language:"));
                ui.add_enabled_ui(languages, |ui| {
                    egui::ComboBox::from_id_salt("download-language")
                        .selected_text(if languages {
                            catalogue::language_name(&dialog.language)
                        } else {
                            "English"
                        })
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for (code, name) in catalogue::PICTURE_LANGUAGES {
                                ui.selectable_value(&mut dialog.language, code.to_owned(), name);
                            }
                        });
                });
                ui.end_row();
                ui.label("Sets to download:");
                let chosen = offered
                    .iter()
                    .find(|(list, _)| *list == dialog.list)
                    .map_or("", |(_, label)| label.as_str())
                    .to_owned();
                egui::ComboBox::from_id_salt("download-list")
                    .selected_text(chosen)
                    .width(380.0)
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for (list, label) in &offered {
                            ui.selectable_value(&mut dialog.list, list.clone(), label);
                        }
                    });
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut dialog.redownload, "Re-download all selected images");
                ui.end_row();
            });
        // A source without the list chosen (wizards.com has no tokens) starts on its first.
        if !offered.iter().any(|(list, _)| *list == dialog.list)
            && let Some((list, _)) = offered.first()
        {
            dialog.list = list.clone();
        }
        // Count once for each choice, as the stock dialog does when it changes.
        let language = if dialog.source.is_scryfall() {
            dialog.language.clone()
        } else {
            "en".to_owned()
        };
        let current = dialog.counted.as_ref().is_some_and(|counted| {
            counted.source == dialog.source
                && counted.language == language
                && counted.list == dialog.list
                && counted.redownload == dialog.redownload
        });
        if running.is_none() && !current {
            let (sender, receiver) = std::sync::mpsc::channel();
            let (list, source, counted_language, redownload) = (
                dialog.list.clone(),
                dialog.source.clone(),
                language.clone(),
                dialog.redownload,
            );
            let directory = store.directory();
            let repaint = ui.ctx().clone();
            let started = thread::Builder::new()
                .name("picture-count".into())
                .spawn(move || {
                    let result = directory
                        .ok_or_else(|| anyhow::anyhow!("the catalogue has no folder"))
                        .and_then(|directory| Store::open(&directory))
                        .and_then(|store| {
                            store.download_queue(&list, &source, &counted_language, redownload)
                        })
                        .map_err(|error| format!("{error:#}"));
                    let _ = sender.send(result);
                    repaint.request_repaint();
                });
            dialog.counted = Some(Counted {
                source: dialog.source.clone(),
                language: language.clone(),
                list: dialog.list.clone(),
                redownload: dialog.redownload,
                result: started.err().map(|error| Err(error.to_string())),
                receiver: Some(receiver),
            });
        }
        if let Some(counted) = &mut dialog.counted
            && counted.result.is_none()
            && let Some(result) = counted
                .receiver
                .as_ref()
                .and_then(|receiver| receiver.try_recv().ok())
        {
            counted.result = Some(result);
            counted.receiver = None;
        }
        ui.add_space(6.0);
        match running {
            Some(download) => {
                let total = download.progress.total.load(Ordering::Relaxed).max(1);
                let handled = download.progress.done.load(Ordering::Relaxed)
                    + download.progress.failed.load(Ordering::Relaxed);
                ui.add(
                    egui::ProgressBar::new(handled as f32 / total as f32).text(download.status()),
                );
                let failed = download.progress.failed.load(Ordering::Relaxed);
                if failed > 0 {
                    ui.weak(format!(
                        "{} could not be downloaded so far.",
                        grouped(failed)
                    ));
                }
            }
            None => {
                if let Some(last) = &dialog.last {
                    ui.colored_label(theme::palette().accent, last);
                }
                match dialog
                    .counted
                    .as_ref()
                    .map(|counted| counted.result.as_ref())
                {
                    Some(None) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Finding missing images...");
                        });
                    }
                    Some(Some(Ok(queue))) => {
                        ui.label(format!(
                            "Missing: {} card images / {} token images",
                            grouped(queue.missing_cards),
                            grouped(queue.missing_tokens)
                        ));
                        let images = queue.cards + queue.tokens;
                        if images == 0 {
                            ui.label("0 of 0: you have all images.");
                        } else {
                            ui.label(format!(
                                "{} images ({} cards and {} tokens), about {}.",
                                grouped(images),
                                grouped(queue.cards),
                                grouped(queue.tokens),
                                size_text(
                                    (images as f64 * f64::from(dialog.source.average_kb()) * 1000.0)
                                        as u64
                                ),
                            ));
                            if images > 2_000 {
                                // English pictures from Scryfall come six at once (about 100 a
                                // second measured on 2026-11-28; half that is assumed here for
                                // slower connections); the rest one at a time, four a second.
                                let parallel =
                                    dialog.source.is_scryfall() && dialog.language == "en";
                                let (how, seconds) = if parallel {
                                    ("Six at a time", 0.02)
                                } else {
                                    ("One at a time", 0.25)
                                };
                                ui.weak(format!(
                                    "{how}, that takes about {} minutes, depending on your \
                                     connection; you can go on using the client, and stop it \
                                     whenever you like.",
                                    grouped((images as f64 * seconds / 60.0).ceil() as usize)
                                ));
                            }
                        }
                    }
                    Some(Some(Err(error))) => {
                        ui.colored_label(theme::palette().danger, error);
                    }
                    None => {}
                }
                if store.hosted_picture_count().unwrap_or(0) == 0 {
                    ui.colored_label(
                        theme::palette().warning,
                        "The picture index isn't here yet: choose Refresh catalogue, which \
                         fetches it with the catalogue.",
                    );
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
                    let ready = matches!(
                        dialog.counted.as_ref().map(|counted| counted.result.as_ref()),
                        Some(Some(Ok(queue))) if !queue.arts.is_empty()
                    );
                    if ui
                        .add_enabled(ready, theme::primary("Start download"))
                        .clicked()
                    {
                        dialog.last = None;
                        outcome = Outcome::Start {
                            list: dialog.list.clone(),
                            source: dialog.source.clone(),
                            language: language.clone(),
                            redownload: dialog.redownload,
                        };
                    }
                }
            }
            if ui.button("Close").clicked() {
                outcome = Outcome::Close;
            }
        });
        if running.is_some() {
            ui.weak("Closing this keeps the download going; its progress shows along the bottom.");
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
    fn a_download_keeps_the_pictures_within_the_size_limit() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path()).unwrap();
        let picture = vec![0_u8; 100_000];
        let mut kept = 0;
        for number in 0..400 {
            let art = catalogue::CardArt {
                printing: None,
                face: 0,
                bytes: None,
                link: Some(format!("https://i.imgur.com/{number}.jpg")),
                facts: catalogue::PictureFacts::default(),
                localized: None,
            };
            store.cache_art(&art, &picture).unwrap();
            within_limit(&mut store, 10_000_000, &mut kept, true);
        }
        within_limit(&mut store, 10_000_000, &mut 0, true);
        // 40 MB downloaded under a 10 MB limit.
        assert!(store.picture_cache_bytes().unwrap() <= 10_000_000);
        // No limit keeps them all.
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path()).unwrap();
        for number in 0..150 {
            let art = catalogue::CardArt {
                printing: None,
                face: 0,
                bytes: None,
                link: Some(format!("https://i.imgur.com/{number}.jpg")),
                facts: catalogue::PictureFacts::default(),
                localized: None,
            };
            store.cache_art(&art, &picture).unwrap();
            within_limit(&mut store, 0, &mut kept, true);
        }
        assert_eq!(store.picture_cache_bytes().unwrap(), 15_000_000);
    }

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
