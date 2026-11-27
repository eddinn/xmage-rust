//! Loads card pictures for the board without blocking the interface. A worker thread reads
//! the catalogue's saved or cached image first and otherwise fetches the printing's Scryfall
//! image once, then caches it. Fetches run one at a time, as Scryfall's guidelines ask.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;

use crate::catalogue::{self, ImageFetchError, Store};
use crate::game::GameCard;

/// Textures stay sharp on high-density screens at the largest board size without using
/// Scryfall's full 488-pixel width for every card.
const TEXTURE_WIDTH: u32 = 366;
const MAX_TEXTURES: usize = 240;
const FETCH_SPACING: Duration = Duration::from_millis(100);
/// Scryfall limits a client for 30 seconds after an HTTP 429 response.
const RATE_LIMIT_PAUSE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ArtKey {
    set: String,
    number: String,
    name: String,
    token: bool,
    variant: usize,
}

impl ArtKey {
    fn of(card: &GameCard) -> Option<Self> {
        let identified = !card.number.is_empty() || card.token;
        (!card.face_down && !card.set.is_empty() && identified).then(|| Self {
            set: card.set.to_ascii_uppercase(),
            number: card.number.clone(),
            name: card.art_name.clone(),
            token: card.token,
            variant: card.image_number,
        })
    }
}

enum Slot {
    Pending,
    Missing,
    Ready { texture: TextureHandle, used: u64 },
}

type Finished = (ArtKey, Option<ColorImage>);

pub struct CardImages {
    directory: PathBuf,
    worker: Option<(Sender<ArtKey>, Receiver<Finished>)>,
    slots: HashMap<ArtKey, Slot>,
    frame: u64,
}

impl CardImages {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            worker: None,
            slots: HashMap::new(),
            frame: 0,
        }
    }

    /// Starts the worker on the first frame and uploads the images it finished. Call once
    /// per frame.
    pub fn poll(&mut self, context: &egui::Context) {
        self.frame += 1;
        if self.worker.is_none() {
            let (requests, queue) = mpsc::channel();
            let (finished, results) = mpsc::channel();
            let directory = self.directory.clone();
            let context = context.clone();
            // Without the worker every card keeps its text tile, as if it had no image.
            if thread::Builder::new()
                .name("xmage-card-images".into())
                .spawn(move || work(&directory, &queue, &finished, &context))
                .is_ok()
            {
                self.worker = Some((requests, results));
            }
        }
        let Some((_, results)) = &self.worker else {
            return;
        };
        while let Ok((key, image)) = results.try_recv() {
            let slot = match image {
                Some(image) => Slot::Ready {
                    texture: context.load_texture(
                        format!("card {} {} {}", key.set, key.number, key.name),
                        image,
                        TextureOptions::LINEAR,
                    ),
                    used: self.frame,
                },
                None => Slot::Missing,
            };
            self.slots.insert(key, slot);
        }
        self.evict();
    }

    /// The card's picture once it is loaded. The first call queues it.
    pub fn texture(&mut self, card: &GameCard) -> Option<TextureHandle> {
        let key = ArtKey::of(card)?;
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { texture, used }) => {
                *used = self.frame;
                Some(texture.clone())
            }
            Some(Slot::Pending | Slot::Missing) => None,
            None => {
                let (requests, _) = self.worker.as_ref()?;
                if requests.send(key.clone()).is_ok() {
                    self.slots.insert(key, Slot::Pending);
                }
                None
            }
        }
    }

    fn evict(&mut self) {
        let mut ready: Vec<_> = self
            .slots
            .iter()
            .filter_map(|(key, slot)| match slot {
                Slot::Ready { used, .. } => Some((*used, key.clone())),
                _ => None,
            })
            .collect();
        if ready.len() <= MAX_TEXTURES {
            return;
        }
        ready.sort_unstable_by_key(|(used, _)| *used);
        let excess = ready.len() - MAX_TEXTURES;
        for (_, key) in ready.into_iter().take(excess) {
            // An evicted card reloads from the catalogue cache when it is shown again.
            self.slots.remove(&key);
        }
    }
}

fn work(
    directory: &std::path::Path,
    queue: &Receiver<ArtKey>,
    finished: &Sender<Finished>,
    context: &egui::Context,
) {
    let store = Store::open(directory).ok();
    let mut last_fetch: Option<Instant> = None;
    while let Ok(key) = queue.recv() {
        let image = store
            .as_ref()
            .and_then(|store| load(store, &key, &mut last_fetch));
        if finished.send((key, image)).is_err() {
            return;
        }
        context.request_repaint();
    }
}

fn load(store: &Store, key: &ArtKey, last_fetch: &mut Option<Instant>) -> Option<ColorImage> {
    let art = store
        .card_art(&key.set, &key.number, &key.name, key.token, key.variant)
        .ok()
        .flatten()?;
    let bytes = match art.bytes {
        Some(bytes) => bytes,
        None => {
            let link = art.link?;
            let bytes = fetch(&link, last_fetch)?;
            // A failed cache write only means the image is fetched again next session.
            let _ = store.cache_image(&art.printing, art.face, &bytes);
            bytes
        }
    };
    let image = catalogue::decode_image(&bytes).ok()?;
    let image = if image.width() > TEXTURE_WIDTH {
        let height = (u64::from(image.height()) * u64::from(TEXTURE_WIDTH)
            / u64::from(image.width())) as u32;
        image::imageops::resize(&image, TEXTURE_WIDTH, height.max(1), FilterType::Triangle)
    } else {
        image
    };
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

fn fetch(link: &str, last_fetch: &mut Option<Instant>) -> Option<Vec<u8>> {
    for attempt in 0..2 {
        if let Some(previous) = *last_fetch {
            thread::sleep(FETCH_SPACING.saturating_sub(previous.elapsed()));
        }
        *last_fetch = Some(Instant::now());
        match catalogue::fetch_card_image(link) {
            Ok(bytes) => return Some(bytes),
            Err(ImageFetchError::RateLimited) if attempt == 0 => thread::sleep(RATE_LIMIT_PAUSE),
            Err(ImageFetchError::RateLimited) => {
                eprintln!("Scryfall is still rate limiting card images; skipping {link}");
                return None;
            }
            Err(ImageFetchError::Failed(error)) => {
                eprintln!("Card image {link} unavailable: {error:#}");
                return None;
            }
        }
    }
    None
}
