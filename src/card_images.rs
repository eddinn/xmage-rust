//! Loads card pictures for the board without blocking the interface. A worker thread makes
//! each copy from the catalogue's saved or kept picture; a picture it doesn't have, or one
//! too small that a larger size is fetched for, goes to a second worker that fetches the
//! printing's Scryfall picture once and keeps it. So a copy of a picture at hand, such as the
//! enlarged picture where the pointer rests, never waits behind downloads. Fetches run one at
//! a time, as Scryfall's guidelines ask, and a card that has left the screen before its turn
//! is not fetched, so paging through the catalogue or a draft shows the new page's pictures
//! first.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, TextureHandle};
use image::imageops::FilterType;

use crate::catalogue::{self, ImageFetchError, PictureSource, Store};
use crate::game::GameCard;

/// The widest copy of a picture made; a card shown wider (the inspector on a very large
/// screen) is drawn from it stretched.
///
/// Each card is drawn from a copy of its picture made for exactly the pixels it covers, and
/// on whole pixels, so every pixel of the copy lands on one of the screen's. A copy even a
/// little larger, shrunk by the graphics card, blends neighbouring pixels: drawn from the next
/// of a few fixed widths (0.2.0-rc.3), a card measured half as sharp; through mipmaps (0.1.17
/// to 0.2.0-rc.2), softer still.
const WIDEST: u32 = 1024;
/// The widest copy a card on the table is drawn from; wider ones are cards shown large (the
/// inspector, a raised hand card, a big interface size).
const TABLE_WIDTH: u32 = 373;
/// How long a card keeps its size before a copy is made for it: a card growing, turning or
/// gliding is at a new size every frame, and shows the nearest copy made meanwhile.
const STEADY: Duration = Duration::from_millis(120);
const MAX_TEXTURES: usize = 240;
/// Pictures wider than [`TABLE_WIDTH`] kept at once: only the few shown large are.
const MAX_FULL_TEXTURES: usize = 12;
const FETCH_SPACING: Duration = Duration::from_millis(100);
/// Scryfall limits a client for 30 seconds after an HTTP 429 response.
const RATE_LIMIT_PAUSE: Duration = Duration::from_secs(30);
/// A waiting card not drawn for this many frames has left the screen.
const STALE_FRAMES: u64 = 2;
/// A picture whose download failed, as when the network drops for a moment, is tried again
/// after this long rather than left as a text tile until the client restarts.
const RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ArtKey {
    set: String,
    number: String,
    name: String,
    token: bool,
    variant: usize,
    /// The copy's width in pixels.
    width: u32,
    /// The Magic card back, which face-down cards and hidden hands show, in place of a
    /// printing's picture.
    back: bool,
}

impl ArtKey {
    fn of(card: &GameCard, width: u32) -> Option<Self> {
        let identified = !card.number.is_empty() || card.token;
        (!card.face_down && !card.set.is_empty() && identified).then(|| Self {
            set: card.set.to_ascii_uppercase(),
            number: card.number.clone(),
            name: card.art_name.clone(),
            // A token copy of a card is pictured as the card; a catalogue's token printing
            // keeps its own number and is a token.
            token: card.token && !card.card_picture,
            variant: card.image_number,
            width,
            back: false,
        })
    }

    /// The card back's copy `width` pixels wide.
    fn card_back(width: u32) -> Self {
        Self {
            set: String::new(),
            number: String::new(),
            name: "card back".to_owned(),
            token: false,
            variant: 0,
            width,
            back: true,
        }
    }

    /// Whether both are copies of the same picture, at any width.
    fn same_picture(&self, other: &Self) -> bool {
        self.set == other.set
            && self.number == other.number
            && self.name == other.name
            && self.token == other.token
            && self.variant == other.variant
            && self.back == other.back
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lookup {
    Normal,
    StockOnly,
}

type Job = (ArtKey, Lookup);

enum Slot {
    Pending(Lookup),
    /// A visible miss can retry locally without repeating a failed web lookup.
    Missing(Option<(Instant, Lookup)>),
    Ready {
        texture: TextureHandle,
        used: u64,
    },
}

enum Outcome {
    Image(Option<ColorImage>),
    /// A copy made from a picture narrower than it, as the larger size couldn't be fetched
    /// (the network down, say): shown, and made again after [`RETRY_AFTER`].
    Interim(ColorImage),
    /// The download failed; worth another try later.
    Failed,
    /// Not fetched because the card left the screen; it is queued again when it returns.
    Skipped,
    /// It needs the network: handed to the worker that fetches.
    Fetch,
}

type Finished = (ArtKey, Outcome);

/// The frame the interface is on and the last frame each waiting card was drawn in, shared
/// with the worker so it can pass over cards that are no longer shown.
struct Wanted {
    frame: u64,
    cards: HashMap<ArtKey, u64>,
    /// Whether pictures may be downloaded at all.
    download: bool,
    /// Where pictures are downloaded from.
    source: PictureSource,
    /// The language pictures are shown in, by Scryfall's code.
    language: String,
    /// The most bytes downloaded pictures may take; none for no limit.
    cache_limit: u64,
}

impl Default for Wanted {
    fn default() -> Self {
        Self {
            frame: 0,
            cards: HashMap::new(),
            download: true,
            source: PictureSource::default(),
            language: "en".to_owned(),
            cache_limit: 0,
        }
    }
}

impl Wanted {
    fn shown(&self, key: &ArtKey) -> bool {
        self.cards
            .get(key)
            .is_some_and(|seen| self.frame <= seen + STALE_FRAMES)
    }
}

pub struct CardImages {
    /// Set symbols, loaded beside the pictures.
    pub icons: crate::set_icons::SetIcons,
    /// Whether [`Self::missing`] tells of missing pictures (Preferences).
    pub show_missing: bool,
    directory: PathBuf,
    worker: Option<(Sender<Job>, Receiver<Finished>)>,
    slots: HashMap<ArtKey, Slot>,
    frame: u64,
    wanted: Arc<Mutex<Wanted>>,
    /// Sizes asked for with no copy made yet: when each was first asked for without a break,
    /// and the frame it was last asked for in.
    steady: HashMap<ArtKey, (Instant, u64)>,
    /// For a frame once a size's wait is over: one first asked for in the last frame of a
    /// window resize gets no other.
    context: Option<egui::Context>,
    /// Copies made from a narrower picture (see [`Outcome::Interim`]) and when each is made
    /// again.
    retry: HashMap<ArtKey, Instant>,
    /// Copies asked for before the language changed: their results are dropped and asked for
    /// again.
    stale: HashSet<ArtKey>,
}

impl CardImages {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            icons: crate::set_icons::SetIcons::new(directory.clone()),
            show_missing: false,
            directory,
            worker: None,
            slots: HashMap::new(),
            frame: 0,
            wanted: Arc::default(),
            steady: HashMap::new(),
            context: None,
            retry: HashMap::new(),
            stale: HashSet::new(),
        }
    }

    /// Starts the worker on the first frame and uploads the images it finished. Call once
    /// per frame.
    pub fn poll(&mut self, context: &egui::Context) {
        self.icons.poll(context);
        self.frame += 1;
        if self.context.is_none() {
            self.context = Some(context.clone());
        }
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.frame = self.frame;
        }
        // A size not asked for in the last frame starts its wait again; one still waiting
        // needs a frame once its wait is over, though nothing else moves.
        let frame = self.frame;
        self.steady.retain(|_, (_, last)| *last + 1 >= frame);
        if !self.steady.is_empty() {
            context.request_repaint_after(STEADY);
        }
        if self.worker.is_none() {
            let (requests, queue) = mpsc::channel();
            let (fetches, fetch_queue) = mpsc::channel();
            let (finished, results) = mpsc::channel();
            let start = |name: &str, queue: Receiver<Job>, fetches: Option<Sender<Job>>| {
                let directory = self.directory.clone();
                let context = context.clone();
                let wanted = Arc::clone(&self.wanted);
                let finished = finished.clone();
                thread::Builder::new().name(name.into()).spawn(move || {
                    work(
                        &directory,
                        &queue,
                        &finished,
                        &context,
                        &wanted,
                        fetches.as_ref(),
                    );
                })
            };
            // Without the workers every card keeps its text tile, as if it had no image;
            // without the one that fetches, pictures not kept are marked failed.
            let _ = start("xmage-card-fetches", fetch_queue, None);
            if start("xmage-card-images", queue, Some(fetches)).is_ok() {
                self.worker = Some((requests, results));
            }
        }
        let Some((_, results)) = &self.worker else {
            return;
        };
        let mut uploaded = 0;
        while let Ok((key, outcome)) = results.try_recv() {
            if let Ok(mut wanted) = self.wanted.lock() {
                wanted.cards.remove(&key);
            }
            if self.stale.remove(&key) {
                self.slots.remove(&key);
                continue;
            }
            self.retry.remove(&key);
            let image = match outcome {
                Outcome::Image(image) => image,
                Outcome::Interim(image) => {
                    self.retry.insert(key.clone(), Instant::now() + RETRY_AFTER);
                    Some(image)
                }
                Outcome::Failed => {
                    self.slots.insert(
                        key,
                        Slot::Missing(Some((Instant::now() + RETRY_AFTER, Lookup::Normal))),
                    );
                    continue;
                }
                // Never sent: the worker hands it on.
                Outcome::Skipped | Outcome::Fetch => {
                    self.slots.remove(&key);
                    continue;
                }
            };
            let slot = match image {
                Some(image) => {
                    uploaded += 1;
                    Slot::Ready {
                        texture: context.load_texture(
                            format!("card {} {} {}", key.set, key.number, key.name),
                            image,
                            // Drawn at its own size (see `WIDEST`), a copy needs no mipmaps,
                            // which would soften it.
                            egui::TextureOptions::LINEAR,
                        ),
                        used: self.frame,
                    }
                }
                None => Slot::Missing(crate::stock_pictures::in_use().then(|| {
                    (
                        Instant::now() + crate::stock_pictures::RECHECK,
                        Lookup::StockOnly,
                    )
                })),
            };
            self.slots.insert(key, slot);
        }
        if uploaded > 0 && crate::wire::trace() {
            eprintln!("[images] {uploaded} uploaded");
        }
        self.evict();
    }

    /// Turns downloading on or off. Turned on, cards that found no picture try again.
    pub fn set_download(&mut self, download: bool) {
        let changed = self
            .wanted
            .lock()
            .map(|mut wanted| std::mem::replace(&mut wanted.download, download) != download)
            .unwrap_or(false);
        if changed && download {
            self.retry_missing();
        }
    }

    /// Sets the most bytes downloaded pictures may take, 0 for no limit. Past it, the pictures
    /// shown longest ago are removed as new ones come.
    pub fn set_cache_limit(&mut self, bytes: u64) {
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.cache_limit = bytes;
        }
    }

    /// Chooses where pictures not kept yet are downloaded from.
    pub fn set_source(&mut self, source: PictureSource) {
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.source = source;
        }
    }

    /// Chooses the language pictures are shown in; the cards shown reload in it.
    pub fn set_language(&mut self, language: &str) {
        let changed = self
            .wanted
            .lock()
            .map(|mut wanted| {
                std::mem::replace(&mut wanted.language, language.to_owned()) != language
            })
            .unwrap_or(false);
        if changed {
            // Those on their way are in the old language: dropped when they come.
            self.forget_where(|_| true);
        }
    }

    /// Forgets the copies of a printing's pictures, as after one is saved by hand: they are
    /// made again from the picture kept now.
    pub fn forget(&mut self, set: &str, number: &str) {
        let set = set.to_ascii_uppercase();
        self.forget_where(|key| key.set == set && key.number == number);
    }

    /// Forgets the copies `which` picks; those on their way, a copy made again among them, are
    /// waited for, dropped when they come and asked for again.
    fn forget_where(&mut self, which: impl Fn(&ArtKey) -> bool) {
        let on_the_way: Vec<ArtKey> = self
            .wanted
            .lock()
            .map(|wanted| {
                wanted
                    .cards
                    .keys()
                    .filter(|key| which(key))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.slots
            .retain(|key, slot| matches!(slot, Slot::Pending(_)) || !which(key));
        // Waited for until the stale result comes, so no second request races it.
        for key in on_the_way {
            self.slots
                .insert(key.clone(), Slot::Pending(Lookup::Normal));
            self.stale.insert(key);
        }
        self.retry.retain(|key, _| !which(key));
    }

    /// Lets cards without a picture look again, as after a download of pictures.
    pub fn retry_missing(&mut self) {
        // A stock-only lookup may predate the download. Ignore its answer and let
        // the next frame try the local catalogue as well, without racing two loads.
        self.slots.retain(|key, slot| {
            if matches!(slot, Slot::Pending(Lookup::StockOnly)) {
                self.stale.insert(key.clone());
            }
            !matches!(slot, Slot::Missing(_))
        });
    }

    /// The card's picture for drawing `pixels` screen pixels wide: a copy made for that width
    /// once there is one. The first call for a picture queues it; a new size of a picture
    /// already shown is queued once the card has kept it for [`STEADY`], and the nearest copy
    /// made shows meanwhile.
    pub fn texture_for(&mut self, card: &GameCard, pixels: f32) -> Option<TextureHandle> {
        self.texture(card, pixels, true)
    }

    /// As [`Self::texture_for`], for a picture shown at a size it keeps, such as the hover
    /// picture and the inspector: its copy is queued at once, with no wait for the size to
    /// settle. A view that borrowed the copy of the card on the table and stretched it (the
    /// hover in 0.2.0-rc.4, from the battlefield's copy about 150 pixels wide to 240) showed it
    /// blurred.
    pub fn texture_fixed(&mut self, card: &GameCard, pixels: f32) -> Option<TextureHandle> {
        self.texture(card, pixels, false)
    }

    /// Whether the card's picture for drawing `pixels` wide can't be had: none was found, the
    /// fetch failed, downloads are off with none kept, or the card names no printing. False
    /// while it loads, and always when the preference to say so is off.
    pub fn missing(&self, card: &GameCard, pixels: f32) -> bool {
        if !self.show_missing {
            return false;
        }
        let width = width_for(pixels);
        let key = if card.face_down {
            Some(ArtKey::card_back(width))
        } else {
            ArtKey::of(card, width)
        };
        key.is_none_or(|key| {
            matches!(
                self.slots.get(&key),
                Some(Slot::Missing(_) | Slot::Pending(Lookup::StockOnly))
            )
        })
    }

    /// The Magic card back for drawing `pixels` screen pixels wide, as the stock client shows
    /// face-down cards with its `cardback.jpg`: the copy kept in the pictures folder, else the
    /// stock picture folder's, else Scryfall's, fetched once and kept. None until it is at
    /// hand, or when it can't be had (downloads off and none kept): a drawn back shows then.
    pub fn card_back(&mut self, pixels: f32) -> Option<TextureHandle> {
        self.texture_by(ArtKey::card_back(width_for(pixels)), true)
    }

    /// A face-down card's picture is the card back.
    fn texture(&mut self, card: &GameCard, pixels: f32, wait: bool) -> Option<TextureHandle> {
        let width = width_for(pixels);
        let key = if card.face_down {
            ArtKey::card_back(width)
        } else {
            ArtKey::of(card, width)?
        };
        self.texture_by(key, wait)
    }

    fn texture_by(&mut self, key: ArtKey, wait: bool) -> Option<TextureHandle> {
        self.retry_due(&key);
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { texture, used }) => {
                *used = self.frame;
                return Some(texture.clone());
            }
            // Waiting for it, or no picture: kept wanted, or tried again once its time comes.
            Some(_) => {
                let _ = self.texture_of(key.clone());
            }
            None => {
                let nearest = self.nearest_ready(&key);
                if wait && nearest.is_some() && !self.held(&key) {
                    return nearest;
                }
                self.steady.remove(&key);
                let _ = self.texture_of(key);
                return nearest;
            }
        }
        self.nearest_ready(&key)
    }

    /// Asks again for a copy made from a narrower picture once its time comes; it shows until
    /// the new one is made.
    fn retry_due(&mut self, key: &ArtKey) {
        if self.retry.get(key).is_none_or(|at| Instant::now() < *at) {
            return;
        }
        self.retry.remove(key);
        let Some((requests, _)) = self.worker.as_ref() else {
            return;
        };
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.cards.insert(key.clone(), self.frame);
        }
        let _ = requests.send((key.clone(), Lookup::Normal));
    }

    /// The copy of the same picture closest to `key`'s width: the narrowest wider one, else
    /// the widest narrower one.
    fn nearest_ready(&mut self, key: &ArtKey) -> Option<TextureHandle> {
        let wanted = key.width;
        let (_, slot) = self
            .slots
            .iter_mut()
            .filter(|(other, slot)| matches!(slot, Slot::Ready { .. }) && other.same_picture(key))
            .min_by_key(|(other, _)| (other.width < wanted, other.width.abs_diff(wanted)))?;
        match slot {
            Slot::Ready { texture, used } => {
                *used = self.frame;
                Some(texture.clone())
            }
            _ => None,
        }
    }

    /// Notes that `key`'s size is asked for in this frame: whether it has been, without a
    /// frame's break, for [`STEADY`].
    fn held(&mut self, key: &ArtKey) -> bool {
        let now = Instant::now();
        let frame = self.frame;
        let (since, last) = self.steady.entry(key.clone()).or_insert((now, frame));
        if *last + 1 < frame {
            *since = now;
        }
        *last = frame;
        let waited = now.duration_since(*since);
        if waited < STEADY
            && let Some(context) = &self.context
        {
            context.request_repaint_after(STEADY - waited);
        }
        waited >= STEADY
    }

    fn texture_of(&mut self, key: ArtKey) -> Option<TextureHandle> {
        let mut lookup = Lookup::Normal;
        if let Some(Slot::Missing(Some((retry, source)))) = self.slots.get(&key) {
            let remaining = retry.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                if let Some(context) = &self.context {
                    context.request_repaint_after(remaining);
                }
                return None;
            }
            lookup = *source;
            self.slots.remove(&key);
        }
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { texture, used }) => {
                *used = self.frame;
                Some(texture.clone())
            }
            Some(Slot::Pending(_)) => {
                if let Ok(mut wanted) = self.wanted.lock()
                    && let Some(seen) = wanted.cards.get_mut(&key)
                {
                    *seen = self.frame;
                }
                None
            }
            Some(Slot::Missing(_)) => None,
            None => {
                let (requests, _) = self.worker.as_ref()?;
                if let Ok(mut wanted) = self.wanted.lock() {
                    wanted.cards.insert(key.clone(), self.frame);
                }
                if requests.send((key.clone(), lookup)).is_ok() {
                    self.slots.insert(key, Slot::Pending(lookup));
                }
                None
            }
        }
    }

    fn evict(&mut self) {
        for (large, most) in [(false, MAX_TEXTURES), (true, MAX_FULL_TEXTURES)] {
            let mut ready: Vec<_> = self
                .slots
                .iter()
                // A picture drawn in the last frame stays, however many are: dropping it would
                // only load it again at once. (This runs in `poll`, before the frame draws.)
                .filter_map(|(key, slot)| match slot {
                    Slot::Ready { used, .. }
                        if (key.width > TABLE_WIDTH) == large && *used + 1 < self.frame =>
                    {
                        Some((*used, key.clone()))
                    }
                    _ => None,
                })
                .collect();
            if ready.len() <= most {
                continue;
            }
            ready.sort_unstable_by_key(|(used, _)| *used);
            let excess = ready.len() - most;
            for (_, key) in ready.into_iter().take(excess) {
                // An evicted card reloads from the catalogue cache when it is shown again.
                self.slots.remove(&key);
                self.retry.remove(&key);
            }
        }
    }
}

fn work(
    directory: &std::path::Path,
    queue: &Receiver<Job>,
    finished: &Sender<Finished>,
    context: &egui::Context,
    wanted: &Mutex<Wanted>,
    // Where a picture that needs the network goes; none for the worker that fetches.
    fetches: Option<&Sender<Job>>,
) {
    let mut store = Store::open(directory).ok();
    // The card back is kept as a file in the pictures folder, beside the pictures file.
    let pictures = store
        .as_ref()
        .and_then(|store| store.folder(crate::locations::Place::Pictures).ok())
        .unwrap_or_else(|| directory.to_owned());
    let mut last_fetch: Option<Instant> = None;
    // Pictures whose larger size couldn't be fetched, and until when it isn't tried again.
    let mut no_larger = NoLarger::default();
    let mut loaded = 0_usize;
    while let Ok((key, lookup)) = queue.recv() {
        // The size limit is kept at the first picture and every 40 after it; a failed trim only
        // means it is tried again.
        let limit = wanted.lock().map_or(0, |wanted| wanted.cache_limit);
        if loaded.is_multiple_of(40)
            && limit > 0
            && fetches.is_none()
            && let Some(store) = &mut store
        {
            let _ = store.trim_picture_cache(limit);
        }
        loaded += 1;
        let shown = || wanted.lock().is_ok_and(|wanted| wanted.shown(&key));
        let (download, source, language) = wanted
            .lock()
            .map(|wanted| {
                (
                    wanted.download,
                    wanted.source.clone(),
                    wanted.language.clone(),
                )
            })
            .unwrap_or((false, PictureSource::default(), "en".to_owned()));
        let outcome = match &store {
            _ if lookup == Lookup::StockOnly => {
                let bytes = if key.back {
                    crate::stock_pictures::card_back()
                } else {
                    stock_picture(&key)
                };
                Outcome::Image(
                    bytes
                        .as_deref()
                        .and_then(|bytes| texture_image(bytes, key.width)),
                )
            }
            _ if key.back => load_back(
                &pictures,
                key.width,
                &mut last_fetch,
                download,
                fetches.is_none(),
            ),
            Some(store) => {
                let settings = Settings {
                    download,
                    source: &source,
                    language: &language,
                };
                load(
                    store,
                    &key,
                    (&mut last_fetch, &mut no_larger),
                    shown,
                    &settings,
                    fetches.is_none(),
                )
            }
            None => Outcome::Image(None),
        };
        let outcome = match (outcome, fetches) {
            (Outcome::Fetch, Some(fetches)) => match fetches.send((key.clone(), Lookup::Normal)) {
                Ok(()) => continue,
                Err(_) => Outcome::Failed,
            },
            (outcome, _) => outcome,
        };
        if finished.send((key, outcome)).is_err() {
            return;
        }
        context.request_repaint();
    }
}

/// The file the Magic card back is kept in, in the pictures folder.
pub const CARD_BACK_FILE: &str = "card-back.jpg";
/// Scryfall's picture of the Magic card back (its `card_back_id` for every ordinary card),
/// 672 by 936 pixels.
const CARD_BACK_ADDRESS: &str =
    "https://backs.scryfall.io/large/0/a/0aeebaf5-8c7d-4636-9e82-8c27447861f7.jpg";

/// The card back's copy `width` pixels wide: from the kept file, else the stock picture
/// folder's `default/cardback.jpg`, else fetched from Scryfall (by the worker that fetches,
/// `may_fetch`, while downloads are on) and kept.
fn load_back(
    directory: &std::path::Path,
    width: u32,
    last_fetch: &mut Option<Instant>,
    download: bool,
    may_fetch: bool,
) -> Outcome {
    let kept = directory.join(CARD_BACK_FILE);
    if let Some(image) = std::fs::read(&kept)
        .ok()
        .and_then(|bytes| texture_image(&bytes, width))
    {
        return Outcome::Image(Some(image));
    }
    if let Some(image) =
        crate::stock_pictures::card_back().and_then(|bytes| texture_image(&bytes, width))
    {
        return Outcome::Image(Some(image));
    }
    if !download {
        return Outcome::Image(None);
    }
    if !may_fetch {
        return Outcome::Fetch;
    }
    match fetch(CARD_BACK_ADDRESS, false, last_fetch, &NEVER_STOPPED) {
        Fetched::Bytes(bytes) => match texture_image(&bytes, width) {
            Some(image) => {
                // Written whole under another name first, so a half-written file is never
                // read as the back; failing only means it is fetched again next session.
                let partial = directory.join(format!("{CARD_BACK_FILE}.part"));
                if std::fs::write(&partial, &bytes).is_ok() {
                    let _ = std::fs::rename(&partial, &kept);
                }
                Outcome::Image(Some(image))
            }
            None => Outcome::Image(None),
        },
        Fetched::NotFound => Outcome::Image(None),
        Fetched::Failed(_) | Fetched::Unreachable(_) | Fetched::Broken { .. } => Outcome::Failed,
    }
}

/// How pictures are found: whether they may be downloaded, from where, and in which language.
struct Settings<'a> {
    download: bool,
    source: &'a PictureSource,
    language: &'a str,
}

/// A saved or cached picture loads at once; one that must be fetched is passed over when the
/// card is no longer `shown`, and not fetched at all while downloading is off (the English
/// picture shows meanwhile when the language's isn't kept). Without `may_fetch`, a picture
/// that needs the network is [`Outcome::Fetch`].
fn load(
    store: &Store,
    key: &ArtKey,
    (last_fetch, no_larger): (&mut Option<Instant>, &mut NoLarger),
    shown: impl Fn() -> bool,
    settings: &Settings<'_>,
    may_fetch: bool,
) -> Outcome {
    let Some(mut art) = store
        .card_art(&key.set, &key.number, &key.name, key.token, key.variant)
        .ok()
        .flatten()
    else {
        return Outcome::Image(
            stock_picture(key)
                .as_deref()
                .and_then(|bytes| texture_image(bytes, key.width)),
        );
    };
    // A failed lookup only means the English picture shows.
    let _ = store.localize(&mut art, settings.source, settings.language);
    // A kept picture shown now stays longest under the size limit; failing only means it may
    // go sooner.
    if art.bytes.is_some() {
        let _ = store.touch_picture(&art, settings.language);
    } else {
        // The stock client's picture, when its folder is in use, is shown as it is there and
        // not copied into the client's own store.
        art.bytes = stock_picture(key);
    }
    let fetching = art.localized.is_some() || (art.bytes.is_none() && art.link.is_some());
    if fetching && !settings.download {
        return Outcome::Image(
            art.bytes
                .as_deref()
                .and_then(|bytes| texture_image(bytes, key.width)),
        );
    }
    if !may_fetch {
        let kept = if fetching {
            None
        } else {
            art.bytes
                .clone()
                .or_else(|| store.kept_picture(&art).ok().flatten())
        };
        let Some(bytes) = kept else {
            return Outcome::Fetch;
        };
        let have = picture_width(&bytes).unwrap_or(u32::MAX);
        // Only a printing has larger Scryfall sizes; a picture known by its address alone,
        // such as the GrabBag source's, is made at once.
        if settings.download
            && art.printing.is_some()
            && larger_size(have, key.width).is_some()
            && !store.saved_by_hand(&art).unwrap_or(true)
        {
            return Outcome::Fetch;
        }
        return Outcome::Image(texture_image(&bytes, key.width));
    }
    if fetching && !shown() {
        return Outcome::Skipped;
    }
    let download = art.bytes.is_none() && art.link.is_some();
    match fetch_art(store, &art, settings.source, last_fetch, &NEVER_STOPPED) {
        None if download => Outcome::Failed,
        None => Outcome::Image(None),
        Some(bytes) => {
            let have = picture_width(&bytes).unwrap_or(u32::MAX);
            let wider = settings.download && larger_size(have, key.width).is_some();
            if wider && !shown() {
                return Outcome::Skipped;
            }
            if !wider {
                return Outcome::Image(texture_image(&bytes, key.width));
            }
            match larger(
                store,
                &art,
                (have, key.width),
                settings,
                (last_fetch, no_larger),
            ) {
                Some(bytes) => Outcome::Image(texture_image(&bytes, key.width)),
                // Tried again later when the larger size failed to come (noted in
                // `no_larger`); a picture with no larger size is drawn as it is.
                None => {
                    let failed = art.printing.clone().is_some_and(|printing| {
                        no_larger.failed.contains_key(&(printing, art.face))
                    });
                    match texture_image(&bytes, key.width) {
                        Some(image) if failed => Outcome::Interim(image),
                        image => Outcome::Image(image),
                    }
                }
            }
        }
    }
}

/// Larger pictures that didn't come: per printing face, when one that failed is asked for
/// again; and the addresses Scryfall has no picture at, not asked for again in this run.
#[derive(Default)]
struct NoLarger {
    failed: HashMap<(String, usize), Instant>,
    missing: HashSet<String>,
}

/// Scryfall's sizes of a card picture and their widths in pixels.
const SCRYFALL_SIZES: [(&str, u32); 3] = [("normal", 488), ("large", 672), ("png", 745)];

/// The Scryfall size to fetch for a copy `width` pixels wide made from a picture `have` pixels
/// wide: the narrowest that covers the copy, else the widest there is; none when the picture
/// covers it already or nothing wider exists.
fn larger_size(have: u32, width: u32) -> Option<(&'static str, u32)> {
    if have >= width {
        return None;
    }
    let mut wider = SCRYFALL_SIZES.into_iter().filter(|(_, size)| *size > have);
    wider
        .clone()
        .find(|(_, size)| *size >= width)
        .or_else(|| wider.next_back())
}

/// A picture's width in pixels, read from its header.
fn picture_width(bytes: &[u8]) -> Option<u32> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .map(|(width, _)| width)
}

/// The art's picture at a Scryfall size wide enough for a copy `width` pixels wide, fetched
/// and kept in place of the narrower one: whichever source a player chose (Scryfall's small or
/// normal size, Gatherer, the stock client's folder, an older client's kept pictures), a copy
/// is never made by stretching a smaller picture while a larger one exists. A picture saved by
/// hand stays as it is. `have` is the width of the picture at hand. None when there is none
/// to fetch, or the fetch failed (it is tried
/// again after [`RETRY_AFTER`]).
fn larger(
    store: &Store,
    art: &catalogue::CardArt,
    (have, width): (u32, u32),
    settings: &Settings<'_>,
    (last_fetch, no_larger): (&mut Option<Instant>, &mut NoLarger),
) -> Option<Vec<u8>> {
    let printing = art.printing.clone()?;
    let tried = (printing, art.face);
    // One that failed to come is asked for again after RETRY_AFTER.
    if no_larger
        .failed
        .get(&tried)
        .is_some_and(|until| Instant::now() < *until)
    {
        return None;
    }
    if store.saved_by_hand(art).unwrap_or(true) {
        return None;
    }
    let (size, _) = larger_size(have, width)?;
    // In the language shown, when its picture is the one kept: only from Scryfall (see
    // `Store::localize`); from another source the English picture shows, and is the one made
    // larger.
    let language = (settings.language != "en"
        && settings.source.is_scryfall()
        && store.has_localized(art, settings.language).unwrap_or(false))
    .then_some(settings.language);
    let address = catalogue::scryfall_address(art, size, language)?;
    if no_larger.missing.contains(&address) {
        return None;
    }
    let any_host = false;
    match fetch(&address, any_host, last_fetch, &NEVER_STOPPED) {
        Fetched::Bytes(bytes) => {
            no_larger.failed.remove(&tried);
            match language {
                Some(language) => {
                    let mut art = art.clone();
                    art.localized = Some(language.to_owned());
                    let _ = store.cache_localized(&art, Some(&bytes));
                }
                None => {
                    keep(store, art, &bytes);
                }
            }
            Some(bytes)
        }
        Fetched::NotFound => {
            no_larger.failed.remove(&tried);
            no_larger.missing.insert(address);
            None
        }
        Fetched::Failed(_) | Fetched::Unreachable(_) | Fetched::Broken { .. } => {
            no_larger.failed.insert(tried, Instant::now() + RETRY_AFTER);
            None
        }
    }
}

/// The stock XMage client's picture of the card, when its folder is in use and has one.
fn stock_picture(key: &ArtKey) -> Option<Vec<u8>> {
    crate::stock_pictures::find(&key.set, &key.number, &key.name, key.token, key.variant)
}

/// The art's picture: in its language when it is to be fetched in one (kept, or noted as not
/// on Scryfall), else the kept English one, else downloaded from the source and kept.
pub fn fetch_art(
    store: &Store,
    art: &catalogue::CardArt,
    source: &PictureSource,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
) -> Option<Vec<u8>> {
    // Failed cache writes only mean a picture is fetched again next session.
    match fetch_localized(art, source, last_fetch, stop) {
        Some(Fetched::Bytes(bytes)) => {
            let _ = store.cache_localized(art, Some(&bytes));
            return Some(bytes);
        }
        Some(Fetched::NotFound) => {
            let _ = store.cache_localized(art, None);
        }
        // Tried again another time; the English picture shows meanwhile.
        Some(Fetched::Failed(_) | Fetched::Unreachable(_) | Fetched::Broken { .. }) | None => {}
    }
    if let Some(bytes) = art
        .bytes
        .clone()
        .or_else(|| store.kept_picture(art).ok().flatten())
    {
        return Some(bytes);
    }
    let (address, any_host) = catalogue::art_address(art, source)?;
    let Fetched::Bytes(bytes) = fetch(&address, any_host, last_fetch, stop) else {
        return None;
    };
    // A picture not kept is only fetched again next time; it still shows now.
    keep(store, art, &bytes);
    Some(bytes)
}

/// The art's picture in the language it is to be fetched in, from Scryfall, when it is to be
/// fetched in one: only when Scryfall has a high-resolution scan of it, else not found (the
/// English one shows). None when there is no language to fetch it in. Nothing is kept here.
pub fn fetch_localized(
    art: &catalogue::CardArt,
    source: &PictureSource,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
) -> Option<Fetched> {
    let (address, size) = catalogue::localized_address(art, source)?;
    Some(
        match fetch_by(&address, last_fetch, stop, catalogue::fetch_card_entry) {
            Fetched::Bytes(entry) => match catalogue::sharp_picture_link(&entry, art.face, size) {
                Some(Some(link)) => fetch(&link, false, last_fetch, stop),
                Some(None) => Fetched::NotFound,
                None => Fetched::Broken {
                    why: format!("{address}: no picture link in Scryfall's answer"),
                    read: false,
                },
            },
            other => other,
        },
    )
}

/// The width of the copy for a card drawn `pixels` screen pixels wide: its own, in whole
/// pixels, up to [`WIDEST`].
fn width_for(pixels: f32) -> u32 {
    (pixels.round().max(1.0) as u32).min(WIDEST)
}

/// [`width_for`], for the tests of views that draw copies.
#[cfg(test)]
pub fn width_for_test(pixels: f32) -> u32 {
    width_for(pixels)
}

/// The pixels high a copy `width` pixels wide is: as a card is drawn.
fn height_for(width: u32) -> u32 {
    ((width as f32 * crate::board::CARD_ASPECT).round() as u32).max(1)
}

/// A copy of a picture made ready to upload, the size a card `width` pixels wide is drawn at:
/// resized with Lanczos's filter, the sharpest of those at hand, so card text reads as clearly
/// as the size allows.
fn texture_image(bytes: &[u8], width: u32) -> Option<ColorImage> {
    let image = catalogue::decode_image(bytes).ok()?;
    let height = height_for(width);
    let image = if (image.width(), image.height()) == (width, height) {
        image
    } else {
        image::imageops::resize(&image, width, height, FilterType::Lanczos3)
    };
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

/// What a download gave.
pub enum Fetched {
    Bytes(Vec<u8>),
    /// The address has no picture, as for a card never printed in a language.
    NotFound,
    /// The server answered without the picture, or it was stopped, and why: the address and
    /// the error.
    Failed(String),
    /// No answer from the server (name lookup, connection, timeout), and why.
    Unreachable(String),
    /// The server answered 200 but the body couldn't be read (`read`) or isn't a picture.
    Broken {
        why: String,
        read: bool,
    },
}

/// Until when every download waits after a server said "too many requests": one pause shared
/// by all, so several downloads at once don't each wait and then all ask again together.
static PAUSED_UNTIL: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// Waits out a shared pause, if one is set, in short steps so `stop` ends the wait; false when
/// stopped.
fn wait_out_pause(stop: &AtomicBool) -> bool {
    let until = *PAUSED_UNTIL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(until) = until {
        while Instant::now() < until {
            if stop.load(std::sync::atomic::Ordering::Acquire) {
                return false;
            }
            thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(250)),
            );
        }
    }
    !stop.load(std::sync::atomic::Ordering::Acquire)
}

/// For fetches nothing stops, as the table's own picture loading.
pub static NEVER_STOPPED: AtomicBool = AtomicBool::new(false);

/// Keeps a downloaded picture, trying again twice when the catalogue is busy with another
/// writer; a picture that still can't be kept is logged.
pub fn keep(store: &Store, art: &catalogue::CardArt, bytes: &[u8]) -> bool {
    keep_or_why(store, art, bytes).is_ok()
}

/// As [`keep`], with why a picture couldn't be kept.
pub fn keep_or_why(
    store: &Store,
    art: &catalogue::CardArt,
    bytes: &[u8],
) -> std::result::Result<(), String> {
    retried(|| store.cache_art(art, bytes))
}

/// Keeps the art's picture in its language, or notes that Scryfall has none sharp in it
/// (`None`), trying again twice when the catalogue is busy, as [`keep_or_why`].
pub fn keep_localized_or_why(
    store: &Store,
    art: &catalogue::CardArt,
    bytes: Option<&[u8]>,
) -> std::result::Result<(), String> {
    retried(|| store.cache_localized(art, bytes))
}

/// A write to the pictures, tried again twice when the catalogue is busy with another writer;
/// why, when it still fails.
fn retried(write: impl Fn() -> anyhow::Result<()>) -> std::result::Result<(), String> {
    for attempt in 0..3_u64 {
        match write() {
            Ok(()) => return Ok(()),
            Err(error) if attempt == 2 => {
                eprintln!("A downloaded picture couldn't be kept: {error:#}");
                return Err(format!("{error:#}"));
            }
            Err(_) => thread::sleep(Duration::from_millis(200 * (attempt + 1))),
        }
    }
    Err("not kept".to_owned())
}

/// Downloads one picture, waiting out a rate limit up to twice, each time longer. A picture
/// from Scryfall's file hosts, which have no rate limit, comes at once; from anywhere else
/// (Scryfall's API for other languages, Gatherer, imgur, your own address) after a polite
/// pause since the last.
pub fn fetch(
    link: &str,
    any_host: bool,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
) -> Fetched {
    fetch_by(link, last_fetch, stop, |link| {
        catalogue::fetch_picture(link, any_host)
    })
}

/// As [`fetch`], with `get` doing the download: a picture, or Scryfall's entry for a printing.
fn fetch_by(
    link: &str,
    last_fetch: &mut Option<Instant>,
    stop: &AtomicBool,
    get: impl Fn(&str) -> std::result::Result<Vec<u8>, ImageFetchError>,
) -> Fetched {
    let unlimited = catalogue::is_unlimited_picture_host(link);
    for attempt in 0..3_u32 {
        if !wait_out_pause(stop) {
            return Fetched::Failed("stopped".to_owned());
        }
        if !unlimited {
            if let Some(previous) = *last_fetch {
                thread::sleep(FETCH_SPACING.saturating_sub(previous.elapsed()));
            }
            *last_fetch = Some(Instant::now());
        }
        match get(link) {
            Ok(bytes) => return Fetched::Bytes(bytes),
            Err(ImageFetchError::RateLimited) if attempt < 2 => {
                // The first to hear it sets the pause; the others find it set.
                let until = Instant::now() + RATE_LIMIT_PAUSE * (attempt + 1);
                let mut paused = PAUSED_UNTIL
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if paused.is_none_or(|set| set < until) {
                    *paused = Some(until);
                }
            }
            Err(ImageFetchError::RateLimited) => {
                eprintln!("Scryfall is still rate limiting card images; skipping {link}");
                return Fetched::Failed(format!(
                    "{link}: too many requests (HTTP 429), still after waiting twice"
                ));
            }
            Err(ImageFetchError::NotFound) => return Fetched::NotFound,
            Err(ImageFetchError::Failed(error)) => {
                eprintln!("Card image {link} unavailable: {error:#}");
                return Fetched::Failed(format!("{link}: {error:#}"));
            }
            Err(ImageFetchError::Unreachable(error)) => {
                eprintln!("Card image {link} unavailable: {error:#}");
                return Fetched::Unreachable(format!("{link}: {error:#}"));
            }
            Err(ImageFetchError::Broken { error, read }) => {
                eprintln!("Card image {link} unavailable: {error:#}");
                return Fetched::Broken {
                    why: format!("{link}: {error:#}"),
                    read,
                };
            }
        }
    }
    Fetched::Failed(format!("{link}: no answer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_down_card_is_drawn_with_the_card_back_kept_in_the_pictures_folder() {
        let directory = tempfile::tempdir().unwrap();
        let mut last_fetch = None;
        // None kept and downloads off: no picture, and the drawn back shows.
        assert!(matches!(
            load_back(directory.path(), 100, &mut last_fetch, false, true),
            Outcome::Image(None)
        ));
        // Downloads on, the worker that copies kept pictures hands the fetch on.
        assert!(matches!(
            load_back(directory.path(), 100, &mut last_fetch, true, false),
            Outcome::Fetch
        ));
        // A kept back is copied at the width asked for, as a card is drawn, network or not.
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(67, 93, image::Rgba([86, 58, 36, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        std::fs::write(directory.path().join(CARD_BACK_FILE), bytes).unwrap();
        match load_back(directory.path(), 100, &mut last_fetch, false, false) {
            Outcome::Image(Some(image)) => assert_eq!(image.size, [100, height_for(100) as usize]),
            _ => panic!("the kept card back wasn't loaded"),
        }
        assert!(last_fetch.is_none(), "nothing was fetched");
        // Every face-down card asks for the same back, whatever its printing.
        let mut card = GameCard {
            set: "XMAGE".into(),
            number: "0".into(),
            face_down: true,
            ..GameCard::default()
        };
        assert!(ArtKey::of(&card, 100).is_none());
        card.face_down = false;
        assert!(ArtKey::of(&card, 100).is_some_and(|key| !key.back));
        assert!(ArtKey::card_back(100).same_picture(&ArtKey::card_back(240)));
        assert!(!ArtKey::card_back(100).same_picture(&ArtKey::of(&card, 100).unwrap()));
        // A token copy of a card is pictured as that card; a token sent without a number, by
        // its art variant among the tokens.
        let copy = GameCard {
            set: "DDK".into(),
            number: "4".into(),
            art_name: "Wall of Omens".into(),
            token: true,
            card_picture: true,
            ..GameCard::default()
        };
        assert!(ArtKey::of(&copy, 100).is_some_and(|key| !key.token));
        // A catalogue's token printing, with its own number in its token set, stays a token.
        let saproling = GameCard {
            set: "TDOM".into(),
            number: "8".into(),
            art_name: "Saproling".into(),
            token: true,
            ..GameCard::default()
        };
        assert!(ArtKey::of(&saproling, 100).is_some_and(|key| key.token));
        let soldier = GameCard {
            set: "DOM".into(),
            art_name: "Soldier Token".into(),
            token: true,
            image_number: 1,
            ..GameCard::default()
        };
        assert!(ArtKey::of(&soldier, 100).is_some_and(|key| key.token));
    }

    #[test]
    fn a_visible_stock_miss_is_rechecked_without_downloads() {
        let mut images = CardImages::new(std::env::temp_dir());
        let (requests, queue) = mpsc::channel();
        let (_finished, results) = mpsc::channel();
        images.worker = Some((requests, results));
        let key = ArtKey {
            set: "GTC".into(),
            number: "34".into(),
            name: "Enter the Infinite".into(),
            token: false,
            variant: 0,
            width: 150,
            back: false,
        };
        for mode in [Lookup::StockOnly, Lookup::Normal] {
            images.slots.insert(
                key.clone(),
                Slot::Missing(Some((Instant::now() + RETRY_AFTER, mode))),
            );
            assert!(images.texture_of(key.clone()).is_none());
            assert!(queue.try_recv().is_err());
            images
                .slots
                .insert(key.clone(), Slot::Missing(Some((Instant::now(), mode))));
            images.texture_of(key.clone());
            images.texture_of(key.clone());
            assert_eq!(queue.try_recv().unwrap(), (key.clone(), mode));
            assert!(queue.try_recv().is_err());
        }
    }

    #[test]
    fn a_download_during_a_stock_check_refreshes_the_local_picture() {
        let context = egui::Context::default();
        let mut images = CardImages::new(std::env::temp_dir());
        let (requests, queue) = mpsc::channel();
        let (finished, results) = mpsc::channel();
        images.worker = Some((requests, results));
        let card = GameCard {
            face_down: true,
            ..Default::default()
        };
        let key = ArtKey::card_back(150);
        images.slots.insert(
            key.clone(),
            Slot::Missing(Some((Instant::now(), Lookup::StockOnly))),
        );
        images.card_back(150.0);
        assert_eq!(queue.try_recv().unwrap().1, Lookup::StockOnly);
        assert!(!images.missing(&card, 150.0));
        images.show_missing = true;
        assert!(images.missing(&card, 150.0));
        images.retry_missing();
        images.card_back(150.0);
        assert!(queue.try_recv().is_err());
        finished.send((key.clone(), Outcome::Image(None))).unwrap();
        images.poll(&context);
        images.card_back(150.0);
        assert_eq!(queue.try_recv().unwrap(), (key, Lookup::Normal));
    }

    #[test]
    fn cards_off_the_screen_are_not_wanted() {
        let key = |name: &str| ArtKey {
            set: "M19".into(),
            number: "1".into(),
            name: name.into(),
            token: false,
            variant: 0,
            width: TABLE_WIDTH,
            back: false,
        };
        let mut wanted = Wanted {
            frame: 10,
            ..Wanted::default()
        };
        wanted.cards.insert(key("Shown"), 10);
        wanted.cards.insert(key("Just drawn"), 8);
        wanted.cards.insert(key("Paged away"), 7);
        assert!(wanted.shown(&key("Shown")));
        assert!(wanted.shown(&key("Just drawn")), "a frame or two of slack");
        assert!(!wanted.shown(&key("Paged away")));
        assert!(!wanted.shown(&key("Never asked")));
    }

    #[test]
    fn a_new_size_waits_until_the_card_keeps_it() {
        let mut images = CardImages::new(std::env::temp_dir());
        let key = |width| ArtKey {
            set: "M19".into(),
            number: "1".into(),
            name: "Shock".into(),
            token: false,
            variant: 0,
            width,
            back: false,
        };
        images.frame = 1;
        assert!(!images.held(&key(90)));
        // Asked for in every frame, it is held once STEADY has passed.
        images.frame = 2;
        assert!(!images.held(&key(90)));
        std::thread::sleep(STEADY);
        images.frame = 3;
        assert!(images.held(&key(90)));
        // A size skipped for a frame, as a growing card's are, waits again.
        images.frame = 5;
        assert!(!images.held(&key(90)));
        assert!(key(90).same_picture(&key(240)));
        assert!(!key(90).same_picture(&ArtKey {
            variant: 1,
            ..key(90)
        }));
    }

    #[test]
    fn a_picture_at_a_size_it_keeps_asks_for_its_copy_at_once() {
        let context = egui::Context::default();
        let mut images = CardImages::new(std::env::temp_dir());
        let (requests, queue) = mpsc::channel();
        let (_finished, results) = mpsc::channel();
        images.worker = Some((requests, results));
        let card = GameCard {
            name: "Raucous Theater".into(),
            art_name: "Raucous Theater".into(),
            set: "MKM".into(),
            number: "266".into(),
            ..GameCard::default()
        };
        // The battlefield's copy, about 150 pixels wide as in the owner's game.
        let table = ArtKey::of(&card, 152).unwrap();
        let texture = context.load_texture(
            "table copy",
            ColorImage::new([152, 212], vec![egui::Color32::WHITE; 152 * 212]),
            egui::TextureOptions::LINEAR,
        );
        images.slots.insert(
            table,
            Slot::Ready {
                texture: texture.clone(),
                used: 0,
            },
        );
        images.frame = 1;
        // A card on the table at a new size shows the copy at hand and waits.
        let shown = images.texture_for(&card, 240.0).unwrap();
        assert_eq!(shown.id(), texture.id());
        assert!(queue.try_recv().is_err());
        // The hover's picture shows it only while its own copy is made.
        let shown = images.texture_fixed(&card, 240.0).unwrap();
        assert_eq!(shown.id(), texture.id());
        assert_eq!(queue.try_recv().unwrap().0.width, 240);
    }

    #[test]
    fn a_copy_of_a_kept_picture_never_waits_for_the_network() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let key = ArtKey {
            set: "SWS".into(),
            number: "1".into(),
            name: "Admiral Ackbar".into(),
            token: false,
            variant: 0,
            width: 240,
            back: false,
        };
        let source = PictureSource::default();
        let settings = Settings {
            download: true,
            source: &source,
            language: "en",
        };
        let local_for = |store: &Store, key: &ArtKey| {
            let mut last_fetch = None;
            let mut no_larger = NoLarger::default();
            let outcome = load(
                store,
                key,
                (&mut last_fetch, &mut no_larger),
                || true,
                &settings,
                false,
            );
            // The worker that makes copies never fetched.
            assert!(last_fetch.is_none());
            outcome
        };
        let local = |store: &Store| local_for(store, &key);
        let picture = |width: u32| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::new(width, width * 7 / 5))
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let art = store
            .card_art("SWS", "1", "Admiral Ackbar", false, 0)
            .unwrap()
            .unwrap();
        // Not kept: handed to the worker that fetches.
        assert!(matches!(local(&store), Outcome::Fetch));
        // Kept wide enough: its copy is made at once.
        store.cache_art(&art, &picture(300)).unwrap();
        let Outcome::Image(Some(copy)) = local(&store) else {
            panic!("no copy made");
        };
        assert_eq!(copy.size[0], 240);
        // Kept narrower than the card: a GrabBag picture, known by its address only, has no
        // larger size to fetch; its copy is made at once.
        store.cache_art(&art, &picture(100)).unwrap();
        let Outcome::Image(Some(copy)) = local(&store) else {
            panic!("no copy made");
        };
        assert_eq!(copy.size[0], 240);
        // A printing's picture kept narrower: a larger size is fetched, by the other worker.
        let face = catalogue::Face {
            name: "Typhoid Rats".into(),
            ..catalogue::Face::default()
        };
        store
            .insert_test_printing("rats", "Typhoid Rats", "M15", "118", &[face])
            .unwrap();
        let rats = ArtKey {
            set: "M15".into(),
            number: "118".into(),
            name: "Typhoid Rats".into(),
            ..key.clone()
        };
        let art = store
            .card_art("M15", "118", "Typhoid Rats", false, 0)
            .unwrap()
            .unwrap();
        assert!(art.printing.is_some());
        store.cache_art(&art, &picture(300)).unwrap();
        assert!(matches!(local_for(&store, &rats), Outcome::Image(Some(_))));
        store.cache_art(&art, &picture(100)).unwrap();
        assert!(matches!(local_for(&store, &rats), Outcome::Fetch));
    }

    #[test]
    fn copies_drawn_in_the_last_frame_stay_and_a_saved_picture_replaces_its_copies() {
        let context = egui::Context::default();
        let directory = tempfile::tempdir().unwrap();
        let mut images = CardImages::new(directory.path().to_owned());
        let image = egui::ColorImage::new([4, 4], vec![egui::Color32::BLACK; 16]);
        let texture = context.load_texture("test", image, egui::TextureOptions::LINEAR);
        let key = |number: usize| ArtKey {
            set: "M19".into(),
            number: number.to_string(),
            name: "Card".into(),
            token: false,
            variant: 0,
            width: TABLE_WIDTH + 100,
            back: false,
        };
        // A catalogue page at 250%: 20 copies wider than the table's drawn in the frame before
        // `poll` (the frame counted up to 7) evicts, and 20 drawn earlier.
        images.frame = 7;
        for number in 0..40 {
            let used = if number < 20 { 6 } else { 2 };
            images.slots.insert(
                key(number),
                Slot::Ready {
                    texture: texture.clone(),
                    used,
                },
            );
        }
        images.evict();
        // Of those drawn earlier 12 are kept; the 20 drawn stay.
        assert_eq!(images.slots.len(), 32);
        assert!((0..20).all(|number| images.slots.contains_key(&key(number))));
        // A picture saved by hand for M19 #3: its copies are made again.
        images.forget("m19", "3");
        assert!(!images.slots.contains_key(&key(3)));
        assert_eq!(images.slots.len(), 31);
    }

    #[test]
    fn a_copy_stretched_for_want_of_a_larger_size_is_made_again_and_a_language_change_drops_old_results()
     {
        let context = egui::Context::default();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut images = CardImages::new(directory.path().to_owned());
        let face = catalogue::Face {
            name: "Typhoid Rats".into(),
            ..catalogue::Face::default()
        };
        store
            .insert_test_printing("rats", "Typhoid Rats", "M15", "118", &[face])
            .unwrap();
        let card = GameCard {
            name: "Typhoid Rats".into(),
            art_name: "Typhoid Rats".into(),
            set: "M15".into(),
            number: "118".into(),
            ..GameCard::default()
        };
        let key = ArtKey::of(&card, 240).unwrap();
        // Kept 100 pixels wide; the larger size failed a moment ago.
        let art = store
            .card_art("M15", "118", "Typhoid Rats", false, 0)
            .unwrap()
            .unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(100, 140))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        store.cache_art(&art, bytes.get_ref()).unwrap();
        let mut no_larger = NoLarger::default();
        no_larger
            .failed
            .insert(("rats".to_owned(), 0), Instant::now() + RETRY_AFTER);
        let source = PictureSource::default();
        let settings = Settings {
            download: true,
            source: &source,
            language: "en",
        };
        let mut last_fetch = None;
        let outcome = load(
            &store,
            &key,
            (&mut last_fetch, &mut no_larger),
            || true,
            &settings,
            true,
        );
        assert!(last_fetch.is_none(), "nothing fetched");
        let Outcome::Interim(image) = outcome else {
            panic!("not marked to make again");
        };
        assert_eq!(image.size[0], 240);
        // The interface shows it, and asks for it again once its time comes.
        let (requests, queue) = mpsc::channel();
        let (finished, results) = mpsc::channel();
        images.worker = Some((requests, results));
        finished
            .send((key.clone(), Outcome::Interim(image)))
            .unwrap();
        images.poll(&context);
        assert!(images.texture_fixed(&card, 240.0).is_some());
        assert!(queue.try_recv().is_err(), "not yet");
        images.retry.insert(key.clone(), Instant::now());
        assert!(images.texture_fixed(&card, 240.0).is_some(), "still shown");
        assert_eq!(
            queue.try_recv().ok(),
            Some((key.clone(), Lookup::Normal)),
            "asked for again"
        );
        // That copy, asked for in English, comes after the language changed: dropped and
        // asked for again in German.
        images.set_language("de");
        let copy = || egui::ColorImage::new([240, 334], vec![egui::Color32::BLACK; 240 * 334]);
        finished
            .send((key.clone(), Outcome::Image(Some(copy()))))
            .unwrap();
        images.poll(&context);
        assert!(
            !images.slots.contains_key(&key),
            "the English copy is dropped"
        );
        // A copy on its way when a picture of the printing is saved by hand is dropped too.
        assert!(images.texture_fixed(&card, 240.0).is_none());
        assert_eq!(
            queue.try_recv().ok(),
            Some((key.clone(), Lookup::Normal)),
            "asked for in German"
        );
        images.forget("m15", "118");
        assert!(images.texture_fixed(&card, 240.0).is_none());
        assert!(
            queue.try_recv().is_err(),
            "not asked for again while the old copy is on its way"
        );
        finished
            .send((key.clone(), Outcome::Image(Some(copy()))))
            .unwrap();
        images.poll(&context);
        assert!(
            !images.slots.contains_key(&key),
            "the copy of the picture replaced is dropped"
        );
    }

    #[test]
    fn a_new_size_asks_for_a_frame_when_its_wait_is_over() {
        let context = egui::Context::default();
        let directory = tempfile::tempdir().unwrap();
        let mut images = CardImages::new(directory.path().to_owned());
        images.context = Some(context.clone());
        let key = ArtKey {
            set: "M19".into(),
            number: "1".into(),
            name: "Card".into(),
            token: false,
            variant: 0,
            width: 200,
            back: false,
        };
        // Past the frames a new context asks for itself.
        for _ in 0..5 {
            let _ = context.run(egui::RawInput::default(), |_| {});
        }
        assert!(!context.has_requested_repaint());
        assert!(!images.held(&key));
        // Asked for in the last frame of a resize, the size still gets the frame its copy is
        // made in.
        assert!(context.has_requested_repaint());
    }

    #[test]
    fn a_picture_narrower_than_its_copy_is_fetched_larger() {
        // Scryfall's small size (146), Gatherer's (223) and the normal size (488).
        assert_eq!(larger_size(146, 150), Some(("normal", 488)));
        assert_eq!(larger_size(223, 240), Some(("normal", 488)));
        assert_eq!(larger_size(488, 640), Some(("large", 672)));
        assert_eq!(larger_size(488, 700), Some(("png", 745)));
        assert_eq!(larger_size(672, 1024), Some(("png", 745)));
        // Wide enough already, or nothing wider exists.
        assert_eq!(larger_size(672, 240), None);
        assert_eq!(larger_size(488, 488), None);
        assert_eq!(larger_size(745, 1024), None);
        let art = |link: Option<&str>| catalogue::CardArt {
            printing: Some("0000419b".into()),
            face: 0,
            bytes: None,
            link: link.map(str::to_owned),
            facts: catalogue::PictureFacts {
                set: "MKM".into(),
                number: "266".into(),
                ..catalogue::PictureFacts::default()
            },
            localized: None,
        };
        let link = "https://cards.scryfall.io/normal/front/0/0/0000419b.jpg?1783910776";
        assert_eq!(
            catalogue::scryfall_address(&art(Some(link)), "large", None).as_deref(),
            Some("https://cards.scryfall.io/large/front/0/0/0000419b.jpg?1783910776")
        );
        assert_eq!(
            catalogue::scryfall_address(&art(Some(link)), "png", None).as_deref(),
            Some("https://cards.scryfall.io/png/front/0/0/0000419b.png?1783910776")
        );
        // Another language, or no Scryfall link (Gatherer's, the stock client's), by the API.
        assert_eq!(
            catalogue::scryfall_address(&art(Some(link)), "large", Some("de")).as_deref(),
            Some("https://api.scryfall.com/cards/mkm/266/de?format=image&version=large")
        );
        assert_eq!(
            catalogue::scryfall_address(&art(None), "normal", None).as_deref(),
            Some("https://api.scryfall.com/cards/mkm/266?format=image&version=normal")
        );
        // A picture known only by its address (GrabBag's) has no larger one.
        let grabbag = catalogue::CardArt {
            printing: None,
            ..art(None)
        };
        assert_eq!(catalogue::scryfall_address(&grabbag, "large", None), None);
    }

    #[test]
    fn a_copy_is_made_for_the_pixels_a_card_covers() {
        assert_eq!(width_for(89.6), 90);
        assert_eq!(width_for(240.0), 240);
        assert_eq!(width_for(0.2), 1);
        assert_eq!(width_for(3000.0), WIDEST);
        // Scryfall's large picture and a PNG wider than it, each made the size it shows at.
        for (width, height) in [(672, 936), (900, 1254)] {
            let mut bytes = Vec::new();
            image::RgbaImage::new(width, height)
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            assert_eq!(texture_image(&bytes, 90).unwrap().size, [90, 125]);
            assert_eq!(texture_image(&bytes, 240).unwrap().size, [240, 334]);
            assert_eq!(texture_image(&bytes, 745).unwrap().size, [745, 1038]);
        }
    }
}
