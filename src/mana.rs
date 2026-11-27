//! Mana and other card symbols. XMage writes costs and rules with symbols in braces, such as
//! `{2}{W}` or `{T}`. The client draws each as a small disc of its own design: coloured mana
//! with its letter, generic mana with its number, split discs for hybrid mana, Φ for Phyrexian
//! mana, and arrows for tapping and untapping. Unknown symbols stay as text.
use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, vec2};

#[derive(Debug, PartialEq)]
pub enum Piece<'a> {
    Text(&'a str),
    /// A symbol's content without its braces, such as "W" or "2/U".
    Symbol(&'a str),
}

/// Splits text into runs of text and the symbols this module can draw.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        let content = &rest[open + 1..close];
        if drawable(content) {
            if open > 0 {
                pieces.push(Piece::Text(&rest[..open]));
            }
            pieces.push(Piece::Symbol(content));
        } else {
            pieces.push(Piece::Text(&rest[..=close]));
        }
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    // Neighbouring text runs read better as one.
    let mut merged: Vec<Piece<'_>> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if let (Some(Piece::Text(previous)), Piece::Text(next)) = (merged.last(), &piece) {
            let start = previous.as_ptr() as usize - text.as_ptr() as usize;
            let end = next.as_ptr() as usize - text.as_ptr() as usize + next.len();
            *merged.last_mut().expect("checked") = Piece::Text(&text[start..end]);
        } else {
            merged.push(piece);
        }
    }
    merged
}

/// Whether there's a symbol in the text.
pub fn has_symbols(text: &str) -> bool {
    pieces(text)
        .iter()
        .any(|piece| matches!(piece, Piece::Symbol(_)))
}

fn colour(letter: &str) -> Option<Color32> {
    Some(match letter {
        "W" => Color32::from_rgb(248, 243, 214),
        "U" => Color32::from_rgb(170, 207, 236),
        "B" => Color32::from_rgb(176, 166, 160),
        "R" => Color32::from_rgb(236, 152, 120),
        "G" => Color32::from_rgb(156, 200, 142),
        "C" => Color32::from_rgb(204, 200, 196),
        _ => return None,
    })
}

const GENERIC: Color32 = Color32::from_rgb(204, 200, 196);
const INK: Color32 = Color32::from_rgb(24, 22, 20);

fn drawable(content: &str) -> bool {
    let parts: Vec<&str> = content.split('/').collect();
    let mana_or_number = |part: &str| {
        colour(part).is_some() || (!part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
    };
    match parts.as_slice() {
        [single] => {
            mana_or_number(single)
                || matches!(*single, "X" | "Y" | "Z" | "S" | "E" | "T" | "Q" | "½" | "∞")
        }
        [first, "P"] => colour(first).is_some(),
        [first, second] => mana_or_number(first) && colour(second).is_some(),
        [first, second, "P"] => colour(first).is_some() && colour(second).is_some(),
        _ => false,
    }
}

/// Points along an arc, for half discs.
fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    const STEPS: usize = 12;
    (0..=STEPS)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / STEPS as f32;
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect()
}

/// Draws one symbol as a disc of `diameter` centred on `center`.
pub fn paint(painter: &egui::Painter, center: Pos2, diameter: f32, content: &str) {
    let radius = diameter / 2.0;
    let font = |scale: f32| FontId::proportional(diameter * scale);
    let parts: Vec<&str> = content.split('/').collect();
    painter.circle_filled(
        center + vec2(0.0, 0.8),
        radius,
        Color32::from_black_alpha(90),
    );
    match parts.as_slice() {
        [first, second] | [first, second, "P"] if *second != "P" => {
            // Hybrid: the disc splits on the diagonal, the first half top left.
            use std::f32::consts::PI;
            let first_fill = colour(first).unwrap_or(GENERIC);
            let second_fill = colour(second).unwrap_or(GENERIC);
            painter.add(egui::Shape::convex_polygon(
                arc(center, radius, 0.75 * PI, 1.75 * PI),
                first_fill,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                arc(center, radius, -0.25 * PI, 0.75 * PI),
                second_fill,
                Stroke::NONE,
            ));
            let offset = radius * 0.38;
            let small = font(0.42);
            painter.text(
                center + vec2(-offset, -offset),
                Align2::CENTER_CENTER,
                *first,
                small.clone(),
                INK,
            );
            let second_mark = if parts.len() == 3 { "Φ" } else { second };
            painter.text(
                center + vec2(offset, offset),
                Align2::CENTER_CENTER,
                second_mark,
                small,
                INK,
            );
        }
        [first, "P"] => {
            painter.circle_filled(center, radius, colour(first).unwrap_or(GENERIC));
            painter.text(center, Align2::CENTER_CENTER, "Φ", font(0.66), INK);
        }
        [single] => {
            let (fill, mark, ink) = match *single {
                "T" => (GENERIC, "⟳", INK),
                "Q" => (Color32::from_rgb(40, 38, 36), "⟲", Color32::from_gray(235)),
                "S" => (
                    Color32::from_rgb(220, 234, 244),
                    "❄",
                    Color32::from_rgb(40, 80, 120),
                ),
                "E" => (
                    Color32::from_rgb(40, 38, 36),
                    "⚡",
                    Color32::from_rgb(250, 214, 90),
                ),
                letter if colour(letter).is_some() => {
                    (colour(letter).unwrap_or(GENERIC), letter, INK)
                }
                other => (GENERIC, other, INK),
            };
            painter.circle_filled(center, radius, fill);
            let scale = if mark.chars().count() > 1 { 0.56 } else { 0.7 };
            painter.text(center, Align2::CENTER_CENTER, mark, font(scale), ink);
        }
        _ => {}
    }
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(diameter * 0.06, Color32::from_black_alpha(110)),
    );
}

/// One symbol in a layout, sized to the text around it.
fn symbol(ui: &mut egui::Ui, content: &str, size: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(size + 2.0, size + 2.0), Sense::hover());
    paint(ui.painter(), rect.center(), size, content);
    response.on_hover_text(format!("{{{content}}}"));
}

/// Text with symbols drawn in place, wrapping between words. `style` makes each run of text
/// look like the surrounding label.
pub fn label(ui: &mut egui::Ui, text: &str, style: impl Fn(&str) -> RichText) {
    let size = ui.text_style_height(&egui::TextStyle::Body) * 0.95;
    for line in text.lines() {
        if !has_symbols(line) {
            ui.label(style(line));
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            for piece in pieces(line) {
                match piece {
                    Piece::Text(text) => {
                        for word in text.split_inclusive(' ') {
                            ui.label(style(word));
                        }
                    }
                    Piece::Symbol(content) => symbol(ui, content, size),
                }
            }
        });
    }
}

/// A button whose label may hold symbols.
pub fn button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    if !has_symbols(text) {
        return ui.button(text);
    }
    let padding = ui.spacing().button_padding;
    ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        // The scope's own response from the last frame says whether the pointer is on it.
        let widgets = &ui.style().visuals.widgets;
        let visuals = if !ui.is_enabled() {
            widgets.noninteractive
        } else if ui.response().hovered() {
            widgets.hovered
        } else {
            widgets.inactive
        };
        egui::Frame::new()
            .fill(visuals.weak_bg_fill)
            .stroke(visuals.bg_stroke)
            .corner_radius(visuals.corner_radius)
            .inner_margin(egui::Margin::symmetric(padding.x as i8, padding.y as i8))
            .show(ui, |ui| symbol_row(ui, text, visuals.text_color()));
    })
    .response
}

/// A menu row whose label may hold symbols. It spans the menu's width and lights up under the
/// pointer.
pub fn menu_item(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let padding = ui.spacing().button_padding;
    ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        let widgets = &ui.style().visuals.widgets;
        let (fill, color) = if ui.response().hovered() {
            (widgets.hovered.weak_bg_fill, widgets.hovered.text_color())
        } else {
            (Color32::TRANSPARENT, widgets.inactive.text_color())
        };
        let corner = widgets.hovered.corner_radius;
        egui::Frame::new()
            .fill(fill)
            .corner_radius(corner)
            .inner_margin(egui::Margin::symmetric(
                padding.x as i8,
                padding.y as i8 + 1,
            ))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                symbol_row(ui, text, color);
            });
    })
    .response
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One line of text and symbols in a button's style.
fn symbol_row(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = ui.text_style_height(&egui::TextStyle::Button) * 0.95;
        for piece in pieces(text) {
            match piece {
                Piece::Text(text) => {
                    ui.label(RichText::new(text).color(color));
                }
                Piece::Symbol(content) => symbol(ui, content, size),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn costs_and_rules_split_into_text_and_symbols() {
        assert_eq!(
            pieces("Pay {1}{W}: Draw."),
            vec![
                Piece::Text("Pay "),
                Piece::Symbol("1"),
                Piece::Symbol("W"),
                Piece::Text(": Draw.")
            ]
        );
        assert_eq!(
            pieces("{T}, {W/U}, {2/B}, {G/P}, {R/G/P}, {X}"),
            vec![
                Piece::Symbol("T"),
                Piece::Text(", "),
                Piece::Symbol("W/U"),
                Piece::Text(", "),
                Piece::Symbol("2/B"),
                Piece::Text(", "),
                Piece::Symbol("G/P"),
                Piece::Text(", "),
                Piece::Symbol("R/G/P"),
                Piece::Text(", "),
                Piece::Symbol("X"),
            ]
        );
        // Unknown symbols and stray braces stay text, joined with their neighbours.
        assert_eq!(
            pieces("{this} costs {CHAOS} less {"),
            vec![Piece::Text("{this} costs {CHAOS} less {")]
        );
        assert!(!has_symbols("No symbols here"));
        assert!(has_symbols("{E}{E}"));
    }

    #[test]
    fn symbol_glyphs_are_in_the_bundled_fonts() {
        let context = egui::Context::default();
        let _ = context.run(egui::RawInput::default(), |_| {});
        context.fonts_mut(|fonts| {
            assert!(fonts.has_glyphs(&FontId::proportional(14.0), "Φ⟳⟲❄⚡½∞WUBRGCXYZ0123456789"));
        });
    }
}
