//! The card hints helper, as the stock client's (`CardHintsHelperDialog`): a window listing
//! the hints of every card in sight (your hand, the stack, each player's battlefield, command
//! zone, graveyard and exile, and XMage's helper emblems), for one player or all, grouped by
//! hint or by card, filtered by any words typed. Up to five are open at once.

use crate::theme::ShowScroll;
use eframe::egui::{self, RichText};
use uuid::Uuid;

use super::widgets::{InGame, log_line};
use crate::card_images::CardImages;
use crate::catalogue::Store;
use crate::game::{GameCard, GameView, LogPiece};
use crate::theme;

/// The most windows open at once, as in the stock client (`GUI_MAX_CARD_HINTS_DIALOGS_PER_GAME`).
pub(super) const MOST_WINDOWS: usize = 5;
/// Card ids shown after a hint before "and N other" (`MAX_CARD_IDS_PER_HINT`).
const IDS_PER_HINT: usize = 3;
const EMPTY: &str = "Game not started or nothing to show";
const SEARCH_HINT: &str = "Filter hints by any words in player, card, id or hint";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Group {
    /// One line per hint, with the cards that have it.
    #[default]
    Hints,
    /// Each card with its hints, under its player and zone.
    Cards,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::Hints => "Hints",
            Self::Cards => "Cards",
        }
    }
}

/// One open helper window and its choices.
#[derive(Debug, Default)]
pub(super) struct HintsWindow {
    /// Tells the windows apart, for egui and for their places.
    pub(super) number: u32,
    /// The player whose cards are listed; none for all.
    pub(super) player: Option<String>,
    pub(super) group: Group,
    pub(super) search: String,
    /// Asked to come to the front: a sixth open brings the last one up instead.
    pub(super) raise: bool,
}

/// A card with hints, where it is and whose.
#[derive(Debug, Clone, Copy)]
pub(super) struct HintCard<'a> {
    /// The player; none for a watcher's hand-less view of the stack.
    pub(super) player: Option<&'a str>,
    pub(super) zone: &'static str,
    pub(super) card: &'a GameCard,
}

impl HintCard<'_> {
    /// "Lightning Bolt [3fa]", the stock `CardView.getIdName`.
    fn id_name(&self) -> String {
        format!("{} {}", self.card.name, short_id(self.card.id))
    }

    /// Whether any of the words is in the player, zone, card, id or hints, as the stock
    /// search (any word, not all).
    fn matches(&self, words: &[String]) -> bool {
        let base = format!(
            "{}@{}@{}",
            self.player.unwrap_or_default(),
            self.zone,
            self.id_name()
        )
        .to_lowercase();
        let hints = self.card.hints.join("@").to_lowercase();
        words
            .iter()
            .any(|word| base.contains(word.as_str()) || hints.contains(word.as_str()))
    }
}

/// "[3fa]": the first three characters of a card's id, as the stock helper names cards.
fn short_id(id: Uuid) -> String {
    format!("[{}]", &id.to_string()[..3])
}

/// The cards with hints, in the stock order: your hand, the helper emblems and the stack
/// (yours), then each player's battlefield, command zone, graveyard and exile.
pub(super) fn cards_with_hints(view: &GameView) -> Vec<HintCard<'_>> {
    let me = view
        .player
        .and_then(|id| view.players.iter().find(|player| player.id == id))
        .map(|player| player.name.as_str());
    let mut zones: Vec<(Option<&str>, &'static str, &[GameCard])> = vec![
        (me, "hand", &view.hand),
        (me, "xmage", &view.helper_emblems),
        (me, "stack", &view.stack),
    ];
    for player in &view.players {
        let name = Some(player.name.as_str());
        // Phased out permanents are still on the battlefield, and XMage's battlefield lists
        // them, as the stock helper shows them.
        zones.push((name, "battlefield", &player.battlefield));
        zones.push((name, "battlefield", &player.phased_out));
        zones.push((name, "command", &player.command));
        zones.push((name, "graveyard", &player.graveyard));
        zones.push((name, "exile", &player.exile));
    }
    let mut found: Vec<HintCard<'_>> = zones
        .into_iter()
        .flat_map(|(player, zone, cards)| {
            cards
                .iter()
                .map(move |card| HintCard { player, zone, card })
        })
        .collect();
    found.retain(|found| !found.card.hints.is_empty());
    found
}

/// The players to filter by: all, then you, then the others.
pub(super) fn players(view: &GameView) -> Vec<String> {
    let mut names: Vec<String> = view
        .players
        .iter()
        .filter(|player| Some(player.id) == view.player)
        .chain(
            view.players
                .iter()
                .filter(|player| Some(player.id) != view.player),
        )
        .map(|player| player.name.clone())
        .collect();
    names.dedup();
    names
}

/// A group's player (none for a watcher) and zone ("" when grouped by hint).
type GroupKey<'a> = (Option<&'a str>, &'a str);

/// The window's lines: a player (and zone) heading, then what is under it; an empty line
/// between groups.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Line {
    Heading(String),
    Pieces(Vec<LogPiece>),
    Gap,
}

/// The lines to show for the cards found, the player chosen (none for all), the words searched
/// and the grouping, as the stock helper lays them out.
pub(super) fn lines(
    found: &[HintCard<'_>],
    player: Option<&str>,
    search: &str,
    group: Group,
) -> Vec<Line> {
    let words: Vec<String> = search
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let shown: Vec<HintCard<'_>> = found
        .iter()
        .filter(|found| player.is_none_or(|player| found.player == Some(player)))
        .filter(|found| words.is_empty() || found.matches(&words))
        .copied()
        .collect();
    // Groups by player, or by player and zone, in the order first met; by card name within.
    // (The stock helper starts a group again when one comes back after another, which lost the
    // first part of it; here it joins the first.)
    let mut groups: Vec<(GroupKey<'_>, Vec<HintCard<'_>>)> = Vec::new();
    for found in shown {
        let key = (
            found.player,
            if group == Group::Cards {
                found.zone
            } else {
                ""
            },
        );
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, cards)) => cards.push(found),
            None => groups.push((key, vec![found])),
        }
    }
    let mut lines = Vec::new();
    for ((owner, zone), mut cards) in groups {
        cards.sort_by(|a, b| a.card.name.cmp(&b.card.name));
        if !lines.is_empty() {
            lines.push(Line::Gap);
        }
        let owner = owner.unwrap_or("watcher");
        lines.push(Line::Heading(match group {
            Group::Hints => format!("{owner}:"),
            Group::Cards => format!("{owner} - {zone}:"),
        }));
        match group {
            Group::Hints => {
                let mut hints: Vec<&str> = cards
                    .iter()
                    .flat_map(|found| found.card.hints.iter().map(String::as_str))
                    .collect();
                hints.sort_unstable();
                hints.dedup();
                for hint in hints {
                    let mut with: Vec<&HintCard<'_>> = cards
                        .iter()
                        .filter(|found| found.card.hints.iter().any(|known| known == hint))
                        .collect();
                    // By id, as they show by id, in the order the ids read. (The stock helper
                    // uses Java's order, which compares an id's halves as signed numbers, so
                    // "[800]" came before "[100]".)
                    with.sort_by_key(|found| found.card.id);
                    let mut pieces = vec![LogPiece::Text(format!("{hint} ("))];
                    for (index, found) in with.iter().take(IDS_PER_HINT).enumerate() {
                        if index > 0 {
                            pieces.push(LogPiece::Text(", ".into()));
                        }
                        pieces.push(LogPiece::Object {
                            name: short_id(found.card.id),
                            id: Some(found.card.id),
                            alternative: Some(found.card.name.clone()),
                        });
                    }
                    if with.len() > IDS_PER_HINT {
                        pieces.push(LogPiece::Text(format!(
                            " and {} other",
                            with.len() - IDS_PER_HINT
                        )));
                    }
                    pieces.push(LogPiece::Text(")".into()));
                    lines.push(Line::Pieces(pieces));
                }
            }
            Group::Cards => {
                for found in cards {
                    for hint in &found.card.hints {
                        lines.push(Line::Pieces(vec![
                            LogPiece::Object {
                                name: found.card.name.clone(),
                                id: Some(found.card.id),
                                alternative: None,
                            },
                            LogPiece::Text(format!(" {}: {hint}", short_id(found.card.id))),
                        ]));
                    }
                }
            }
        }
    }
    lines
}

impl HintsWindow {
    /// "Card hints helper [You, Hints, bolt]", as the stock title.
    pub(super) fn title(&self) -> String {
        let mut settings: Vec<&str> = Vec::new();
        if let Some(player) = &self.player {
            settings.push(player);
        }
        settings.push(self.group.label());
        if !self.search.trim().is_empty() {
            settings.push(self.search.trim());
        }
        format!("Card hints helper [{}]", settings.join(", "))
    }

    /// Draws the window; false once it is closed.
    pub(super) fn show(
        &mut self,
        context: &egui::Context,
        game: InGame<'_>,
        (store, images): (&Store, &mut CardImages),
    ) -> bool {
        let id = egui::Id::new(("card-hints", self.number));
        let mut open = true;
        // Each a little apart, so all are seen (the stock windows start at a random offset).
        let offset = 24.0 * (self.number % MOST_WINDOWS as u32) as f32;
        let window = egui::Window::new(self.title())
            .id(id)
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .constrain(true)
            .default_size([400.0, 300.0])
            .min_size([200.0, 100.0])
            .default_pos(
                context.content_rect().center() - egui::vec2(200.0 - offset, 150.0 - offset),
            );
        let (view, ..) = game;
        let shown = window.show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                let everyone = "All players";
                crate::combo_box::ComboBox::from_id_salt(("card-hints-player", self.number))
                    .selected_text(self.player.as_deref().unwrap_or(everyone))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.player, None, everyone);
                        for name in players(view) {
                            ui.selectable_value(&mut self.player, Some(name.clone()), name);
                        }
                    });
                crate::combo_box::ComboBox::from_id_salt(("card-hints-group", self.number))
                    .selected_text(self.group.label())
                    .show_ui(ui, |ui| {
                        for group in [Group::Hints, Group::Cards] {
                            ui.selectable_value(&mut self.group, group, group.label());
                        }
                    });
                ui.add(
                    crate::theme::singleline(ui, &mut self.search)
                        .hint_text("search")
                        .desired_width(120.0),
                )
                .on_hover_text(SEARCH_HINT);
                if ui
                    .add_enabled(!self.search.is_empty(), egui::Button::new("×"))
                    .on_hover_text("Clear search field")
                    .clicked()
                {
                    self.search.clear();
                }
            });
            ui.separator();
            let found = cards_with_hints(view);
            let lines = lines(&found, self.player.as_deref(), &self.search, self.group);
            egui::ScrollArea::vertical()
                .id_salt(("card-hints-lines", self.number))
                .auto_shrink(false)
                .show_scroll(ui, |ui| {
                    if lines.is_empty() {
                        ui.add_space(8.0);
                        ui.weak(EMPTY);
                    }
                    for line in &lines {
                        match line {
                            Line::Heading(text) => {
                                ui.label(RichText::new(text).strong().color(theme::INFO));
                            }
                            Line::Pieces(pieces) => {
                                log_line(ui, &[], pieces, None, game, store, images)
                            }
                            Line::Gap => ui.add_space(8.0),
                        }
                    }
                });
        });
        if self.raise
            && let Some(shown) = &shown
        {
            context.move_to_top(shown.response.layer_id);
            self.raise = false;
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::GamePlayer;

    fn card(id: u128, name: &str, hints: &[&str]) -> GameCard {
        GameCard {
            id: Uuid::from_u128(id),
            name: name.into(),
            hints: hints.iter().map(|hint| (*hint).to_owned()).collect(),
            ..GameCard::default()
        }
    }

    fn text(line: &Line) -> String {
        match line {
            Line::Heading(text) => text.clone(),
            Line::Gap => String::new(),
            Line::Pieces(pieces) => pieces
                .iter()
                .map(|piece| match piece {
                    LogPiece::Text(text) => text.as_str(),
                    LogPiece::Object { name, .. } => name.as_str(),
                })
                .collect(),
        }
    }

    fn view() -> GameView {
        let me = Uuid::from_u128(1);
        GameView {
            player: Some(me),
            hand: vec![card(0x10 << 120, "Zealous Conscripts", &["Monarch: you"])],
            helper_emblems: vec![card(0x20 << 120, "The Ring", &["Ring level: 2"])],
            players: vec![
                GamePlayer {
                    id: Uuid::from_u128(2),
                    name: "Them".into(),
                    battlefield: vec![
                        card(0x30 << 120, "Bear", &["Can't block"]),
                        card(0x40 << 120, "Bear", &["Can't block"]),
                        card(0x50 << 120, "Bear", &["Can't block"]),
                        card(0x60 << 120, "Bear", &["Can't block"]),
                        card(0x70 << 120, "Plain Bear", &[]),
                    ],
                    ..GamePlayer::default()
                },
                GamePlayer {
                    id: me,
                    name: "You".into(),
                    graveyard: vec![card(0x80 << 120, "Anger", &["Monarch: you"])],
                    ..GamePlayer::default()
                },
            ],
            ..GameView::default()
        }
    }

    #[test]
    fn the_hints_list_by_hint_with_three_ids_then_a_count() {
        let view = view();
        let found = cards_with_hints(&view);
        assert_eq!(found.len(), 7, "the bear without hints is left out");
        let lines: Vec<String> = lines(&found, None, "", Group::Hints)
            .iter()
            .map(text)
            .collect();
        assert_eq!(
            lines,
            [
                "You:",
                "Monarch: you ([100], [800])",
                "Ring level: 2 ([200])",
                "",
                "Them:",
                "Can't block ([300], [400], [500] and 1 other)",
            ],
            "your hand, emblems and graveyard join under one heading"
        );
    }

    #[test]
    fn phased_out_permanents_are_listed_with_the_battlefield() {
        let mut view = view();
        view.players[0].phased_out = vec![card(0x90 << 120, "Gone Bear", &["Phased out"])];
        let found = cards_with_hints(&view);
        assert!(
            found
                .iter()
                .any(|hint| hint.card.name == "Gone Bear" && hint.zone == "battlefield"),
            "XMage's battlefield holds them, as the stock helper lists them"
        );
    }

    #[test]
    fn the_hints_list_by_card_under_player_and_zone() {
        let view = view();
        let found = cards_with_hints(&view);
        let lines: Vec<String> = lines(&found, Some("You"), "", Group::Cards)
            .iter()
            .map(text)
            .collect();
        assert_eq!(
            lines,
            [
                "You - hand:",
                "Zealous Conscripts [100]: Monarch: you",
                "",
                "You - xmage:",
                "The Ring [200]: Ring level: 2",
                "",
                "You - graveyard:",
                "Anger [800]: Monarch: you",
            ]
        );
    }

    #[test]
    fn a_search_keeps_cards_matching_any_word() {
        let view = view();
        let found = cards_with_hints(&view);
        let shown = |search| -> Vec<String> {
            lines(&found, None, search, Group::Cards)
                .iter()
                .map(text)
                .filter(|line| line.contains('['))
                .collect()
        };
        assert_eq!(shown("RING"), ["The Ring [200]: Ring level: 2"]);
        assert_eq!(
            shown("  anger   ring "),
            ["The Ring [200]: Ring level: 2", "Anger [800]: Monarch: you"]
        );
        assert_eq!(shown("[300]").len(), 1, "by the id shown");
        assert_eq!(shown("graveyard"), ["Anger [800]: Monarch: you"], "by zone");
        assert!(shown("nothing like it").is_empty());
        assert!(lines(&found, Some("Nobody"), "", Group::Hints).is_empty());
    }

    #[test]
    fn the_title_says_the_choices() {
        let mut window = HintsWindow::default();
        assert_eq!(window.title(), "Card hints helper [Hints]");
        window.player = Some("You".into());
        window.group = Group::Cards;
        window.search = " bolt ".into();
        assert_eq!(window.title(), "Card hints helper [You, Cards, bolt]");
    }
}
