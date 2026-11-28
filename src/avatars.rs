//! Player avatars, as the stock client has them: 23 pictures, numbers 10 to 32, chosen on the
//! Preferences screen and sent to the server with your other settings, which shows them to
//! the other players on your game seat. The server keeps a number outside 10 to 32 at 10, and
//! gives six of XMage's developers their own pictures (numbers 1000 and up, and 64). The
//! pictures are the stock client's own, from XMage under its MIT licence, in `data/avatars`.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui;

/// The stock avatars by name: `10` to `32`, `i64`, and `special/N` for number 1000 + N.
const PICTURES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/avatar_pictures.rs"));

/// The avatars a player can choose, as the stock Avatars tab offers them.
pub const CHOICES: std::ops::RangeInclusive<u16> = 10..=32;
/// The stock default avatar.
pub const DEFAULT: u16 = 10;

/// The picture's name for an avatar number, as the stock game seat chooses it: 64 and 1001 and
/// up are the developers' own, any other number outside 10 to 32 is the default.
fn picture_name(id: i32) -> String {
    match id {
        64 => "i64".to_owned(),
        1001.. => format!("special/{}", id - 1000),
        10..=32 => id.to_string(),
        _ => DEFAULT.to_string(),
    }
}

/// The avatar's picture, or the default's when the number has none.
pub fn picture(id: i32) -> &'static [u8] {
    let find = |name: &str| {
        PICTURES
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, bytes)| *bytes)
    };
    find(&picture_name(id))
        .or_else(|| find(&DEFAULT.to_string()))
        .unwrap_or_default()
}

/// The avatar as a texture, decoded once and kept for the session (an animated one shows its
/// first frame).
pub fn texture(context: &egui::Context, id: i32) -> Option<egui::TextureHandle> {
    type Textures = Arc<Mutex<HashMap<String, Option<egui::TextureHandle>>>>;
    let name = picture_name(id);
    let textures: Textures = context.data_mut(|data| {
        data.get_temp_mut_or_default::<Textures>(egui::Id::new("avatar-pictures"))
            .clone()
    });
    let mut textures = textures.lock().ok()?;
    textures
        .entry(name.clone())
        .or_insert_with(|| {
            let image = image::load_from_memory(picture(id)).ok()?.to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            Some(context.load_texture(
                format!("avatar {name}"),
                egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                egui::TextureOptions::LINEAR,
            ))
        })
        .clone()
}

/// Paints the avatar into `rect` with rounded corners, cropped to a square from its middle.
pub fn paint(ui: &egui::Ui, rect: egui::Rect, id: i32, corner: f32) -> bool {
    let Some(texture) = texture(ui.ctx(), id) else {
        return false;
    };
    let [width, height] = texture.size().map(|side| side as f32);
    let uv = if width > height {
        let margin = (1.0 - height / width) / 2.0;
        egui::Rect::from_min_max(egui::pos2(margin, 0.0), egui::pos2(1.0 - margin, 1.0))
    } else {
        let margin = (1.0 - width / height) / 2.0;
        egui::Rect::from_min_max(egui::pos2(0.0, margin), egui::pos2(1.0, 1.0 - margin))
    };
    ui.painter().add(egui::Shape::Rect(
        egui::epaint::RectShape::filled(rect, corner, egui::Color32::WHITE)
            .with_texture(texture.id(), uv),
    ));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_choose_the_stock_pictures() {
        assert_eq!(picture_name(10), "10");
        assert_eq!(picture_name(32), "32");
        assert_eq!(picture_name(0), "10", "the server's default");
        assert_eq!(picture_name(33), "10");
        assert_eq!(picture_name(64), "i64");
        assert_eq!(picture_name(1000), "10", "as the stock seat reads it");
        assert_eq!(picture_name(1006), "special/6");
        for id in CHOICES {
            assert!(
                image::load_from_memory(picture(i32::from(id))).is_ok(),
                "avatar {id}"
            );
        }
        assert_eq!(
            picture(1003),
            picture(10),
            "a number without a picture shows the default"
        );
        assert!(image::load_from_memory(picture(1001)).is_ok(), "a GIF");
    }
}
