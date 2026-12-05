//! Loads card pictures for the board without blocking the interface. A worker thread reads
//! the catalogue's saved or cached image first and otherwise fetches the printing's Scryfall
//! image once, then caches it. Fetches run one at a time, as Scryfall's guidelines ask, and
//! a card that has left the screen before its turn is not fetched, so paging through the
//! catalogue or a draft shows the new page's pictures first.
use std::collections::HashMap;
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

/// The widths a picture is kept at, each about 0.7 of the one before, from Scryfall's PNG
/// width down. A card is drawn from the narrowest at least as wide as it shows, so it is
/// never shrunk to less than 0.7 of its picture and plain smoothing keeps it sharp. (Mipmaps,
/// blending in the picture at half size whenever a card was drawn smaller than its picture,
/// made every card a little soft.)
const WIDTHS: [u32; 9] = [745, 527, 373, 264, 186, 132, 93, 66, 47];
/// The widest picture a card on the table is drawn from; wider ones are cards shown large
/// (the inspector, a raised hand card, a big interface size).
const TABLE_WIDTH: u32 = 373;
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
    /// The picture's width, one of [`WIDTHS`].
    width: u32,
}

impl ArtKey {
    fn of(card: &GameCard, width: u32) -> Option<Self> {
        let identified = !card.number.is_empty() || card.token;
        (!card.face_down && !card.set.is_empty() && identified).then(|| Self {
            set: card.set.to_ascii_uppercase(),
            number: card.number.clone(),
            name: card.art_name.clone(),
            token: card.token,
            variant: card.image_number,
            width,
        })
    }
}

enum Slot {
    Pending,
    /// No picture: none to find, or, with a time, a download that failed until then.
    Missing(Option<Instant>),
    Ready {
        texture: TextureHandle,
        used: u64,
    },
}

enum Outcome {
    Image(Option<ColorImage>),
    /// The download failed; worth another try later.
    Failed,
    /// Not fetched because the card left the screen; it is queued again when it returns.
    Skipped,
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
    directory: PathBuf,
    worker: Option<(Sender<ArtKey>, Receiver<Finished>)>,
    slots: HashMap<ArtKey, Slot>,
    frame: u64,
    wanted: Arc<Mutex<Wanted>>,
}

impl CardImages {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            icons: crate::set_icons::SetIcons::new(directory.clone()),
            directory,
            worker: None,
            slots: HashMap::new(),
            frame: 0,
            wanted: Arc::default(),
        }
    }

    /// Starts the worker on the first frame and uploads the images it finished. Call once
    /// per frame.
    pub fn poll(&mut self, context: &egui::Context) {
        self.icons.poll(context);
        self.frame += 1;
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.frame = self.frame;
        }
        if self.worker.is_none() {
            let (requests, queue) = mpsc::channel();
            let (finished, results) = mpsc::channel();
            let directory = self.directory.clone();
            let context = context.clone();
            let wanted = Arc::clone(&self.wanted);
            // Without the worker every card keeps its text tile, as if it had no image.
            if thread::Builder::new()
                .name("xmage-card-images".into())
                .spawn(move || work(&directory, &queue, &finished, &context, &wanted))
                .is_ok()
            {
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
            let image = match outcome {
                Outcome::Image(image) => image,
                Outcome::Failed => {
                    self.slots
                        .insert(key, Slot::Missing(Some(Instant::now() + RETRY_AFTER)));
                    continue;
                }
                Outcome::Skipped => {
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
                            // Drawn no smaller than 0.7 of its width (see `WIDTHS`), a picture
                            // needs no mipmaps, which would soften it.
                            egui::TextureOptions::LINEAR,
                        ),
                        used: self.frame,
                    }
                }
                None => Slot::Missing(None),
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
            self.slots
                .retain(|_, slot| !matches!(slot, Slot::Missing(_)));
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
            self.slots.retain(|_, slot| matches!(slot, Slot::Pending));
        }
    }

    /// Lets cards without a picture look again, as after a download of pictures.
    pub fn retry_missing(&mut self) {
        self.slots
            .retain(|_, slot| !matches!(slot, Slot::Missing(_)));
    }

    /// The card's picture for drawing `pixels` screen pixels wide, once it is loaded; the
    /// first call queues it. While it loads, another size of the same picture shows.
    pub fn texture_for(&mut self, card: &GameCard, pixels: f32) -> Option<TextureHandle> {
        let key = ArtKey::of(card, width_for(pixels))?;
        let wanted = key.width;
        if let Some(texture) = self.texture_of(key.clone()) {
            return Some(texture);
        }
        // The nearest wider picture first, then the nearest narrower one.
        let mut others: Vec<u32> = WIDTHS.into_iter().filter(|&w| w != wanted).collect();
        others.sort_by_key(|&width| (width < wanted, width.abs_diff(wanted)));
        others.into_iter().find_map(|width| {
            match self.slots.get_mut(&ArtKey {
                width,
                ..key.clone()
            }) {
                Some(Slot::Ready { texture, used }) => {
                    *used = self.frame;
                    Some(texture.clone())
                }
                _ => None,
            }
        })
    }

    fn texture_of(&mut self, key: ArtKey) -> Option<TextureHandle> {
        if let Some(Slot::Missing(Some(retry))) = self.slots.get(&key)
            && Instant::now() >= *retry
        {
            self.slots.remove(&key);
        }
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { texture, used }) => {
                *used = self.frame;
                Some(texture.clone())
            }
            Some(Slot::Pending) => {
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
                if requests.send(key.clone()).is_ok() {
                    self.slots.insert(key, Slot::Pending);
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
                // A picture drawn in this frame stays, however many are: dropping it would
                // only load it again at once.
                .filter_map(|(key, slot)| match slot {
                    Slot::Ready { used, .. }
                        if (key.width > TABLE_WIDTH) == large && *used < self.frame =>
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
            }
        }
    }
}

fn work(
    directory: &std::path::Path,
    queue: &Receiver<ArtKey>,
    finished: &Sender<Finished>,
    context: &egui::Context,
    wanted: &Mutex<Wanted>,
) {
    let mut store = Store::open(directory).ok();
    let mut last_fetch: Option<Instant> = None;
    let mut loaded = 0_usize;
    while let Ok(key) = queue.recv() {
        // The size limit is kept at the first picture and every 40 after it; a failed trim only
        // means it is tried again.
        let limit = wanted.lock().map_or(0, |wanted| wanted.cache_limit);
        if loaded.is_multiple_of(40)
            && limit > 0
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
            Some(store) => {
                let settings = Settings {
                    download,
                    source: &source,
                    language: &language,
                };
                load(store, &key, &mut last_fetch, shown, &settings)
            }
            None => Outcome::Image(None),
        };
        if finished.send((key, outcome)).is_err() {
            return;
        }
        context.request_repaint();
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
/// picture shows meanwhile when the language's isn't kept).
fn load(
    store: &Store,
    key: &ArtKey,
    last_fetch: &mut Option<Instant>,
    shown: impl Fn() -> bool,
    settings: &Settings<'_>,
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
    if fetching && !shown() {
        return Outcome::Skipped;
    }
    let download = art.bytes.is_none() && art.link.is_some();
    match fetch_art(store, &art, settings.source, last_fetch, &NEVER_STOPPED)
        .and_then(|bytes| texture_image(&bytes, key.width))
    {
        None if download => Outcome::Failed,
        image => Outcome::Image(image),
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
    if let Some(address) = catalogue::localized_address(art, source) {
        match fetch(&address, false, last_fetch, stop) {
            Fetched::Bytes(bytes) => {
                let _ = store.cache_localized(art, Some(&bytes));
                return Some(bytes);
            }
            Fetched::NotFound => {
                let _ = store.cache_localized(art, None);
            }
            // Tried again another time; the English picture shows meanwhile.
            Fetched::Failed => {}
        }
    }
    if let Some(bytes) = art
        .bytes
        .clone()
        .or_else(|| store.kept_picture(art).ok().flatten())
    {
        return Some(bytes);
    }
    let (address, any_host) = catalogue::art_address(art, source)?;
    let bytes = fetch(&address, any_host, last_fetch, stop).bytes()?;
    // A picture not kept is only fetched again next time; it still shows now.
    keep(store, art, &bytes);
    Some(bytes)
}

/// The width of picture a card drawn `pixels` screen pixels wide is drawn from: the
/// narrowest of [`WIDTHS`] at least that wide, or the widest.
fn width_for(pixels: f32) -> u32 {
    WIDTHS
        .into_iter()
        .rev()
        .find(|&width| width as f32 >= pixels)
        .unwrap_or(WIDTHS[0])
}

/// A picture made ready to upload, no wider than `widest`: shrunk with a sharp filter, so card
/// text reads as clearly as the size allows.
fn texture_image(bytes: &[u8], widest: u32) -> Option<ColorImage> {
    let image = catalogue::decode_image(bytes).ok()?;
    let image = if image.width() > widest {
        let height =
            (u64::from(image.height()) * u64::from(widest) / u64::from(image.width())) as u32;
        image::imageops::resize(&image, widest, height.max(1), FilterType::CatmullRom)
    } else {
        image
    };
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

/// What a download gave.
pub enum Fetched {
    Bytes(Vec<u8>),
    /// The address has no picture, as for a card never printed in a language.
    NotFound,
    Failed,
}

impl Fetched {
    pub fn bytes(self) -> Option<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            Self::NotFound | Self::Failed => None,
        }
    }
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
    for attempt in 0..3_u64 {
        match store.cache_art(art, bytes) {
            Ok(()) => return true,
            Err(error) if attempt == 2 => {
                eprintln!("A downloaded picture couldn't be kept: {error:#}");
            }
            Err(_) => thread::sleep(Duration::from_millis(200 * (attempt + 1))),
        }
    }
    false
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
    let unlimited = catalogue::is_unlimited_picture_host(link);
    for attempt in 0..3_u32 {
        if !wait_out_pause(stop) {
            return Fetched::Failed;
        }
        if !unlimited {
            if let Some(previous) = *last_fetch {
                thread::sleep(FETCH_SPACING.saturating_sub(previous.elapsed()));
            }
            *last_fetch = Some(Instant::now());
        }
        match catalogue::fetch_picture(link, any_host) {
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
                return Fetched::Failed;
            }
            Err(ImageFetchError::NotFound) => return Fetched::NotFound,
            Err(ImageFetchError::Failed(error)) => {
                eprintln!("Card image {link} unavailable: {error:#}");
                return Fetched::Failed;
            }
        }
    }
    Fetched::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_off_the_screen_are_not_wanted() {
        let key = |name: &str| ArtKey {
            set: "M19".into(),
            number: "1".into(),
            name: name.into(),
            token: false,
            variant: 0,
            width: TABLE_WIDTH,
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
    fn a_card_is_drawn_from_the_narrowest_picture_at_least_as_wide() {
        assert_eq!(width_for(30.0), 47);
        assert_eq!(width_for(47.0), 47);
        assert_eq!(width_for(140.0), 186);
        assert_eq!(width_for(373.0), 373);
        assert_eq!(width_for(380.0), 527);
        assert_eq!(width_for(2000.0), 745);
        // Never shrunk below 0.7 of its picture, for every size from the smallest up.
        for pixels in (47..=745).map(|p| p as f32) {
            let ratio = pixels / width_for(pixels) as f32;
            assert!(ratio > 0.7 && ratio <= 1.0, "{pixels}: {ratio}");
        }
        assert!(WIDTHS.windows(2).all(|pair| pair[1] < pair[0]));
    }

    #[test]
    fn pictures_shrink_to_their_width_and_keep_a_narrower_one() {
        // Wider than Scryfall's large picture, as its PNG is.
        let picture = image::RgbaImage::new(900, 1254);
        let mut bytes = Vec::new();
        picture
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        assert_eq!(texture_image(&bytes, 373).unwrap().size, [373, 519]);
        assert_eq!(texture_image(&bytes, 745).unwrap().size, [745, 1038]);
        // Scryfall's large picture keeps its own width.
        let mut bytes = Vec::new();
        image::RgbaImage::new(672, 936)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        assert_eq!(texture_image(&bytes, 745).unwrap().size, [672, 936]);
    }
}
