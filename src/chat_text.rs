//! Chat lines with links and cards: a web address opens in the browser, and a card named in
//! double brackets, `[[Scute Swarm]]`, shows the card on hover and opens it in a window on a
//! click. XMage's own server marks such names the same way (its chat looks up at most five
//! `[[Card Name]]` per message and keeps the brackets), so every client sees them.
//!
//! A line with either is drawn as one wrapped label, never as words side by side, so it wraps
//! like any other line; which part the pointer is on is found from the laid out glyphs.
use crate::theme::ShowScroll;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, RichText};

use crate::card_images::CardImages;
use crate::catalogue::Store;
use crate::game::GameCard;
use crate::theme;

/// What players read under a chat box, so they know how to show a card.
pub const HINT: &str = "[[Card name]] shows a card. Links open in your browser.";

/// The longest name taken between double brackets, as the server's lookup takes it.
const NAME_LONGEST: usize = 150;

/// A part of a chat line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Text(&'a str),
    /// A web address, http or https only.
    Link(&'a str),
    /// A card name written in double brackets, without them.
    Card(&'a str),
}

/// The line's parts in order. Text that is neither a link nor a card is kept as it is.
pub fn parts(text: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(end) = inner.find("]]")
            && let name = inner[..end].trim()
            && !name.is_empty()
            && name.len() <= NAME_LONGEST
            && !name.contains("[[")
        {
            if plain < at {
                parts.push(Part::Text(&text[plain..at]));
            }
            parts.push(Part::Card(name));
            at += 2 + end + 2;
            plain = at;
            continue;
        }
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| before.is_whitespace() || "(<\"'".contains(before));
        if starts_word && let Some(length) = link_length(rest) {
            if plain < at {
                parts.push(Part::Text(&text[plain..at]));
            }
            parts.push(Part::Link(&rest[..length]));
            at += length;
            plain = at;
            continue;
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    if plain < text.len() {
        parts.push(Part::Text(&text[plain..]));
    }
    parts
}

/// The length of the web address `text` starts with, without punctuation that ends the
/// sentence after it; none when it doesn't start with one.
fn link_length(text: &str) -> Option<usize> {
    // By bytes: a line may start with any character, and a slice could split one.
    let scheme = ["https://", "http://"].into_iter().find(|scheme| {
        text.len() > scheme.len()
            && text.as_bytes()[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes())
    })?;
    let mut end = text.find(char::is_whitespace).unwrap_or(text.len());
    loop {
        let link = &text[..end];
        let Some(last) = link.chars().next_back() else {
            break;
        };
        let unmatched_close = last == ')' && link.matches('(').count() < link.matches(')').count();
        if ".,;:!?\"'>]}".contains(last) || unmatched_close {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    // Something after the scheme: a host at least.
    let host = &text[scheme.len()..end];
    (!host.is_empty() && !host.starts_with('/')).then_some(end)
}

/// What comes before a chat line's words, each run in its colour: the time and turn, and who
/// said it, as the stock chat stamps its lines.
pub type Lead = Vec<(String, egui::Color32)>;

/// The stock chat's colours, for the dark theme; the light theme takes them darker.
const TIMESTAMP: egui::Color32 = egui::Color32::from_rgb(0xCC, 0xCC, 0x33);
const MINE: egui::Color32 = egui::Color32::from_rgb(0x7F, 0xFF, 0xD4);
const OPPONENT: egui::Color32 = egui::Color32::from_rgb(0xFF, 0x7F, 0x50);
const STATUS: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xCC, 0x33);
const USER_INFO: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xFF, 0x00);
const ORANGE: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xA5, 0x00);

/// A stock colour as the theme shows it: as it is on dark, darker on light so it reads.
fn readable(ui: &egui::Ui, colour: egui::Color32) -> egui::Color32 {
    if ui.visuals().dark_mode {
        colour
    } else {
        theme::mix(colour, egui::Color32::BLACK, 0.45)
    }
}

/// A line's lead: "14:05, T3: " in the stock timestamp colour, then the speaker and ": " in
/// yours or another's colour, or a notice's (status or personal information) colour. `mine`
/// says the line is yours.
pub fn lead(ui: &egui::Ui, entry: &crate::wire::ChatEvent, mine: bool) -> Lead {
    let mut lead = Vec::new();
    if let Some(time) = &entry.time {
        let turn = entry
            .turn
            .as_deref()
            .map_or_else(String::new, |turn| format!(", {turn}"));
        lead.push((format!("{time}{turn}: "), readable(ui, TIMESTAMP)));
    }
    let speaker = entry.speaker();
    if !speaker.is_empty() {
        let (colour, separator) = match entry.kind.as_str() {
            "STATUS" => (STATUS, " "),
            "USER_INFO" => (USER_INFO, " "),
            _ if mine => (MINE, ": "),
            _ => (OPPONENT, ": "),
        };
        lead.push((format!("{speaker}{separator}"), readable(ui, colour)));
    }
    lead
}

/// The colour of a line's words, where the stock chat gives them one: a notice's colour, or
/// the orange or yellow XMage asks for; none for the usual text colour.
pub fn words_colour(ui: &egui::Ui, entry: &crate::wire::ChatEvent) -> Option<egui::Color32> {
    let colour = match (entry.colour.as_deref(), entry.kind.as_str()) {
        (Some("ORANGE"), _) => ORANGE,
        (Some("YELLOW"), _) => USER_INFO,
        (_, "STATUS") => STATUS,
        (_, "USER_INFO") => USER_INFO,
        _ => return None,
    };
    Some(readable(ui, colour))
}

/// A game log line naming no objects: its `lead`, then its words with mana symbols drawn, in
/// `colour` where XMage asks for one.
pub fn plain_log_line(
    ui: &mut egui::Ui,
    lead: &[(String, egui::Color32)],
    text: &str,
    colour: Option<egui::Color32>,
) {
    let style = |text: &str| {
        let text = RichText::new(text);
        match colour {
            Some(colour) => text.color(colour),
            None => text,
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (words, colour) in lead {
            ui.label(RichText::new(words).color(*colour));
        }
        crate::mana::inline(ui, text, &style);
    });
}

/// Draws a chat line after its `lead`: its words styled by `style`, with mana symbols drawn,
/// links and cards marked and live. Without symbols it is one wrapped label, lead and all.
pub fn line(
    ui: &mut egui::Ui,
    lead: &[(String, egui::Color32)],
    text: &str,
    style: impl Fn(&str) -> RichText,
    store: &Store,
    images: &mut CardImages,
) {
    let parts = parts(text);
    let palette = theme::palette();
    // A line with mana symbols, as the stock chat draws them: word by word, each link and card
    // its own label, since a laid out label can't hold a symbol.
    if crate::mana::has_symbols(text) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
            for (words, colour) in lead {
                ui.label(style(words).color(*colour));
            }
            for part in &parts {
                let shown = match part {
                    Part::Text(text) => {
                        crate::mana::inline(ui, text, &style);
                        continue;
                    }
                    Part::Link(link) => style(link).color(ui.visuals().hyperlink_color).underline(),
                    Part::Card(name) => style(name).color(palette.accent).underline(),
                };
                let response = ui.add(egui::Label::new(shown).sense(egui::Sense::click()));
                if let Some(pointer) = response.hover_pos() {
                    act(ui, *part, response, pointer, store, images);
                }
            }
        });
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    for (words, colour) in lead {
        style(words).color(*colour).append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    // Each part's characters in the laid out text, by count, after the lead's.
    let mut places = Vec::with_capacity(parts.len());
    let mut chars: usize = lead.iter().map(|(words, _)| words.chars().count()).sum();
    for part in &parts {
        let shown = match part {
            Part::Text(text) => style(text),
            Part::Link(link) => style(link).color(ui.visuals().hyperlink_color).underline(),
            Part::Card(name) => style(name).color(palette.accent).underline(),
        };
        let words = match part {
            Part::Text(text) => text,
            Part::Link(link) => link,
            Part::Card(name) => name,
        };
        shown.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
        let count = words.chars().count();
        places.push(chars..chars + count);
        chars += count;
    }
    job.wrap.max_width = ui.available_width();
    let galley = ui.painter().layout_job(job);
    let response = ui.add(egui::Label::new(Arc::clone(&galley)).sense(egui::Sense::click()));
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let Some(index) = glyph_at(&galley, pointer - response.rect.min) else {
        return;
    };
    let Some(part) = places
        .iter()
        .position(|place| place.contains(&index))
        .map(|at| parts[at])
    else {
        return;
    };
    act(ui, part, response, pointer, store, images);
}

/// What a link or card under the pointer does: a link opens on a click; a card shows once the
/// pointer rests on it and opens in a window on a click.
fn act(
    ui: &mut egui::Ui,
    part: Part<'_>,
    response: egui::Response,
    pointer: egui::Pos2,
    store: &Store,
    images: &mut CardImages,
) {
    match part {
        Part::Text(_) => {}
        Part::Link(link) => {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(link));
            }
            response.on_hover_text(format!("Open {link} in your browser"));
        }
        Part::Card(name) => {
            let Some(card) = looked_up(ui.ctx(), store, name) else {
                response.on_hover_text(format!("No card named “{name}” in the catalogue."));
                return;
            };
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked() {
                pin(ui.ctx(), &card.name);
            }
            // Once the pointer rests on the name, as the board's cards show theirs. Beside the
            // pointer in an area that takes no input: an egui tooltip that had to cover the
            // pointer (a small window on a Mac, 2026-12-08) took the hover from the name every
            // other frame and showed faint. Once shown it stays while the pointer is on the
            // name, moving or not, as a tooltip does.
            // Not while card pop-ups are off, as stock's hyperlink tooltips; a click still
            // opens the card.
            let Some(delay) = crate::theme::card_delay() else {
                return;
            };
            let still = ui.input(|input| input.pointer.time_since_last_movement());
            let shown_id = response.id.with("chat-card-shown");
            let pass = ui.ctx().cumulative_pass_nr();
            let shown_last: Option<u64> = ui.ctx().data(|data| data.get_temp(shown_id));
            let shown = shown_last.is_some_and(|last| last + 1 >= pass);
            if shown || still >= delay {
                ui.ctx().data_mut(|data| data.insert_temp(shown_id, pass));
                show_beside(ui.ctx(), response.id, pointer, &card, images);
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f32(delay - still));
            }
        }
    }
}

/// The room the card shown for a name takes across: [`crate::game_ui::preview_width`] and the
/// popup frame's margins.
fn shown_width() -> f32 {
    crate::game_ui::preview_width() + 30.0
}

/// A chat card's picture and text beside `pointer`: to its right, or to its left where the
/// window has no room, or under or over the line where neither side has. Beside it, it is never
/// over the pointer; under or over, only in a window too low for the card on either side of
/// the line, which the client's least window size leaves out. egui counts every widget of an
/// area in its hit test, even one that takes no input, so a card over the pointer took the
/// hover from the name, and on its first frame an area is as large as egui's default until
/// measured. So the card is pinned by its edge nearest the pointer and grows away from it, at
/// most [`shown_width`] across.
fn show_beside(
    context: &egui::Context,
    id: egui::Id,
    pointer: egui::Pos2,
    card: &GameCard,
    images: &mut CardImages,
) {
    let screen = context.content_rect();
    let gap = 18.0;
    let (pivot, at) = if pointer.x + gap + shown_width() <= screen.right() {
        (
            egui::Align2::LEFT_TOP,
            egui::pos2(pointer.x + gap, pointer.y - 60.0),
        )
    } else if pointer.x - gap - shown_width() >= screen.left() {
        (
            egui::Align2::RIGHT_TOP,
            egui::pos2(pointer.x - gap, pointer.y - 60.0),
        )
    } else if pointer.y - screen.top() < screen.bottom() - pointer.y {
        (
            egui::Align2::LEFT_TOP,
            egui::pos2(screen.left(), pointer.y + gap),
        )
    } else {
        (
            egui::Align2::LEFT_BOTTOM,
            egui::pos2(screen.left(), pointer.y - gap),
        )
    };
    egui::Area::new(id.with("chat-card"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .pivot(pivot)
        .fixed_pos(at)
        .default_size(egui::vec2(shown_width(), 200.0))
        .constrain(true)
        .show(context, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // Always as wide as with its picture: one that came after the card first
                // showed as text alone would widen it from the place laid out for the narrower
                // card, across the gap and over the pointer, for a frame.
                ui.set_width(crate::game_ui::preview_width());
                crate::game_ui::card_preview(ui, card, images);
                ui.weak("Click to keep it open.");
            });
        });
}

/// The character under `pointer`, relative to the galley, counted from the start of its text.
fn glyph_at(galley: &egui::Galley, pointer: egui::Vec2) -> Option<usize> {
    let mut index = 0;
    for placed in &galley.rows {
        for (i, glyph) in placed.row.glyphs.iter().enumerate() {
            let rect = glyph.logical_rect().translate(placed.pos.to_vec2());
            // The row's whole height, so the pointer between lines still finds a glyph.
            // At fractional zoom glyph origins snap to pixels independently of their
            // advances. Include the gap up to the next glyph on this line, never blank
            // space at the end of a wrapped line.
            let right = placed.row.glyphs.get(i + 1).map_or(rect.right(), |next| {
                rect.right().max(placed.pos.x + next.logical_rect().left())
            });
            let rect = egui::Rect::from_x_y_ranges(
                rect.left()..=right,
                placed.pos.y..=placed.pos.y + placed.row.size.y,
            );
            if rect.contains(pointer.to_pos2()) {
                return Some(index);
            }
            index += 1;
        }
        if placed.row.ends_with_newline {
            index += 1;
        }
    }
    None
}

/// How long a card looked up by name is kept before the catalogue is asked again, in
/// seconds: long enough that a hovered or pinned card isn't a catalogue query every frame,
/// short enough that a card the catalogue gains after an import is soon found.
const LOOKED_UP_FOR: f64 = 5.0;

/// The card named `name` in the catalogue, as the chat shows it, or `None` when there is
/// none; remembered for a few seconds.
fn looked_up(context: &egui::Context, store: &Store, name: &str) -> Option<Arc<GameCard>> {
    type Cards = HashMap<String, (f64, Option<Arc<GameCard>>)>;
    let id = egui::Id::new("chat-cards-looked-up");
    let now = context.input(|input| input.time);
    let kept = context.data_mut(|data| {
        let cards = data.get_temp_mut_or_default::<Arc<Cards>>(id);
        cards
            .get(name)
            .filter(|(when, _)| now - when < LOOKED_UP_FOR)
            .map(|(_, card)| card.clone())
    });
    if let Some(card) = kept {
        return card;
    }
    let card = store
        .card_named(name, true)
        .ok()
        .flatten()
        .map(|(printing, faces)| Arc::new(crate::game_ui::catalogue_card(&printing, &faces)));
    context.data_mut(|data| {
        let cards = Arc::make_mut(data.get_temp_mut_or_default::<Arc<Cards>>(id));
        cards.retain(|_, (when, _)| now - *when < LOOKED_UP_FOR);
        cards.insert(name.to_owned(), (now, card.clone()));
    });
    card
}

/// Where the card clicked in a chat is kept: shown in a window of its own until closed.
fn pinned_id() -> egui::Id {
    egui::Id::new("chat-card-pinned")
}

pub(crate) fn pin(context: &egui::Context, name: &str) {
    context.data_mut(|data| data.insert_temp(pinned_id(), name.to_owned()));
}

#[cfg(test)]
pub(crate) fn unpin(context: &egui::Context) {
    context.data_mut(|data| data.remove::<String>(pinned_id()));
}

/// The card last clicked in a chat, in a window over the screen until closed. Called once a
/// frame, after the screens.
pub fn show_pinned(context: &egui::Context, store: &Store, images: &mut CardImages) {
    let Some(name) = context.data(|data| data.get_temp::<String>(pinned_id())) else {
        return;
    };
    let Some(card) = looked_up(context, store, &name) else {
        context.data_mut(|data| data.remove::<String>(pinned_id()));
        return;
    };
    let mut open = true;
    // A long card is taller than a small window: its text scrolls under the title.
    let room = (context.content_rect().height() - 80.0).max(120.0);
    egui::Window::new(RichText::new(&name).strong())
        .id(egui::Id::new("chat-card-window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .constrain(true)
        .show(context, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("chat-card-text")
                .scroll_source(theme::SCROLL)
                .max_height(room)
                .show_scroll(ui, |ui| crate::game_ui::card_preview(ui, &card, images));
        });
    if !open {
        context.data_mut(|data| data.remove::<String>(pinned_id()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_leads_with_its_time_turn_and_speaker_in_the_stock_colours() {
        let entry = crate::wire::ChatEvent {
            room: uuid::Uuid::nil(),
            message_id: 1,
            kind: "TALK".into(),
            sender: "alice".into(),
            message: "gg".into(),
            sound: None,
            time: Some("14:05".into()),
            turn: Some("T3".into()),
            colour: None,
        };
        let context = egui::Context::default();
        let mut found = (Vec::new(), Vec::new(), None, None);
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                ui.visuals_mut().dark_mode = true;
                found.0 = lead(ui, &entry, true);
                found.1 = lead(ui, &entry, false);
                found.2 = words_colour(ui, &entry);
                let status = crate::wire::ChatEvent {
                    kind: "STATUS".into(),
                    ..entry.clone()
                };
                found.3 = words_colour(ui, &status);
            });
        });
        let (mine, theirs, words, status) = found;
        assert_eq!(mine[0], ("14:05, T3: ".to_owned(), TIMESTAMP));
        assert_eq!(mine[1], ("alice: ".to_owned(), MINE));
        assert_eq!(theirs[1].1, OPPONENT);
        assert_eq!(words, None);
        assert_eq!(status, Some(STATUS));
    }

    #[test]
    fn cards_and_links_are_found_in_a_line() {
        assert_eq!(
            parts("look at [[Scute Swarm]] here: https://scryfall.com/card/zen/180."),
            vec![
                Part::Text("look at "),
                Part::Card("Scute Swarm"),
                Part::Text(" here: "),
                Part::Link("https://scryfall.com/card/zen/180"),
                Part::Text("."),
            ]
        );
        // As the server writes a card it found, and two cards side by side.
        assert_eq!(
            parts("[[ Lightning Bolt ]][[Mountain]]"),
            vec![Part::Card("Lightning Bolt"), Part::Card("Mountain")]
        );
    }

    #[test]
    fn what_is_neither_stays_text() {
        for line in [
            "nothing here",
            "[[]] and [[ ]]",
            "[[never closed",
            "http:// alone",
            "https:///path",
            "mailto:someone@example.org",
            "ftp://example.org",
            "nothttps://example.org",
        ] {
            assert_eq!(parts(line), vec![Part::Text(line)], "{line}");
        }
    }

    #[test]
    fn a_link_keeps_its_brackets_but_not_the_sentence_around_it() {
        assert_eq!(
            parts("(see https://en.wikipedia.org/wiki/Magic_(card_game))"),
            vec![
                Part::Text("(see "),
                Part::Link("https://en.wikipedia.org/wiki/Magic_(card_game)"),
                Part::Text(")"),
            ]
        );
        assert_eq!(
            parts("\"https://example.org/a\", then"),
            vec![
                Part::Text("\""),
                Part::Link("https://example.org/a"),
                Part::Text("\", then"),
            ]
        );
    }

    #[test]
    fn any_language_is_read_without_splitting_a_character() {
        for line in [
            "你好世界",
            "日本語のテキストです",
            "åäö",
            "😀😀😀😀😀😀😀😀😀",
        ] {
            assert_eq!(parts(line), vec![Part::Text(line)], "{line}");
        }
        assert_eq!(
            parts("Ætherflux: [[Æther Vial]] på https://example.se/å"),
            vec![
                Part::Text("Ætherflux: "),
                Part::Card("Æther Vial"),
                Part::Text(" på "),
                Part::Link("https://example.se/å"),
            ]
        );
        assert_eq!(
            parts("看 https://例子.测试 吧"),
            vec![
                Part::Text("看 "),
                Part::Link("https://例子.测试"),
                Part::Text(" 吧"),
            ]
        );
    }

    #[test]
    fn a_name_too_long_is_not_a_card() {
        let long = format!("[[{}]]", "x".repeat(NAME_LONGEST + 1));
        assert_eq!(parts(&long), vec![Part::Text(&long)]);
    }
}

/// Session.java numbers callbacks from one again after reconnect. Keep prior chat
/// visible under local IDs so it cannot hide new messages with the same server IDs.
pub(crate) fn archive(lines: &mut std::collections::VecDeque<crate::wire::ChatEvent>) {
    for (index, line) in lines.iter_mut().enumerate() {
        line.message_id = -(index as i64) - 1;
    }
}

/// A full history evicts old lines, so its length alone cannot identify a new reply.
pub(crate) fn local_id(lines: &std::collections::VecDeque<crate::wire::ChatEvent>) -> i64 {
    lines
        .iter()
        .map(|line| line.message_id)
        .min()
        .unwrap_or(0)
        .min(0)
        - 1
}

/// The text being edited belongs to the keyboard. An acknowledgement, even for an
/// identical message, must only affect the submitted line at the front of the queue.
#[derive(Default)]
pub(crate) struct Outbox {
    pub draft: String,
    lines: std::collections::VecDeque<String>,
    sending: bool,
    failed: bool,
}

impl Outbox {
    pub fn submit(&mut self) {
        if !self.draft.trim().is_empty() {
            self.lines.push_back(std::mem::take(&mut self.draft));
        }
    }

    pub fn emote(&mut self, phrase: &str) {
        self.lines.push_back(phrase.to_owned());
    }

    pub fn take_next(&mut self) -> Option<String> {
        if self.sending || self.failed {
            return None;
        }
        let line = self.lines.front()?.clone();
        self.sending = true;
        Some(line)
    }

    pub fn sent(&mut self) {
        if std::mem::take(&mut self.sending) {
            self.lines.pop_front();
        }
    }

    pub fn interrupted(&mut self) {
        if std::mem::take(&mut self.sending) {
            self.failed = true;
        }
    }

    pub(crate) fn unconfirmed(&self) -> Option<&str> {
        self.lines
            .front()
            .filter(|_| self.failed)
            .map(String::as_str)
    }

    /// The server may already have received a line when the connection drops.
    /// Only retry it on an explicit click, preserving both the draft and send order.
    pub fn show_failure(&mut self, ui: &mut egui::Ui) {
        if let Some(line) = self.unconfirmed().map(str::to_owned) {
            ui.horizontal_wrapped(|ui| {
                ui.label("Send unconfirmed").on_hover_text(line);
                if ui.button("Retry").clicked() {
                    self.failed = false;
                } else if ui.button("Discard").clicked() {
                    self.lines.pop_front();
                    self.failed = false;
                }
            });
        }
    }
}

#[test]
fn typing_ahead_keeps_each_line_separate_and_in_order() {
    let mut chat = Outbox::default();
    chat.draft.push_str("One");
    chat.submit();
    assert_eq!(chat.take_next().as_deref(), Some("One"));
    chat.draft.push_str("One");
    chat.sent();
    assert_eq!(chat.draft, "One");
    chat.submit();
    chat.draft.push_str("Two");
    chat.submit();
    chat.draft.push_str("Three");
    chat.emote("Hello!");
    for line in ["One", "Two", "Hello!"] {
        assert_eq!(chat.take_next().as_deref(), Some(line));
        assert!(chat.take_next().is_none());
        chat.sent();
    }
    assert_eq!(chat.draft, "Three");
    chat.submit();
    assert_eq!(chat.take_next().as_deref(), Some("Three"));
    chat.draft.push_str("Four");
    chat.interrupted();
    assert!(chat.take_next().is_none());
    assert_eq!(chat.draft, "Four");
    assert_eq!(chat.lines[0], "Three");
}
