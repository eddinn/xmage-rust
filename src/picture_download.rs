//! Downloading card pictures ahead of time, as the stock client's Download images dialog does,
//! with its sources and its lists: ALL, MODERN, STANDARD, BASIC LAND and TOKEN images, or one
//! set. The queue is XMage's own cards and tokens from the picture index (Refresh catalogue
//! fetches it), those not kept yet unless re-downloading; they download in the background
//! with progress, as many at once as the player chooses from Scryfall's picture hosts, and
//! Stop ends it whenever you like. As the stock dialog, a download stops by itself after more
//! than 50 pictures that couldn't be kept or 300 failures in a row, and writes what became
//! of each picture to `last-download.log`. Pictures are kept in the catalogue, as the ones
//! the board downloads are.
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use anyhow::Result;
use eframe::egui;

use crate::card_images::{self, Fetched};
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
    last: Option<(String, egui::Color32)>,
    /// Pictures downloaded at once, as the stock "Download threads:" choice; read from the
    /// catalogue when the dialog first shows.
    threads: Option<usize>,
}

/// The setting the player's "Download threads:" choice is kept under.
pub const THREADS_SETTING: &str = "picture_download_threads";
/// The stock dialog's choices, 10 down to 1, and its default.
const THREAD_CHOICES: std::ops::RangeInclusive<usize> = 1..=10;
const DEFAULT_THREADS: usize = 5;
/// The stock service stops a download after more errors than this (pictures that couldn't
/// be saved)...
const MOST_ERRORS: usize = 50;
/// ...or more pictures than this failing in a row with none downloaded between them, as on a
/// dead or blocked network.
const MOST_FAILED_IN_A_ROW: usize = 300;
/// The stock name of the log of the last download.
pub const LOG_FILE: &str = "last-download.log";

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
            threads: None,
        }
    }

    /// A download ended: say how it went, in the colour the notice has, and count again.
    pub fn finished(&mut self, summary: String, colour: egui::Color32) {
        self.last = Some((summary, colour));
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
        threads: usize,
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
    /// Why the download stopped by itself, when it did: too many errors or failures in a row.
    pub gave_up: Mutex<Option<String>>,
    /// Where the log of this download is, once it is written.
    pub log: Mutex<Option<PathBuf>>,
}

impl Download {
    pub fn start(
        directory: PathBuf,
        list: PictureList,
        source: PictureSource,
        language: String,
        redownload: bool,
        threads: usize,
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
                    threads: threads.clamp(*THREAD_CHOICES.start(), *THREAD_CHOICES.end()),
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

    /// Whether it ended because Stop was pressed or it stopped by itself.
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

/// What to download: the list, the source, the language, whether kept pictures come again
/// and how many come at once.
struct Order<'a> {
    list: &'a PictureList,
    source: &'a PictureSource,
    language: &'a str,
    redownload: bool,
    threads: usize,
}

/// The log of the last download, as the stock `last-download.log`: a line for each picture
/// (SAVED, FAILED with why, CANCELLED, ERROR) with the time and the thread, written as it
/// goes, so a download that ends badly still leaves its lines.
struct DownloadLog {
    writer: Mutex<Option<std::io::BufWriter<std::fs::File>>>,
    /// Whether the file couldn't be made or a line couldn't be written: the log isn't whole.
    broken: AtomicBool,
}

impl DownloadLog {
    /// A new log at `path`, replacing the last; none written when the file can't be made.
    fn start(path: &Path) -> Self {
        let writer = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::File::create(path))
            .map_err(|error| {
                eprintln!(
                    "The download log {} couldn't be made: {error}",
                    path.display()
                )
            })
            .ok()
            .map(std::io::BufWriter::new);
        let log = Self {
            broken: AtomicBool::new(writer.is_none()),
            writer: Mutex::new(writer),
        };
        log.add("download started");
        log
    }

    fn add(&self, message: &str) {
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(file) = writer.as_mut() {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as i64);
            let time = crate::clock::local(millis, "%H:%M:%f").unwrap_or_default();
            let thread = thread::current();
            let name = thread.name().unwrap_or("picture-download");
            // One line each, whatever an error's text holds.
            let message = message.replace(['\r', '\n'], " ");
            if writeln!(file, "{time} [{name}] {message}")
                .and_then(|()| file.flush())
                .is_err()
            {
                // A full disk or a removed folder: the download goes on without its log.
                *writer = None;
                self.broken.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Writes the last line and closes the file; true when the whole log was written.
    fn finish(&self) -> bool {
        self.add("download finished");
        let closed = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .is_some_and(|mut file| file.flush().is_ok());
        closed && !self.broken.load(Ordering::Relaxed)
    }
}

/// What became of one picture.
enum Got {
    /// Downloaded and kept, so many bytes.
    Kept(usize),
    /// In English, so many bytes, `because` the language's picture isn't there, sharp, or
    /// came with an error; `fetched` now, or kept already.
    English {
        bytes: usize,
        because: String,
        fetched: bool,
    },
    /// A server answered without the picture, and why: counted in a row, as the stock
    /// service counts answers other than 200.
    Failed(String),
    /// No server answered, and why: an error, as the stock service counts a refused
    /// connection, an unknown host or a timeout.
    Unreachable(String),
    /// Answered 200 but broken, and why: it ends a run of failures, as stock's HTTP 200
    /// does, and a body that couldn't be read (`read`) is an error too.
    Broken { why: String, read: bool },
    /// Downloaded but not kept, and why: an error too.
    NotKept(String),
}

impl Got {
    fn kept(&self) -> bool {
        matches!(self, Self::Kept(_) | Self::English { .. })
    }
}

/// The download's count of what became of its pictures, which stops it by itself after too
/// many errors or failures in a row, as the stock service does.
struct Tally<'a> {
    progress: &'a Progress,
    stop: &'a AtomicBool,
    log: &'a DownloadLog,
    errors: AtomicUsize,
    failed_in_a_row: AtomicUsize,
}

impl<'a> Tally<'a> {
    fn new(progress: &'a Progress, stop: &'a AtomicBool, log: &'a DownloadLog) -> Self {
        Self {
            progress,
            stop,
            log,
            errors: AtomicUsize::new(0),
            failed_in_a_row: AtomicUsize::new(0),
        }
    }

    /// Logs and counts what became of a picture; a failure after Stop is only cancelled. True
    /// when the window should be drawn again to show the count.
    fn record(&self, art: &catalogue::CardArt, got: Got) -> bool {
        let described = described(art);
        let counter = match got {
            Got::Kept(bytes) => {
                self.failed_in_a_row.store(0, Ordering::Relaxed);
                self.log.add(&format!("SAVED: {described} - {bytes} bytes"));
                &self.progress.done
            }
            Got::English {
                bytes,
                because,
                fetched,
            } => {
                self.failed_in_a_row.store(0, Ordering::Relaxed);
                let english = described_in(art, None);
                self.log.add(&if fetched {
                    format!("SAVED: {english} - {bytes} bytes, in English: {because}")
                } else {
                    format!("KEPT: {english} - {bytes} bytes kept already, in English: {because}")
                });
                &self.progress.done
            }
            Got::Failed(_) | Got::Unreachable(_) | Got::Broken { .. }
                if self.stop.load(Ordering::Acquire) =>
            {
                self.log.add(&format!("CANCELLED: {described}"));
                return false;
            }
            Got::Failed(why) => {
                self.log.add(&format!("FAILED: {described} - {why}"));
                if self.failed_in_a_row.fetch_add(1, Ordering::Relaxed) + 1 > MOST_FAILED_IN_A_ROW {
                    self.give_up(format!(
                        "more than {MOST_FAILED_IN_A_ROW} pictures in a row were not on the \
                         server; the last: {why}"
                    ));
                }
                &self.progress.failed
            }
            Got::Unreachable(why) => {
                self.log.add(&format!("FAILED: {described} - {why}"));
                self.error(&why);
                &self.progress.failed
            }
            Got::Broken { why, read } => {
                self.failed_in_a_row.store(0, Ordering::Relaxed);
                self.log.add(&format!("FAILED: {described} - {why}"));
                if read {
                    self.error(&why);
                }
                &self.progress.failed
            }
            Got::NotKept(why) => {
                // Downloaded, which ends a run of failures, as stock's HTTP 200 does.
                self.failed_in_a_row.store(0, Ordering::Relaxed);
                self.log
                    .add(&format!("ERROR: {described} - can't keep it: {why}"));
                self.error(&format!("can't keep it: {why}"));
                &self.progress.failed
            }
        };
        counter.fetch_add(1, Ordering::Relaxed) % 5 == 0
    }

    /// Counts an error: a picture no server answered for, or one not kept.
    fn error(&self, why: &str) {
        if self.errors.fetch_add(1, Ordering::Relaxed) + 1 > MOST_ERRORS {
            self.give_up(format!(
                "more than {MOST_ERRORS} pictures could not be fetched (no answer, an unknown \
                 site, a timeout or a bad address) or kept; the last: {why}"
            ));
        }
    }

    /// Stops the download by itself, once, saying why.
    fn give_up(&self, why: String) {
        if let Ok(mut slot) = self.progress.gave_up.lock()
            && slot.is_none()
        {
            self.log.add(&format!("Stopped by itself: {why}"));
            *slot = Some(why);
        }
        self.stop.store(true, Ordering::Release);
    }
}

/// How a picture is named in the log: the set, name and number, as the stock log does, and
/// the language it is fetched in.
fn described(art: &catalogue::CardArt) -> String {
    described_in(art, art.localized.as_deref())
}

/// As [`described`], in `language` (none for English).
fn described_in(art: &catalogue::CardArt, language: Option<&str>) -> String {
    let facts = &art.facts;
    let mut text = if facts.name.is_empty() {
        art.printing
            .clone()
            .or_else(|| art.link.clone())
            .unwrap_or_else(|| "a picture".to_owned())
    } else {
        format!(
            "{} - {} - {}",
            facts.set.to_ascii_uppercase(),
            facts.name,
            facts.number
        )
    };
    if facts.token {
        text.push_str(" (token)");
    }
    if art.face > 0 {
        text.push_str(&format!(" (face {})", art.face + 1));
    }
    if let Some(language) = language {
        text.push_str(&format!(" in {}", catalogue::language_name(language)));
    }
    text
}

fn run(
    directory: &Path,
    order: &Order<'_>,
    progress: &Progress,
    stop: &AtomicBool,
    context: &egui::Context,
) -> Result<()> {
    let mut store = Store::open(directory)?;
    let pictures = store.pictures_file()?;
    let path = store
        .folder(crate::locations::Place::Pictures)?
        .join(LOG_FILE);
    let log = DownloadLog::start(&path);
    let result = run_logged(
        &mut store, directory, &pictures, order, progress, stop, context, &log,
    );
    if let Err(error) = &result {
        log.add(&format!("ERROR: can't finish download: {error:#}"));
    }
    // The end message names the log only when this download's is whole.
    if log.finish()
        && let Ok(mut slot) = progress.log.lock()
    {
        *slot = Some(path);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run_logged(
    store: &mut Store,
    directory: &Path,
    pictures: &Path,
    order: &Order<'_>,
    progress: &Progress,
    stop: &AtomicBool,
    context: &egui::Context,
    log: &DownloadLog,
) -> Result<()> {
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
    log.add(&format!(
        "Started download of {} images from source: {}, language: {}, threads: {}, storage: {}",
        arts.len(),
        source.label(),
        order.language,
        order.threads,
        pictures.display()
    ));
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
    let tally = Tally::new(progress, stop, log);
    let counted = |art: &catalogue::CardArt, got: Got| {
        if tally.record(art, got) {
            context.request_repaint();
        }
    };
    // As many fast ones at once as the threads chosen: the workers, and the main thread too
    // when it has no slow ones to do first. Each worker keeps its own connection to the
    // catalogue, opened here one after another so the openings don't race; writes take turns.
    let (wanted, workers) = shares(order.threads, fast.len(), slow.is_empty());
    let worker_stores: Vec<Store> = (0..workers)
        .map_while(|_| {
            Store::open(directory)
                .map_err(|error| {
                    eprintln!("A download worker couldn't open the catalogue: {error:#}")
                })
                .ok()
        })
        .collect();
    thread::scope(|scope| {
        let mut started = 0;
        for (number, mut store) in worker_stores.into_iter().enumerate() {
            let (fast, next, counted) = (&fast, &next, &counted);
            let spawned = thread::Builder::new()
                .name(format!("picture-download-{}", number + 1))
                .spawn_scoped(scope, move || {
                    let mut last_fetch = None;
                    let mut kept = 0;
                    while !stop.load(Ordering::Acquire) {
                        let Some(art) = fast.get(next.fetch_add(1, Ordering::Relaxed)) else {
                            return;
                        };
                        let got = fetch_and_keep(
                            &store,
                            art,
                            source,
                            order.redownload,
                            &mut last_fetch,
                            stop,
                        );
                        within_limit(&mut store, limit, &mut kept, got.kept());
                        counted(art, got);
                    }
                });
            match spawned {
                Ok(_) => started += 1,
                Err(error) => {
                    log.add(&format!("ERROR: a download thread couldn't start: {error}"));
                }
            }
        }
        // The slow ones one at a time, then a hand with the fast ones when fewer workers run
        // than the threads chosen (none could start, or it is the main thread's share).
        let helps = started < wanted;
        let mut last_fetch = None;
        let mut kept = 0;
        let fast_left = std::iter::from_fn(|| {
            helps
                .then(|| fast.get(next.fetch_add(1, Ordering::Relaxed)))
                .flatten()
        });
        for art in slow.iter().chain(fast_left) {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let got = fetch_and_keep(store, art, source, order.redownload, &mut last_fetch, stop);
            within_limit(store, limit, &mut kept, got.kept());
            counted(art, got);
        }
        log.add("all images queued, waiting download threads");
    });
    log.add(&format!(
        "download threads finished, cancel: {}, errors: {}, failed images in a row: {}",
        stop.load(Ordering::Acquire),
        tally.errors.load(Ordering::Relaxed),
        tally.failed_in_a_row.load(Ordering::Relaxed)
    ));
    within_limit(store, limit, &mut 0, true);
    log.add(&format!(
        "finished, errors: {}, missing images: {}",
        tally.errors.load(Ordering::Relaxed),
        progress.failed.load(Ordering::Relaxed)
    ));
    context.request_repaint();
    Ok(())
}

/// How many fast pictures come at once, and how many workers to start for them: the threads
/// chosen, at most one a picture, the main thread one of them when it has no slow ones.
fn shares(threads: usize, fast: usize, no_slow: bool) -> (usize, usize) {
    let wanted = threads.min(fast);
    (
        wanted,
        if no_slow {
            wanted.saturating_sub(1)
        } else {
            wanted
        },
    )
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

/// Fetches one picture and keeps it. In another language: the language's picture, else, as
/// the stock download tries English when the language's answer isn't a picture, the English
/// one (kept already unless re-downloading, or fetched). No answer at all, or one broken off,
/// is the picture's failure, as in stock, so the download counts it and logs why.
fn fetch_and_keep(
    store: &Store,
    art: &catalogue::CardArt,
    source: &PictureSource,
    redownload: bool,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
) -> Got {
    let mut because = None;
    if let Some(found) = card_images::fetch_localized(art, source, last_fetch, stop) {
        let language = art
            .localized
            .as_deref()
            .map_or("the language", catalogue::language_name);
        because = Some(match found {
            Fetched::Bytes(bytes) => {
                return match card_images::keep_localized_or_why(store, art, Some(&bytes)) {
                    Ok(()) => Got::Kept(bytes.len()),
                    Err(why) => Got::NotKept(why),
                };
            }
            Fetched::NotFound => {
                if let Err(why) = card_images::keep_localized_or_why(store, art, None) {
                    return Got::NotKept(why);
                }
                format!("Scryfall has no sharp picture in {language}")
            }
            // Asked again next time; the English one meanwhile.
            Fetched::Failed(why) | Fetched::Broken { why, read: false } => {
                format!("the picture in {language} failed: {why}")
            }
            Fetched::Unreachable(why) => return Got::Unreachable(why),
            Fetched::Broken { why, read: true } => return Got::Broken { why, read: true },
        });
    }
    if let Some(because) = &because
        && !redownload
        && let Some(bytes) = art.bytes.as_ref().map(Vec::len).or_else(|| {
            store
                .kept_picture(art)
                .ok()
                .flatten()
                .map(|bytes| bytes.len())
        })
    {
        return Got::English {
            bytes,
            because: because.clone(),
            fetched: false,
        };
    }
    let Some((address, any_host)) = catalogue::art_address(art, source) else {
        return Got::Failed(format!(
            "{} has no address for this picture",
            source.label()
        ));
    };
    match card_images::fetch(&address, any_host, last_fetch, stop) {
        Fetched::Bytes(bytes) => match (card_images::keep_or_why(store, art, &bytes), because) {
            (Ok(()), Some(because)) => Got::English {
                bytes: bytes.len(),
                because,
                fetched: true,
            },
            (Ok(()), None) => Got::Kept(bytes.len()),
            (Err(why), _) => Got::NotKept(why),
        },
        Fetched::NotFound => Got::Failed(format!("{address}: no picture there (HTTP 404)")),
        Fetched::Failed(why) => Got::Failed(why),
        Fetched::Unreachable(why) => Got::Unreachable(why),
        Fetched::Broken { why, read } => Got::Broken { why, read },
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
                crate::combo_box::ComboBox::from_id_salt("download-source")
                    .selected_text(dialog.source.label())
                    .width(380.0)
                    .height(1_000.0)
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
                        crate::theme::singleline(ui, pattern)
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
                    crate::combo_box::ComboBox::from_id_salt("download-language")
                        .selected_text(if languages {
                            catalogue::language_name(&dialog.language)
                        } else {
                            "English"
                        })
                        .width(180.0)
                        .height(1_000.0)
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
                // A field to find a set, as the stock dialog's search button does; what was
                // typed is forgotten when the list closes.
                let find_id = egui::Id::new("download-list-find");
                let list = crate::combo_box::ComboBox::from_id_salt("download-list")
                    .selected_text(chosen)
                    .width(380.0)
                    .height(360.0)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        let id = find_id;
                        let mut find: String =
                            ui.data_mut(|data| data.get_temp(id).unwrap_or_default());
                        let field = ui.add(
                            crate::theme::singleline(ui, &mut find)
                                .hint_text("Find a set")
                                .desired_width(f32::INFINITY),
                        );
                        if !field.has_focus() && find.is_empty() {
                            field.request_focus();
                        }
                        let needle = find.trim().to_lowercase();
                        let mut chosen = false;
                        for (list, label) in &offered {
                            if (needle.is_empty() || label.to_lowercase().contains(&needle))
                                && ui
                                    .selectable_value(&mut dialog.list, list.clone(), label)
                                    .clicked()
                            {
                                chosen = true;
                            }
                        }
                        if chosen {
                            ui.close();
                        }
                        ui.data_mut(|data| data.insert_temp(id, find));
                    });
                if list.inner.is_none() {
                    ui.data_mut(|data| data.remove::<String>(find_id));
                }
                ui.end_row();
                ui.label("Download threads:");
                let threads = dialog.threads.get_or_insert_with(|| {
                    store
                        .setting::<usize>(THREADS_SETTING)
                        .ok()
                        .flatten()
                        .filter(|threads| THREAD_CHOICES.contains(threads))
                        .unwrap_or(DEFAULT_THREADS)
                });
                let before = *threads;
                // All ten choices without scrolling, as the stock list's.
                crate::combo_box::ComboBox::from_id_salt("download-threads")
                    .selected_text(threads.to_string())
                    .width(110.0)
                    .height(1_000.0)
                    .show_ui(ui, |ui| {
                        for choice in THREAD_CHOICES.rev() {
                            ui.selectable_value(threads, choice, choice.to_string());
                        }
                    })
                    .response
                    .on_hover_text(
                        "How many pictures download at once from Scryfall's picture hosts. \
                         Other sources and other languages, which go through Scryfall's API, \
                         come one at a time, as their sites ask.",
                    );
                if *threads != before {
                    let _ = store.save_setting(THREADS_SETTING, threads);
                }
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
                if let Some((last, colour)) = &dialog.last {
                    ui.colored_label(*colour, last);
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
                            "Missing: {} card {} / {} token {}",
                            grouped(queue.missing_cards),
                            crate::theme::noun(queue.missing_cards as u64, "image", "images"),
                            grouped(queue.missing_tokens),
                            crate::theme::noun(queue.missing_tokens as u64, "image", "images")
                        ));
                        let images = queue.cards + queue.tokens;
                        if images == 0 {
                            ui.label("0 of 0: you have all images.");
                        } else {
                            ui.label(format!(
                                "{} {} ({} {} and {} {}), about {}.",
                                grouped(images),
                                crate::theme::noun(images as u64, "image", "images"),
                                grouped(queue.cards),
                                crate::theme::noun(queue.cards as u64, "card", "cards"),
                                grouped(queue.tokens),
                                crate::theme::noun(queue.tokens as u64, "token", "tokens"),
                                size_text(
                                    (images as f64 * f64::from(dialog.source.average_kb()) * 1000.0)
                                        as u64
                                ),
                            ));
                            if images > 2_000 {
                                // English pictures from Scryfall come several at once (six
                                // made about 100 a second, measured on 2026-11-28; half that is
                                // assumed here for slower connections); the rest one at a
                                // time, four a second.
                                let threads = dialog.threads.unwrap_or(DEFAULT_THREADS);
                                let parallel = dialog.source.is_scryfall()
                                    && dialog.language == "en"
                                    && threads > 1;
                                let (how, seconds) = if parallel {
                                    (format!("{threads} at a time"), 0.12 / threads as f64)
                                } else {
                                    ("One at a time".to_owned(), 0.25)
                                };
                                let minutes = (images as f64 * seconds / 60.0).ceil() as usize;
                                ui.weak(format!(
                                    "{how}, that takes about {} {}, depending on your \
                                     connection; you can go on using the client, and stop it \
                                     whenever you like.",
                                    grouped(minutes),
                                    crate::theme::noun(minutes as u64, "minute", "minutes")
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
                            threads: dialog.threads.unwrap_or(DEFAULT_THREADS),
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
    fn a_download_stops_by_itself_after_too_many_failures_and_logs_each_picture() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pictures").join(LOG_FILE);
        let log = DownloadLog::start(&path);
        let (progress, stop) = (Progress::default(), AtomicBool::new(false));
        let tally = Tally::new(&progress, &stop, &log);
        let art = catalogue::CardArt {
            printing: Some("id".to_owned()),
            face: 0,
            bytes: None,
            link: None,
            facts: catalogue::PictureFacts {
                set: "sld".to_owned(),
                number: "633Φ".to_owned(),
                name: "Plague Sliver".to_owned(),
                ..catalogue::PictureFacts::default()
            },
            localized: None,
        };
        // 300 failures in a row go on; a picture downloaded starts the count again.
        for _ in 0..MOST_FAILED_IN_A_ROW {
            tally.record(
                &art,
                Got::Failed("https://x/1.jpg: no picture there (HTTP 404)".into()),
            );
        }
        tally.record(&art, Got::Kept(5));
        for _ in 0..MOST_FAILED_IN_A_ROW {
            tally.record(&art, Got::Failed("timed out".into()));
        }
        assert!(!stop.load(Ordering::Acquire));
        assert!(progress.gave_up.lock().unwrap().is_none());
        // The 301st in a row stops it, saying why.
        tally.record(&art, Got::Failed("timed out".into()));
        assert!(stop.load(Ordering::Acquire));
        assert!(
            progress
                .gave_up
                .lock()
                .unwrap()
                .as_deref()
                .unwrap()
                .contains("more than 300")
        );
        // What fails after it stopped is cancelled, not counted.
        tally.record(&art, Got::Failed("stopped".into()));
        assert_eq!(progress.failed.load(Ordering::Relaxed), 601);
        assert_eq!(progress.done.load(Ordering::Relaxed), 1);
        log.finish();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].ends_with("] download started"), "{}", lines[0]);
        assert!(text.contains("] SAVED: SLD - Plague Sliver - 633Φ - 5 bytes\n"));
        assert!(text.contains(
            "] FAILED: SLD - Plague Sliver - 633Φ - https://x/1.jpg: no picture there (HTTP 404)\n"
        ));
        assert!(text.contains("] CANCELLED: SLD - Plague Sliver - 633Φ\n"));
        assert!(lines.last().unwrap().ends_with("] download finished"));
        // Each line starts with the time to the millisecond, as the stock log's.
        let time = lines[0].split(' ').next().unwrap();
        assert_eq!(time.len(), "14:05:12.345".len(), "{time}");

        // A picture downloaded but not kept ends a run of failures, as stock's HTTP 200 does;
        // no answer at all counts as an error, not in the run; a picture in English counts as
        // downloaded.
        let log = DownloadLog::start(&path);
        let (progress, stop) = (Progress::default(), AtomicBool::new(false));
        let tally = Tally::new(&progress, &stop, &log);
        tally.record(&art, Got::Failed("404".into()));
        tally.record(&art, Got::NotKept("disk full".into()));
        assert_eq!(tally.failed_in_a_row.load(Ordering::Relaxed), 0);
        tally.record(&art, Got::Unreachable("connection refused".into()));
        assert_eq!(tally.failed_in_a_row.load(Ordering::Relaxed), 0);
        assert_eq!(tally.errors.load(Ordering::Relaxed), 2);
        // Answered 200 and broken off while reading: the run ends and it is an error; not a
        // picture: the run ends only.
        tally.record(&art, Got::Failed("404".into()));
        tally.record(
            &art,
            Got::Broken {
                why: "reset".into(),
                read: true,
            },
        );
        assert_eq!(tally.failed_in_a_row.load(Ordering::Relaxed), 0);
        assert_eq!(tally.errors.load(Ordering::Relaxed), 3);
        tally.record(&art, Got::Failed("404".into()));
        tally.record(
            &art,
            Got::Broken {
                why: "html".into(),
                read: false,
            },
        );
        assert_eq!(tally.failed_in_a_row.load(Ordering::Relaxed), 0);
        assert_eq!(tally.errors.load(Ordering::Relaxed), 3);
        let german = catalogue::CardArt {
            localized: Some("de".to_owned()),
            ..art.clone()
        };
        tally.record(
            &german,
            Got::English {
                bytes: 9,
                because: "Scryfall has no sharp picture in German".into(),
                fetched: true,
            },
        );
        tally.record(
            &german,
            Got::English {
                bytes: 9,
                because: "the picture in German failed: 503".into(),
                fetched: false,
            },
        );
        assert_eq!(progress.done.load(Ordering::Relaxed), 2);
        assert_eq!(progress.failed.load(Ordering::Relaxed), 7);
        // A cause over two lines stays on one.
        tally.record(&art, Got::Failed("first\nsecond".into()));
        assert!(log.finish(), "the whole log was written");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("- first second\n"));
        assert!(text.contains(
            "] SAVED: SLD - Plague Sliver - 633Φ - 9 bytes, in English: Scryfall has no sharp \
             picture in German\n"
        ));
        assert!(text.contains(
            "] KEPT: SLD - Plague Sliver - 633Φ - 9 bytes kept already, in English: the picture \
             in German failed: 503\n"
        ));
        for _ in 0..MOST_ERRORS - 3 {
            tally.record(&art, Got::Unreachable("connection refused".into()));
        }
        assert!(!stop.load(Ordering::Acquire));
        tally.record(&art, Got::Unreachable("connection refused".into()));
        assert!(stop.load(Ordering::Acquire), "the 51st error stops it");
        // A log that couldn't be made isn't named as written.
        let blocked = directory.path().join("file");
        std::fs::write(&blocked, b"").unwrap();
        assert!(!DownloadLog::start(&blocked.join(LOG_FILE)).finish());

        // More than 50 pictures that can't be kept stop it too.
        let log = DownloadLog::start(&path);
        let (progress, stop) = (Progress::default(), AtomicBool::new(false));
        let tally = Tally::new(&progress, &stop, &log);
        for _ in 0..MOST_ERRORS {
            tally.record(&art, Got::NotKept("disk full".into()));
        }
        assert!(!stop.load(Ordering::Acquire));
        tally.record(&art, Got::NotKept("disk full".into()));
        assert!(stop.load(Ordering::Acquire));
        assert!(
            progress
                .gave_up
                .lock()
                .unwrap()
                .as_deref()
                .unwrap()
                .ends_with("disk full")
        );
    }

    #[test]
    fn as_many_pictures_come_at_once_as_threads_are_chosen() {
        // (threads, fast pictures, no slow ones) -> (at once, workers started)
        assert_eq!(shares(1, 100, true), (1, 0), "one: the main thread alone");
        assert_eq!(
            shares(3, 100, true),
            (3, 2),
            "the main thread is one of three"
        );
        assert_eq!(
            shares(3, 100, false),
            (3, 3),
            "the main thread does the slow ones"
        );
        assert_eq!(
            shares(10, 2, true),
            (2, 1),
            "no more than there are pictures"
        );
        assert_eq!(shares(5, 0, false), (0, 0));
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
