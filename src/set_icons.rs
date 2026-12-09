//! Set symbols beside a card's set code, as Scryfall and MTG Arena show them, coloured by
//! rarity: common in the text colour, uncommon silver, rare gold, mythic orange. Refresh
//! catalogue keeps the address of each set's symbol (an SVG on Scryfall's symbol host); a
//! symbol is fetched the first time it is shown, kept in the catalogue, and drawn as a light
//! shape that the rarity colour tints.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, TextureHandle};

use crate::catalogue::{self, Store};
use crate::theme;

/// Symbols are drawn small; this many pixels keeps them sharp up to twice the interface size.
const ICON_PIXELS: u32 = 64;
const FETCH_SPACING: Duration = Duration::from_millis(100);

/// A set's symbol as the worker drew it, or none.
type Drawn = (String, Option<ColorImage>);

enum Slot {
    Pending,
    Missing,
    Ready(TextureHandle),
}

pub struct SetIcons {
    directory: PathBuf,
    slots: HashMap<String, Slot>,
    /// Rarities by set and collector number, looked up once.
    rarities: HashMap<(String, String), Option<String>>,
    worker: Option<(Sender<String>, Receiver<Drawn>)>,
}

impl SetIcons {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            slots: HashMap::new(),
            rarities: HashMap::new(),
            worker: None,
        }
    }

    /// Uploads the symbols the worker finished. Call once per frame.
    pub fn poll(&mut self, context: &egui::Context) {
        let Some((_, results)) = &self.worker else {
            return;
        };
        while let Ok((set, image)) = results.try_recv() {
            let slot = match image {
                Some(image) => Slot::Ready(context.load_texture(
                    format!("set {set}"),
                    image,
                    crate::theme::SMOOTH,
                )),
                None => Slot::Missing,
            };
            self.slots.insert(set, slot);
        }
    }

    /// Forgets symbols not found, so a refresh's new list is tried.
    pub fn retry_missing(&mut self) {
        self.slots.retain(|_, slot| !matches!(slot, Slot::Missing));
        self.rarities.clear();
    }

    /// Draws the set's symbol in a square of `size`, coloured by the printing's rarity when
    /// its collector number is given; nothing while it loads or when the set has none.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        set: &str,
        number: Option<&str>,
        size: f32,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        self.paint(ui, rect, store, set, number);
        response
    }

    /// Paints the set's symbol into `rect`.
    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        store: &Store,
        set: &str,
        number: Option<&str>,
    ) {
        let set = set.to_ascii_lowercase();
        // Only what is on screen: a long list, such as the set filter's, would otherwise ask
        // for every set's symbol at once and keep the ones in view waiting.
        if set.is_empty() || !ui.is_rect_visible(rect) {
            return;
        }
        let rarity = number.and_then(|number| {
            self.rarities
                .entry((set.clone(), number.to_owned()))
                .or_insert_with(|| store.rarity_of(&set, number).ok().flatten())
                .clone()
        });
        self.paint_rarity(ui, rect, &set, rarity.as_deref());
    }

    /// Draws the set's symbol in a square of `size`, coloured by a rarity XMage names ("Rare"),
    /// as the game sends a card's rarity with it.
    pub fn show_rarity(&mut self, ui: &mut egui::Ui, set: &str, rarity: &str, size: f32) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let set = set.to_ascii_lowercase();
        if set.is_empty() || !ui.is_rect_visible(rect) {
            return;
        }
        let rarity = rarity.to_ascii_lowercase();
        self.paint_rarity(
            ui,
            rect,
            &set,
            Some(rarity.as_str()).filter(|r| !r.is_empty()),
        );
    }

    /// Paints the set's symbol (`set` in lower case) into `rect` in the rarity's colour.
    fn paint_rarity(&mut self, ui: &egui::Ui, rect: egui::Rect, set: &str, rarity: Option<&str>) {
        let set = set.to_owned();
        match self.slots.get(&set) {
            Some(Slot::Ready(texture)) => {
                ui.painter().image(
                    texture.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    rarity_colour(rarity),
                );
            }
            Some(Slot::Pending | Slot::Missing) => {}
            None => {
                let directory = self.directory.clone();
                let context = ui.ctx().clone();
                let worker = self.worker.get_or_insert_with(|| {
                    let (requests, queue) = mpsc::channel::<String>();
                    let (finished, results) = mpsc::channel();
                    let _ = thread::Builder::new()
                        .name("set-icons".into())
                        .spawn(move || work(&directory, &queue, &finished, &context));
                    (requests, results)
                });
                if worker.0.send(set.clone()).is_ok() {
                    self.slots.insert(set, Slot::Pending);
                }
            }
        }
    }
}

/// The rarity colours of Scryfall's and MTG Arena's set symbols.
pub fn rarity_colour(rarity: Option<&str>) -> Color32 {
    match rarity {
        Some("uncommon") => Color32::from_rgb(0x9A, 0xA9, 0xB8),
        Some("rare") => Color32::from_rgb(0xD1, 0xA6, 0x3A),
        Some("mythic") => Color32::from_rgb(0xE2, 0x5F, 0x24),
        Some("special" | "bonus") => Color32::from_rgb(0xA8, 0x6F, 0xD6),
        _ => theme::palette().text,
    }
}

fn work(
    directory: &std::path::Path,
    queue: &Receiver<String>,
    finished: &Sender<Drawn>,
    context: &egui::Context,
) {
    let store = Store::open(directory).ok();
    let mut last_fetch: Option<Instant> = None;
    while let Ok(set) = queue.recv() {
        let image = store
            .as_ref()
            .and_then(|store| symbol(store, &set, &mut last_fetch));
        if finished.send((set, image)).is_err() {
            return;
        }
        context.request_repaint();
    }
}

/// The set's symbol, kept or fetched, drawn as a light shape.
fn symbol(store: &Store, set: &str, last_fetch: &mut Option<Instant>) -> Option<ColorImage> {
    let (uri, svg) = store.set_icon(set).ok().flatten()?;
    let svg = match svg {
        Some(svg) => svg,
        None => {
            if let Some(previous) = *last_fetch {
                thread::sleep(FETCH_SPACING.saturating_sub(previous.elapsed()));
            }
            *last_fetch = Some(Instant::now());
            let svg = catalogue::fetch_set_icon(&uri).ok()?;
            // A failed write only means it is fetched again next time.
            let _ = store.cache_set_icon(set, &svg);
            svg
        }
    };
    rasterize(&svg, ICON_PIXELS)
}

/// Draws an SVG centred in a square of `pixels`, as white with the shape's coverage as alpha,
/// so a tint gives it any colour.
pub fn rasterize(svg: &[u8], pixels: u32) -> Option<ColorImage> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = pixels as f32 / size.width().max(size.height());
    let (width, height) = (size.width() * scale, size.height() * scale);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pixels, pixels)?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (pixels as f32 - width) / 2.0,
        (pixels as f32 - height) / 2.0,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let colours = pixmap
        .pixels()
        .iter()
        .map(|pixel| Color32::from_white_alpha(pixel.alpha()))
        .collect();
    Some(ColorImage::new([pixels as usize, pixels as usize], colours))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_become_light_shapes_to_tint() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect x="0" y="0" width="20" height="10" fill="#000"/></svg>"##;
        let image = rasterize(svg, 32).expect("drawn");
        assert_eq!(image.size, [32, 32]);
        // A wide shape is centred: blank above, covered across the middle.
        let at = |x: usize, y: usize| image.pixels[y * 32 + x];
        assert_eq!(at(16, 2).a(), 0);
        assert_eq!(at(16, 16), Color32::WHITE);
        assert!(rasterize(b"not an svg", 32).is_none());
        assert_ne!(rarity_colour(Some("mythic")), rarity_colour(Some("rare")));
    }
}
