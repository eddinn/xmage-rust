//! Mana and other card symbols. XMage writes costs and rules with symbols in braces, such as
//! `{2}{W}` or `{T}`. The client draws each as a small disc of its own design: coloured mana
//! with its letter, generic mana with its number, split discs for hybrid mana, Φ for Phyrexian
//! mana, and arrows for tapping and untapping. Other short symbols, as the stock client's
//! fallback, show their text in a plain disc. A cost with a pipe, `{G}{|}{2}`, shows only what
//! follows the pipe (the part before gives the card its colour), and the split card separator
//! `{*}` shows as " / ", both as the stock client draws them.
use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, vec2};

#[derive(Debug, PartialEq)]
pub enum Piece<'a> {
    Text(&'a str),
    /// A symbol's content without its braces, such as "W" or "2/U".
    Symbol(&'a str),
}

/// Where a cost's colour part ends and its shown part starts, for a cost with a pipe such as
/// `{G}{|}{2}` (stock `UI.getDisplayManaCost`): the symbols right before the first `{|}` are
/// the colour, so (start of those symbols, end of the pipe). None without a pipe, or when no
/// symbol comes right before it, as in a chat line that merely holds `{|}`.
fn pipe_cut(text: &str) -> Option<(usize, usize)> {
    let pipe = text.find("{|}")?;
    let mut start = pipe;
    while text[..start].ends_with('}') {
        let Some(open) = text[..start].rfind('{') else {
            break;
        };
        if text[open + 1..start - 1].contains(['{', '}']) {
            break;
        }
        start = open;
    }
    (start < pipe).then_some((start, pipe + 3))
}

/// Splits text into runs of text and the symbols this module can draw.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    // A pipe in a cost: the colour is what comes before it, the cost shown what comes after.
    if let Some((start, end)) = pipe_cut(text) {
        let mut parts = pieces(&text[..start]);
        parts.extend(pieces(&text[end..]));
        return parts;
    }
    let mut pieces = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        let content = &rest[open + 1..close];
        if content == "*" {
            if open > 0 {
                pieces.push(Piece::Text(&rest[..open]));
            }
            pieces.push(Piece::Text(" / "));
        } else if drawable(content) {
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
        let base = text.as_ptr() as usize;
        let within = |part: &str| {
            let at = part.as_ptr() as usize;
            at >= base && at + part.len() <= base + text.len()
        };
        if let (Some(Piece::Text(previous)), Piece::Text(next)) = (merged.last(), &piece)
            && within(previous)
            && within(next)
        {
            let start = previous.as_ptr() as usize - base;
            let end = next.as_ptr() as usize - base + next.len();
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

/// The colour a coloured mana symbol is drawn in, by its letter (W, U, B, R, G or C).
pub fn colour(letter: &str) -> Option<Color32> {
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
                || matches!(
                    *single,
                    "X" | "Y" | "Z" | "S" | "E" | "T" | "Q" | "½" | "∞" | "H" | "TK" | "P"
                )
                || half(single).is_some()
                || fallback(single)
        }
        [first, "P"] => colour(first).is_some(),
        [first, second] => mana_or_number(first) && colour(second).is_some(),
        [first, second, "P"] => colour(first).is_some() && colour(second).is_some(),
        _ => false,
    }
}

/// Half coloured mana, `{HW}`: its colour.
fn half(content: &str) -> Option<Color32> {
    content.strip_prefix('H').and_then(colour)
}

/// A symbol the client has no drawing of, shown as its text in a plain disc as the stock
/// client's fallback does: short, letters and digits only, so braces in other text ("{this}")
/// stay text.
fn fallback(content: &str) -> bool {
    (1..=3).contains(&content.chars().count()) && content.chars().all(|c| c.is_ascii_alphanumeric())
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
        [single] if half(single).is_some() => {
            // Half mana: the left half of a disc in the colour.
            use std::f32::consts::PI;
            painter.circle_filled(center, radius, Color32::from_gray(70));
            painter.add(egui::Shape::convex_polygon(
                arc(center, radius, 0.5 * PI, 1.5 * PI),
                half(single).unwrap_or(GENERIC),
                Stroke::NONE,
            ));
        }
        ["P"] => {
            // The pawprint of a modal spell's budget.
            let fill = Color32::from_rgb(40, 38, 36);
            let ink = Color32::from_gray(235);
            painter.circle_filled(center, radius, fill);
            painter.circle_filled(center + vec2(0.0, radius * 0.22), radius * 0.3, ink);
            for (x, y) in [(-0.42, -0.12), (-0.15, -0.42), (0.15, -0.42), (0.42, -0.12)] {
                painter.circle_filled(center + vec2(x, y) * radius, radius * 0.13, ink);
            }
        }
        ["TK"] => {
            // A ticket: a card with notched ends.
            let fill = Color32::from_rgb(214, 170, 72);
            painter.circle_filled(center, radius, Color32::from_rgb(40, 38, 36));
            let ticket = egui::Rect::from_center_size(center, vec2(radius * 1.3, radius * 0.8));
            painter.rect_filled(ticket, radius * 0.08, fill);
            for x in [ticket.left(), ticket.right()] {
                painter.circle_filled(
                    egui::pos2(x, center.y),
                    radius * 0.16,
                    Color32::from_rgb(40, 38, 36),
                );
            }
        }
        [single] => {
            let (fill, mark, ink) = match *single {
                // One coloured mana or two life: the Phyrexian mark on a plain disc.
                "H" => (GENERIC, "Φ", INK),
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
            let scale = match mark.chars().count() {
                0 | 1 => 0.7,
                2 => 0.56,
                _ => 0.4,
            };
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
    for line in text.lines() {
        if !has_symbols(line) {
            ui.label(style(line));
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            inline(ui, line, &style);
        });
    }
}

/// A run of text with its symbols drawn, word by word, into a layout already wrapping, such
/// as a chat line with links.
pub fn inline(ui: &mut egui::Ui, text: &str, style: &impl Fn(&str) -> RichText) {
    let size = ui.text_style_height(&egui::TextStyle::Body) * 0.95;
    for piece in pieces(text) {
        match piece {
            Piece::Text(text) => {
                for word in text.split_inclusive(' ') {
                    ui.label(style(word));
                }
            }
            Piece::Symbol(content) => symbol(ui, content, size),
        }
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

/// A row of a list whose label may hold symbols, lit while selected or under the pointer. The
/// whole row takes the click: it is sensed after its label is laid out, over the full row, and
/// the label itself senses nothing (a selectable label took the pointer, so only the words
/// answered a click).
pub fn list_item(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let padding = ui.spacing().button_padding;
    let visuals = ui.style().visuals.clone();
    let widgets = &visuals.widgets;
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    // Lit by last frame's hover, as the row's place is known only once it is laid out.
    let hovered = ui
        .ctx()
        .read_response(id)
        .is_some_and(|response| response.hovered());
    let (fill, color) = if selected {
        (visuals.selection.bg_fill, visuals.selection.stroke.color)
    } else if hovered {
        (widgets.hovered.weak_bg_fill, widgets.hovered.text_color())
    } else {
        (Color32::TRANSPARENT, widgets.inactive.text_color())
    };
    let row = egui::Frame::new()
        .fill(fill)
        .corner_radius(widgets.hovered.corner_radius)
        .inner_margin(egui::Margin::symmetric(
            padding.x as i8,
            padding.y as i8 + 1,
        ))
        .show(ui, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.set_min_width(ui.available_width());
            symbol_row(ui, text, color);
        })
        .response
        .rect;
    let response = ui.interact(row, id, Sense::click());
    if response.hovered() != hovered {
        ui.ctx().request_repaint();
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One line of text and symbols in a button's style.
fn symbol_row(ui: &mut egui::Ui, text: &str, color: Color32) {
    // Wrapped word by word, as `label` does: a long ability (Terramorphic Expanse's) widened
    // its menu past the table's edge, which cut the words off.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        let size = ui.text_style_height(&egui::TextStyle::Button) * 0.95;
        for piece in pieces(text) {
            match piece {
                Piece::Text(text) => {
                    for word in text.split_inclusive(' ') {
                        ui.label(RichText::new(word).color(color));
                    }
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
    fn a_long_menu_entry_wraps_within_its_menu() {
        let context = egui::Context::default();
        let mut row = egui::Rect::NOTHING;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                ui.allocate_ui(vec2(340.0, 400.0), |ui| {
                    row = list_item(
                        ui,
                        "1. {T}, Sacrifice Terramorphic Expanse: Search your library for a basic \
                         land card, put it onto the battlefield tapped, then shuffle.",
                        false,
                    )
                    .rect;
                });
            });
        });
        assert!(row.width() <= 341.0, "{row:?}");
        assert!(row.height() > 40.0, "on several lines: {row:?}");
    }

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
    fn the_stock_clients_other_symbols_the_pipe_and_the_split_separator() {
        // {H}, {TK}, {P}, half mana, and the stock fallback disc for other short symbols.
        assert_eq!(
            pieces("{H}{TK}{P}{HW}{PW}"),
            vec![
                Piece::Symbol("H"),
                Piece::Symbol("TK"),
                Piece::Symbol("P"),
                Piece::Symbol("HW"),
                Piece::Symbol("PW"),
            ]
        );
        // A pipe: only what follows it shows.
        assert_eq!(pieces("{G}{|}{2}"), vec![Piece::Symbol("2")]);
        // Only the cost's colour symbols go: text before them stays, and a pipe with no symbol
        // before it, as typed in a chat line, is plain text.
        assert_eq!(
            pieces("Cost: {G}{|}{2}{U}"),
            vec![
                Piece::Text("Cost: "),
                Piece::Symbol("2"),
                Piece::Symbol("U")
            ]
        );
        assert_eq!(
            pieces("x}{G}{|}{2}"),
            vec![Piece::Text("x}"), Piece::Symbol("2")]
        );
        assert_eq!(
            pieces("look at this {|} trick"),
            vec![Piece::Text("look at this {|} trick")]
        );
        // A split card's cost: the halves with " / " between them.
        assert_eq!(
            pieces("{1}{R}{*}{2}{U}"),
            vec![
                Piece::Symbol("1"),
                Piece::Symbol("R"),
                Piece::Text(" / "),
                Piece::Symbol("2"),
                Piece::Symbol("U"),
            ]
        );
        // Text before a separator stays its own run, not joined with the separator.
        assert_eq!(
            pieces("a{*}b"),
            vec![Piece::Text("a"), Piece::Text(" / "), Piece::Text("b")]
        );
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

#[cfg(test)]
mod click_tests {
    use super::*;

    /// Runs frames of a window with rows in a scroll area, pressing and releasing the pointer
    /// over the second row, and reports which row saw a click.
    fn clicked_row(in_scroll: bool, in_window: bool) -> Option<usize> {
        let context = egui::Context::default();
        let mut rects = vec![egui::Rect::NOTHING; 3];
        let mut hit = None;
        let frame = |events: Vec<egui::Event>,
                     rects: &mut Vec<egui::Rect>,
                     hit: &mut Option<usize>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                let rows =
                    |ui: &mut egui::Ui, rects: &mut Vec<egui::Rect>, hit: &mut Option<usize>| {
                        for (index, label) in ["One", "Two", "Three"].iter().enumerate() {
                            let row = list_item(ui, label, false);
                            rects[index] = row.rect;
                            if row.clicked() {
                                *hit = Some(index);
                            }
                        }
                    };
                let body =
                    |ui: &mut egui::Ui, rects: &mut Vec<egui::Rect>, hit: &mut Option<usize>| {
                        if in_scroll {
                            egui::ScrollArea::vertical()
                                .scroll_source(crate::theme::SCROLL)
                                .show(ui, |ui| rows(ui, rects, hit));
                        } else {
                            rows(ui, rects, hit);
                        }
                    };
                if in_window {
                    let table = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(800.0, 600.0));
                    egui::Window::new("Choose")
                        .id(egui::Id::new("prompt-choice"))
                        .default_pos(table.center())
                        .pivot(egui::Align2::CENTER_CENTER)
                        .default_width(400.0)
                        .max_width(400.0)
                        .collapsible(false)
                        .resizable(false)
                        .constrain_to(table)
                        .show(ctx, |ui| {
                            ui.set_max_width(400.0);
                            ui.add_enabled_ui(true, |ui| {
                                ui.label("Choose a card name");
                                let mut text = String::new();
                                ui.add(
                                    crate::theme::singleline(ui, &mut text)
                                        .desired_width(f32::INFINITY),
                                );
                                if in_scroll {
                                    egui::ScrollArea::vertical()
                                        .scroll_source(crate::theme::SCROLL)
                                        .max_height(300.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| rows(ui, rects, hit));
                                } else {
                                    rows(ui, rects, hit);
                                }
                            });
                        });
                } else {
                    egui::CentralPanel::default().show(ctx, |ui| body(ui, rects, hit));
                }
            });
        };
        for _ in 0..3 {
            frame(Vec::new(), &mut rects, &mut hit);
        }
        let at = rects[1].center();
        frame(vec![egui::Event::PointerMoved(at)], &mut rects, &mut hit);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true)], &mut rects, &mut hit);
        frame(vec![button(false)], &mut rects, &mut hit);
        frame(Vec::new(), &mut rects, &mut hit);
        hit
    }

    #[test]
    fn list_rows_answer_clicks() {
        assert_eq!(clicked_row(false, false), Some(1), "panel");
        assert_eq!(clicked_row(true, false), Some(1), "scroll area");
        assert_eq!(clicked_row(false, true), Some(1), "window");
        assert_eq!(
            clicked_row(true, true),
            Some(1),
            "window with a scroll area"
        );
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;

    #[test]
    fn list_rows_show_hover_ui() {
        let context = egui::Context::default();
        let mut rect = egui::Rect::NOTHING;
        let mut shown = false;
        let mut time = 0.0;
        for step in 0..40 {
            let mut events = Vec::new();
            if step == 3 {
                events.push(egui::Event::PointerMoved(rect.center()));
            }
            time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(800.0, 600.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                egui::Window::new("Choose").show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .show(ui, |ui| {
                            let row = list_item(ui, "Blastfire Bolt", false);
                            rect = row.rect;
                            if row.hovered() {
                                row.on_hover_ui(|ui| {
                                    shown = true;
                                    ui.label("preview");
                                });
                            }
                        });
                });
            });
        }
        assert!(shown, "the hover tooltip never ran");
    }
}
