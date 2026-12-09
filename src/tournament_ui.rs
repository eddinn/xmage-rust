use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use eframe::egui;
use uuid::Uuid;

use crate::board;
use crate::card_images::CardImages;
use crate::catalogue::{Face, Store};
use crate::deck::{Deck, Entry, Zone};
use crate::deck_editor::land_cards;
use crate::draft_log::DraftLog;
use crate::lands;
use crate::lobby_session::Request;
use crate::theme;
use crate::tournament::{
    BASICS, DraftCard, DraftProgress, DraftStart, PickSuggestion, PrintingRef, TournamentStart,
    TournamentView, validate_limited_pool,
};

pub struct TournamentScreen {
    pub start: TournamentStart,
    pub view: Option<TournamentView>,
    pub draft: Option<DraftScreen>,
    pub limited: Option<LimitedEditor>,
    pub result: Option<String>,
    pub confirm_quit: bool,
    cards: CardDetails,
}

impl TournamentScreen {
    pub fn new(start: TournamentStart) -> Self {
        Self {
            start,
            view: None,
            draft: None,
            limited: None,
            result: None,
            confirm_quit: false,
            cards: CardDetails::default(),
        }
    }

    pub fn title(&self) -> &str {
        self.view
            .as_ref()
            .filter(|view| !view.name.is_empty())
            .map_or("Tournament", |view| &view.name)
    }

    /// The draft's card mark to send, apart from other requests so it doesn't make the
    /// screen wait.
    pub fn take_mark(&mut self) -> Option<Request> {
        self.draft.as_mut().and_then(DraftScreen::take_mark)
    }

    pub fn in_activity(&self) -> bool {
        self.draft.is_some() || self.limited.is_some()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
        images: &mut CardImages,
        can_watch_pairing: bool,
    ) -> Result<Option<Request>> {
        let mut show_result = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(self.title());
            if !self.in_activity()
                && ui
                    .add_enabled(!busy, egui::Button::new("Refresh standings"))
                    .clicked()
            {
                show_result = Some(Request::RefreshTournament);
            }
            // Nothing to withdraw from once the event is over, as XMage marks a finished
            // tournament "Finished" in its view also for a player knocked out earlier.
            let finished = self
                .view
                .as_ref()
                .is_some_and(|view| view.state == "Finished");
            let watching = self.start.player.is_none() || self.result.is_some() || finished;
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(if watching {
                        "Back to lobby"
                    } else {
                        "Withdraw…"
                    }),
                )
                .clicked()
            {
                if watching {
                    show_result = Some(Request::QuitTournament);
                } else {
                    self.confirm_quit = true;
                }
            }
        });
        if self.confirm_quit {
            let mut cancel = false;
            let dialog =
                crate::theme::modal(ui.ctx(), egui::Id::new("withdraw-tournament"), |ui| {
                    crate::theme::dialog_heading(ui, "Withdraw from tournament?");
                    ui.label("XMage will remove you from the event and any current pairing.");
                    ui.horizontal(|ui| {
                        cancel = ui.button("Keep playing").clicked();
                        if ui.button("Withdraw").clicked() {
                            show_result = Some(Request::QuitTournament);
                        }
                    });
                });
            if cancel || dialog.should_close() || show_result.is_some() {
                self.confirm_quit = false;
            }
        }
        let blocked = busy || self.confirm_quit;
        if let Some(editor) = &mut self.limited {
            let request = editor.show(ui, blocked, store, &mut self.cards, images)?;
            return Ok(show_result.or(request));
        }
        if let Some(draft) = &mut self.draft {
            let request = draft.show(ui, blocked, store, &mut self.cards, images);
            return Ok(show_result.or(request));
        }
        if let Some(result) = &self.result {
            ui.label(result);
        }
        if let Some(view) = &self.view {
            show_result = show_result.or(show_standings(ui, view, can_watch_pairing, !blocked));
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Waiting for the tournament standings…");
            });
        }
        Ok(show_result)
    }
}

fn show_standings(
    ui: &mut egui::Ui,
    view: &TournamentView,
    can_watch_pairing: bool,
    enabled: bool,
) -> Option<Request> {
    ui.weak(format!("{} · {}", view.mode, view.state));
    if !view.info.is_empty() {
        ui.label(&view.info);
    }
    let mut watch = None;
    ui.columns(2, |columns| {
        let [standings, rounds] = columns else { return };
        standings.strong("Standings");
        // A player a row, the name cut to the column with the whole name and state on hover,
        // and the points and record below it, wrapping to the column's width.
        for player in &view.players {
            standings
                .add(egui::Label::new(&player.name).truncate())
                .on_hover_text(format!("{}\n{}", player.name, player.state));
            standings.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{} points · {}", player.points, player.record))
                        .small()
                        .color(crate::theme::palette().muted),
                );
            });
            standings.add_space(4.0);
        }
        rounds.strong("Round pairings");
        if view.pairings.is_empty() {
            rounds.weak("XMage will publish pairings once the round begins.");
        }
        for pairing in &view.pairings {
            rounds.horizontal_wrapped(|ui| {
                let weak = ui.visuals().weak_text_color();
                crate::theme::joined_label(
                    ui,
                    [
                        egui::RichText::new(format!("Round {}  ", pairing.round)).strong(),
                        egui::RichText::new(format!("{}  ", pairing.players)),
                        egui::RichText::new(&pairing.state).color(weak),
                    ],
                );
                if can_watch_pairing
                    && view.watching_allowed
                    && let Some(table) = pairing.watchable_table()
                    && ui
                        .add_enabled(enabled, egui::Button::new("Watch"))
                        .clicked()
                {
                    watch = Some(Request::WatchPairing(table));
                }
            });
            if !pairing.result.is_empty() {
                rounds.label(&pairing.result);
            }
        }
    });
    watch
}

#[derive(Default)]
pub(crate) struct CardDetails(HashMap<PrintingRef, Detail>);

struct Detail {
    name: String,
    faces: Vec<Face>,
    rarity: String,
}

impl Detail {
    /// What the draft reasons need to know about the card.
    fn facts(&self) -> crate::draft_reasons::Facts {
        let face = self.faces.first();
        crate::draft_reasons::Facts {
            cost: face.map(|face| face.mana_cost.clone()).unwrap_or_default(),
            type_line: face.map(|face| face.type_line.clone()).unwrap_or_default(),
            rules: self
                .faces
                .iter()
                .map(|face| face.rules.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            rarity: self.rarity.clone(),
        }
    }
}

impl CardDetails {
    fn get<'a>(&'a mut self, printing: &PrintingRef, store: &Store) -> &'a Detail {
        self.0.entry(printing.clone()).or_insert_with(|| {
            let (name, faces) = store
                .card_by_printing(&printing.set, &printing.number)
                .ok()
                .flatten()
                .unwrap_or_else(|| (printing.label(), Vec::new()));
            let rarity = store
                .rarity_of(&printing.set, &printing.number)
                .ok()
                .flatten()
                .unwrap_or_default();
            Detail {
                name,
                faces,
                rarity,
            }
        })
    }

    /// The card's picture beside its text, as a card shows on hover everywhere else.
    fn show_card(
        &mut self,
        ui: &mut egui::Ui,
        printing: &PrintingRef,
        store: &Store,
        images: &mut CardImages,
    ) {
        let name = self.get(printing, store).name.clone();
        ui.horizontal_top(|ui| {
            let width = 220.0;
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, width * board::CARD_ASPECT),
                egui::Sense::hover(),
            );
            board::printing_picture(
                ui,
                rect,
                &name,
                (&printing.set, &printing.number, false),
                images,
            );
            ui.vertical(|ui| {
                ui.set_max_width(260.0);
                self.show(ui, printing, store);
            });
        });
    }

    fn show(&mut self, ui: &mut egui::Ui, printing: &PrintingRef, store: &Store) {
        let detail = self.get(printing, store);
        ui.strong(&detail.name);
        ui.weak(printing.label());
        for face in &detail.faces {
            if detail.faces.len() > 1 {
                ui.strong(&face.name);
            }
            crate::mana::label(
                ui,
                &format!("{}  {}", face.type_line, face.mana_cost),
                |text| egui::RichText::new(text),
            );
            if !face.stats.is_empty() {
                ui.weak(&face.stats);
            }
            crate::mana::label(ui, &face.rules, |text| egui::RichText::new(text));
        }
        if detail.faces.is_empty() {
            ui.weak("Printing details are unavailable in the local catalogue.");
        }
    }
}

pub struct DraftScreen {
    start: DraftStart,
    position: (i64, i64),
    sets: Vec<String>,
    players: Vec<String>,
    booster: Vec<DraftCard>,
    picks: Vec<DraftCard>,
    deadline: Option<Instant>,
    selected: Option<Uuid>,
    /// The deadline the countdown sound already played for.
    warned: Option<Instant>,
    /// The stock client's draft log, while it can be written.
    log: Option<DraftLog>,
    log_error: Option<String>,
    /// The pack last seen, whose pick the next picks show.
    logged_pack: Option<((i64, i64), Vec<DraftCard>)>,
    /// A newly selected card to mark for the server.
    mark: Option<Uuid>,
    /// The server's suggestions for the pack on screen, best first.
    suggestions: Vec<PickSuggestion>,
    /// Picks hidden as the stock draft hides them: XMage keeps them in the sideboard when the
    /// deck is built, and the rest go to the main deck.
    hidden: BTreeSet<Uuid>,
}

impl DraftScreen {
    pub fn new(start: DraftStart, log: Option<DraftLog>) -> Self {
        Self {
            start,
            position: (0, 0),
            sets: Vec::new(),
            players: Vec::new(),
            booster: Vec::new(),
            picks: Vec::new(),
            deadline: None,
            selected: None,
            warned: None,
            log,
            log_error: None,
            logged_pack: None,
            mark: None,
            suggestions: Vec::new(),
            hidden: BTreeSet::new(),
        }
    }

    /// The mark to send for the selected card, once.
    fn take_mark(&mut self) -> Option<Request> {
        self.mark.take().map(|card| Request::MarkDraft {
            draft: self.start.id,
            position: self.position,
            card,
        })
    }

    fn log_failed(&mut self, error: anyhow::Error) {
        self.log = None;
        self.log_error = Some(format!("The draft log stopped: {error:#}"));
    }

    pub fn update(&mut self, progress: DraftProgress, deadline: Option<Instant>, store: &Store) {
        if self.start.id != progress.id {
            return;
        }
        self.sets = progress.sets;
        self.players = progress.players;
        if !self.players.is_empty()
            && let Some(log) = &mut self.log
            && let Err(error) = log.header(&self.players, SystemTime::now())
        {
            self.log_failed(error);
        }
        if let Some(pick) = progress.pick {
            if progress.position < self.position {
                return;
            }
            // As the stock log does, each pick is the card from the pack seen before that is now
            // among your picks, which covers picks the server made when time ran out.
            if let Some((position, pack)) = self.logged_pack.take()
                && let Some(taken) = pick
                    .picks
                    .iter()
                    .find(|card| pack.iter().any(|offered| offered.id == card.id))
            {
                self.log_pick(position, taken, &pack, store);
            }
            self.picks = pick.picks;
            if pick.picking && !pick.booster.is_empty() {
                if progress.position != self.position && pick.booster.len() == 1 {
                    // The last card of a pack is yours whatever you do.
                    self.log_pick(progress.position, &pick.booster[0], &pick.booster, store);
                } else if progress.position != self.position {
                    self.logged_pack = Some((progress.position, pick.booster.clone()));
                }
                self.position = progress.position;
                self.booster = pick.booster;
                self.suggestions = pick.suggestions;
                self.deadline = deadline;
                self.selected = None;
            }
        }
    }

    /// Writes one pick to the draft log, under the pack's set code.
    fn log_pick(
        &mut self,
        position: (i64, i64),
        taken: &DraftCard,
        pack: &[DraftCard],
        store: &Store,
    ) {
        let Some(log) = &self.log else {
            return;
        };
        let name = |card: &DraftCard| {
            store
                .card_by_printing(&card.printing.set, &card.printing.number)
                .ok()
                .flatten()
                .map_or_else(
                    || format!("{} #{}", card.printing.set, card.printing.number),
                    |(name, _)| name,
                )
        };
        let names: Vec<String> = pack.iter().map(name).collect();
        let set = taken.printing.set.to_ascii_uppercase();
        if let Err(error) = log.pick(&set, position.0, position.1, &name(taken), &names) {
            self.log_failed(error);
        }
    }

    pub fn picked(&mut self, position: (i64, i64), picks: Option<Vec<DraftCard>>) {
        if self.position != position {
            return;
        }
        self.selected = None;
        self.booster.clear();
        self.suggestions.clear();
        self.deadline = None;
        crate::sounds::play(crate::sounds::Sound::DraftSelect);
        if let Some(picks) = picks {
            self.picks = picks;
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
        details: &mut CardDetails,
        images: &mut CardImages,
    ) -> Option<Request> {
        let ready =
            !self.booster.is_empty() && self.deadline.is_none_or(|time| time > Instant::now());
        if let Some(error) = &self.log_error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        } else if let Some(log) = &self.log {
            ui.weak(format!("Logging your picks to {}", log.path().display()));
        }
        ui.horizontal_wrapped(|ui| {
            if self.position.0 > 0 {
                ui.strong(format!(
                    "Pack {} · Pick {}",
                    self.position.0, self.position.1
                ));
            }
            if let Some(deadline) = self.deadline {
                // The stock draft warns six seconds before a pick is made for you.
                countdown(ui, deadline, 6, &mut self.warned);
            }
            if !self.sets.is_empty() {
                ui.weak(self.sets.join(" · "));
            }
            if !self.players.is_empty() {
                ui.label(format!("{} seats", self.players.len()))
                    .on_hover_text(self.players.join("\n"));
            }
        });
        let mut picked = None;
        let hidden: Vec<Uuid> = self.hidden.iter().copied().collect();
        let (draft, position) = (self.start.id, self.position);
        let pick = |card: Uuid| Request::PickDraft {
            draft,
            position,
            card,
            hidden: hidden.clone(),
        };
        // F9 shows every hidden pick again, as in the stock draft.
        if ui.input(|input| input.key_pressed(egui::Key::F9)) {
            self.hidden.clear();
        }
        // The pack as card pictures, as MTG Arena and the stock draft grid show it: a click
        // selects a card, a double-click or Pick takes it. Your picks list on the right.
        let picks_width = (ui.available_width() * 0.24).clamp(200.0, 320.0);
        // Between the pack and the picks: the separator and the spacing on both sides of it.
        let between = 2.0 * ui.spacing().item_spacing.x + 6.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - picks_width - between).max(300.0));
                ui.horizontal(|ui| {
                    ui.strong(format!("Pack · {} cards", self.booster.len()));
                    let chosen = self
                        .booster
                        .iter()
                        .find(|card| self.selected == Some(card.id));
                    if let Some(card) = chosen
                        && ui
                            .add_enabled(ready && !busy, theme::primary("Pick"))
                            .on_hover_text(details.get(&card.printing, store).name.clone())
                            .clicked()
                    {
                        picked = Some(pick(card.id));
                    }
                });
                if self.booster.is_empty() {
                    ui.label("Waiting for the next pack…");
                    return;
                }
                // Our reasons beside the server's suggestions, from the picks you've shown.
                let pick_facts: Vec<crate::draft_reasons::Facts> = self
                    .picks
                    .iter()
                    .filter(|card| !self.hidden.contains(&card.id))
                    .map(|card| details.get(&card.printing, store).facts())
                    .collect();
                let count = self.booster.len();
                theme::tile_grid(
                    ui,
                    146.0,
                    10.0,
                    theme::LEAST_ACROSS,
                    count,
                    |ui, index, width| {
                        let card = &self.booster[index];
                        let size = egui::vec2(width, width * board::CARD_ASPECT);
                        let (rect, response) = ui.allocate_exact_size(
                            size,
                            if ready && !busy {
                                egui::Sense::click()
                            } else {
                                egui::Sense::hover()
                            },
                        );
                        let name = details.get(&card.printing, store).name.clone();
                        let selected = self.selected == Some(card.id);
                        board::printing_picture(
                            ui,
                            rect,
                            &name,
                            (&card.printing.set, &card.printing.number, false),
                            images,
                        );
                        if selected || response.hovered() {
                            ui.painter().rect_stroke(
                                rect,
                                rect.width() * 0.05,
                                egui::Stroke::new(
                                    if selected { 3.0_f32 } else { 1.5_f32 },
                                    theme::palette().accent,
                                ),
                                // Inside the picture, where no scrolling edge cuts it off.
                                egui::StrokeKind::Inside,
                            );
                        }
                        // The server's suggestion, as the stock grid's numbered icon.
                        let suggested: Vec<&PickSuggestion> = self
                            .suggestions
                            .iter()
                            .filter(|suggestion| suggestion.card == card.id)
                            .collect();
                        if let Some(best) = suggested.iter().map(|s| s.rank).min() {
                            suggestion_badge(ui, rect, best);
                        }
                        let reasons = crate::draft_reasons::reasons(
                            &details.get(&card.printing, store).facts(),
                            &pick_facts,
                        );
                        // The first reason on a strip along the card's foot.
                        if let Some(first) = reasons.first() {
                            reason_strip(ui, rect, first, reasons.len());
                        }
                        if response.double_clicked() {
                            picked = Some(pick(card.id));
                        } else if response.clicked() {
                            self.selected = Some(card.id);
                            // The stock grid marks the selected card for the server,
                            // which takes it if time runs out.
                            self.mark = Some(card.id);
                        }
                        response.on_hover_ui(|ui| {
                            // The server's suggestions above the card, in one tooltip.
                            for suggestion in &suggested {
                                ui.colored_label(
                                    theme::palette().accent,
                                    suggestion_hint(suggestion),
                                );
                            }
                            for reason in &reasons {
                                ui.colored_label(theme::palette().info, format!("• {reason}"));
                            }
                            details.show_card(ui, &card.printing, store, images);
                        });
                    },
                );
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(picks_width);
                self.picks_panel(ui, store, details, images);
            });
        });
        picked
    }

    /// Your picks in pick order with their costs, the coloured symbols they ask for, and the
    /// stock draft's hiding: a right-click hides a pick, which then stays in the sideboard
    /// when the deck is built.
    fn picks_panel(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        details: &mut CardDetails,
        images: &mut CardImages,
    ) {
        let shown: Vec<&DraftCard> = self
            .picks
            .iter()
            .filter(|card| !self.hidden.contains(&card.id))
            .collect();
        ui.strong(format!("Your picks · {}", shown.len()));
        let cards: Vec<crate::deck_stats::StatCard> = shown
            .iter()
            .map(|card| {
                let detail = details.get(&card.printing, store);
                let face = detail.faces.first();
                crate::deck_stats::StatCard {
                    cost: face.map(|face| face.mana_cost.clone()).unwrap_or_default(),
                    type_line: face.map(|face| face.type_line.clone()).unwrap_or_default(),
                    quantity: 1,
                }
            })
            .collect();
        let stats = crate::deck_stats::stats(&cards);
        if stats.pips.iter().any(|count| *count > 0) {
            let pips: Vec<String> = ["W", "U", "B", "R", "G"]
                .iter()
                .zip(stats.pips)
                .filter(|(_, count)| *count > 0)
                .map(|(colour, count)| format!("{{{colour}}} {count}"))
                .collect();
            crate::mana::label(ui, &pips.join("   "), |text| egui::RichText::new(text));
        }
        if !shown.is_empty() {
            let count = |number: u32, one: &str, many: &str| {
                format!("{number} {}", if number == 1 { one } else { many })
            };
            ui.weak(format!(
                "{} · {} · {}",
                count(stats.types[0], "creature", "creatures"),
                count(
                    stats.spells - stats.types[0].min(stats.spells),
                    "other spell",
                    "other spells"
                ),
                count(stats.lands, "land", "lands")
            ));
        }
        let mut toggle = None;
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("draft-picks-limited")
            .max_height(520.0)
            .show(ui, |ui| {
                for card in &shown {
                    let response = pick_row(ui, details, store, images, card, false);
                    response.context_menu(|ui| {
                        if ui.button("Hide this card").clicked() {
                            toggle = Some(card.id);
                            ui.close();
                        }
                    });
                }
                let hidden: Vec<&DraftCard> = self
                    .picks
                    .iter()
                    .filter(|card| self.hidden.contains(&card.id))
                    .collect();
                if !hidden.is_empty() {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(format!("Hidden · {}", hidden.len()))
                        .id_salt("draft-hidden-picks")
                        .show(ui, |ui| {
                            ui.weak("Hidden picks stay in your sideboard when you build.");
                            for card in hidden {
                                let response = pick_row(ui, details, store, images, card, true);
                                response.context_menu(|ui| {
                                    if ui.button("Show this card").clicked() {
                                        toggle = Some(card.id);
                                        ui.close();
                                    }
                                });
                            }
                            if ui
                                .button("Show all hidden cards")
                                .on_hover_text("F9")
                                .clicked()
                            {
                                self.hidden.clear();
                            }
                        });
                }
            });
        if let Some(card) = toggle
            && !self.hidden.remove(&card)
        {
            self.hidden.insert(card);
        }
    }
}

/// One pick: its name and cost, dimmed when hidden, with the card on hover.
fn pick_row(
    ui: &mut egui::Ui,
    details: &mut CardDetails,
    store: &Store,
    images: &mut CardImages,
    card: &DraftCard,
    hidden: bool,
) -> egui::Response {
    let detail = details.get(&card.printing, store);
    let cost = detail
        .faces
        .first()
        .map(|face| face.mana_cost.clone())
        .unwrap_or_default();
    let name = detail.name.clone();
    let muted = theme::palette().muted;
    // The row senses clicks as a whole, so a right-click anywhere on it opens its menu.
    let response = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            // The cost at the right first, then the name cut to the room left of it, in a row
            // a line high.
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !cost.is_empty() {
                        crate::mana::label(ui, &cost, |text| egui::RichText::new(text));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = egui::RichText::new(&name);
                        ui.add(
                            egui::Label::new(if hidden { text.color(muted) } else { text })
                                .truncate(),
                        );
                    });
                });
            });
        })
        .response;
    response.on_hover_ui(|ui| details.show_card(ui, &card.printing, store, images))
}

/// A pack card's first reason on a dark strip along its foot, with "+n" for the others.
fn reason_strip(ui: &egui::Ui, rect: egui::Rect, reason: &str, count: usize) {
    let text = if count > 1 {
        format!("{reason} +{}", count - 1)
    } else {
        reason.to_owned()
    };
    let strip = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 18.0), rect.max);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(strip, 0.0_f32, egui::Color32::from_black_alpha(200));
    painter.text(
        strip.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        theme::palette().text,
    );
}

/// The stock draft's hint for a suggested card.
fn suggestion_hint(suggestion: &PickSuggestion) -> String {
    let mut hint = format!("Suggested pick #{}", suggestion.rank);
    if !suggestion.source.is_empty() {
        hint.push_str(&format!(" by {}", suggestion.source));
    }
    if !suggestion.info.is_empty() {
        hint.push_str(&format!(": {}", suggestion.info));
    }
    hint
}

/// A numbered badge in the card's top right corner, clear of the name and the art's bottom
/// strip, as the stock grid marks suggestions.
fn suggestion_badge(ui: &egui::Ui, rect: egui::Rect, rank: i64) {
    let palette = theme::palette();
    let radius = (rect.width() * 0.09).max(9.0);
    let center = egui::pos2(
        rect.right() - radius - 4.0,
        rect.top() + rect.height() * 0.17,
    );
    let painter = ui.painter();
    painter.circle(
        center,
        radius,
        palette.accent,
        egui::Stroke::new(1.5_f32, egui::Color32::from_black_alpha(180)),
    );
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        rank.to_string(),
        egui::FontId::proportional(radius * 1.15),
        egui::Color32::WHITE,
    );
}

/// How the Limited editor shows the deck and the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PoolView {
    /// Card pictures in columns by mana value, as MTG Arena's Limited deck builder shows them.
    Pictures,
    /// The stock editor's lists.
    List,
}

/// What a click on a card in the picture columns does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PoolMove {
    ToPool,
    ToMain,
    RemoveAdded,
}

pub struct LimitedEditor {
    pub table: Uuid,
    view: PoolView,
    deadline: Instant,
    deck: Deck,
    original: Deck,
    sideboarding: bool,
    pub submitted: bool,
    query: String,
    basic_quantity: u16,
    last_edit: Option<Instant>,
    warned: Option<Instant>,
}

/// Names the cards of a deck XMage offered by printing alone ("[SET:NUMBER]") from the
/// catalogue, and the basic lands added outside a Limited pool from their Dominaria printings;
/// cards already named keep their names.
pub fn name_printings(deck: &mut Deck, store: &Store) {
    for zone in [Zone::Main, Zone::Sideboard] {
        for entry in &mut deck.section_mut(zone).entries {
            if !entry.name.starts_with('[') {
                continue;
            }
            if entry.set_code.eq_ignore_ascii_case("DOM")
                && let Some((name, _)) = BASICS.iter().find(|(_, number)| *number == entry.number)
            {
                entry.name = (*name).into();
            } else if let Ok(Some((name, _))) =
                store.card_by_printing(&entry.set_code, &entry.number)
            {
                entry.name = name;
            }
        }
    }
}

impl LimitedEditor {
    pub fn new(
        table: Uuid,
        deadline: Instant,
        mut deck: Deck,
        sideboarding: bool,
        store: &Store,
    ) -> Self {
        name_printings(&mut deck, store);
        let original = if sideboarding {
            deck.clone()
        } else {
            first_offer(store, table, &deck)
        };
        Self {
            table,
            view: PoolView::Pictures,
            deadline,
            original,
            deck,
            sideboarding,
            submitted: false,
            query: String::new(),
            basic_quantity: 1,
            last_edit: None,
            warned: None,
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
        details: &mut CardDetails,
        images: &mut CardImages,
    ) -> Result<Option<Request>> {
        ui.strong(if self.sideboarding {
            "Limited sideboard"
        } else {
            "Build your Limited deck"
        });
        if self.submitted {
            ui.label("Deck submitted. Waiting for the other players…");
            return Ok(None);
        }
        let editing = !busy && self.deadline > Instant::now();
        if self.deadline <= Instant::now() {
            ui.label("Time is up. Waiting for XMage to open the game.");
            return Ok(None);
        }
        // The stock deck editor warns a minute before time runs out.
        countdown(ui, self.deadline, 60, &mut self.warned);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query).hint_text("Find a card or printing"),
            );
            if ui
                .add_enabled(
                    editing && self.deck != self.original,
                    egui::Button::new("Reset deck"),
                )
                .clicked()
            {
                self.deck = self.original.clone();
                self.last_edit = Some(Instant::now());
            }
        });
        let mut added = None;
        let mut suggest = false;
        ui.horizontal_wrapped(|ui| {
            theme::together(ui, |ui| {
                ui.label("Add basic lands");
                crate::stepper::number(ui, &mut self.basic_quantity, 1..=40, |value| value);
            });
            for (name, number) in BASICS {
                if ui.add_enabled(editing, egui::Button::new(name)).clicked() {
                    added = Some(vec![Entry {
                        set_code: "DOM".into(),
                        number: number.into(),
                        name: name.into(),
                        quantity: self.basic_quantity,
                    }]);
                }
            }
            // As MTG Arena and the stock land dialog suggest them: basics up to 40 cards, by the
            // colours your spells ask for.
            if ui
                .add_enabled(editing, egui::Button::new("Suggest lands"))
                .on_hover_text("Fill the deck to 40 cards with basics in your spells' colours.")
                .clicked()
            {
                suggest = true;
            }
        });
        if suggest {
            let counts = lands::suggest(40, &land_cards(&self.deck, store)?);
            added = Some(
                BASICS
                    .iter()
                    .zip(counts)
                    .filter(|(_, count)| *count > 0)
                    .map(|((name, number), count)| Entry {
                        set_code: "DOM".into(),
                        number: (*number).into(),
                        name: (*name).into(),
                        quantity: count as u16,
                    })
                    .collect(),
            );
        }
        if let Some(lands) = added {
            for land in lands {
                self.deck.add_printing(Zone::Main, land)?;
            }
            self.last_edit = Some(Instant::now());
        }
        let query = self.query.trim().to_lowercase();
        let mut moved = None;
        let mut removed = None;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, PoolView::Pictures, "Pictures");
            ui.selectable_value(&mut self.view, PoolView::List, "List");
        });
        if self.view == PoolView::Pictures {
            // As MTG Arena lays it out: the pool on top and the deck below, each in its own
            // area of fixed height, so nothing moves under the pointer while you build.
            self.curve(ui, store, details);
            let mut chosen = None;
            let room = (ui.available_height() - 96.0).max(360.0);
            for (zone, title, share) in [
                (Zone::Sideboard, "Pool", 0.55_f32),
                (Zone::Main, "Deck", 0.45_f32),
            ] {
                ui.strong(format!("{title} · {}", self.deck.section(zone).total()));
                // Down only: the columns wrap into rows to the area's width.
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("limited-pictures", zone))
                    .auto_shrink([false, false])
                    .max_height(room * share - 24.0)
                    .show(ui, |ui| {
                        if let Some(choice) =
                            self.picture_columns(ui, zone, &query, editing, store, details, images)
                        {
                            chosen = Some(choice);
                        }
                    });
                ui.add_space(4.0);
            }
            match chosen {
                Some((zone, index, PoolMove::ToPool | PoolMove::ToMain)) => {
                    moved = Some((zone, index));
                }
                Some((_, index, PoolMove::RemoveAdded)) => removed = Some(index),
                None => {}
            }
        } else {
            self.curve(ui, store, details);
            self.lists(
                ui,
                &query,
                editing,
                store,
                details,
                images,
                &mut moved,
                &mut removed,
            );
        }
        if let Some((zone, index)) = moved {
            self.deck.move_copy(zone, index)?;
            self.last_edit = Some(Instant::now());
        }
        if let Some(index) = removed {
            let section = self.deck.section_mut(Zone::Main);
            let quantity = section
                .entries
                .get(index)
                .context("basic land is no longer in the deck")?
                .quantity;
            section.set_quantity(index, quantity.saturating_sub(1));
            self.last_edit = Some(Instant::now());
        }
        let main = self.deck.section(Zone::Main).total();
        ui.weak(format!("{main} main-deck cards · 40 minimum"));
        if ui
            .add_enabled(editing && main >= 40, egui::Button::new("Submit deck"))
            .clicked()
        {
            validate_limited_pool(&self.original, &self.deck)?;
            self.last_edit = None;
            return Ok(Some(Request::SubmitLimitedDeck {
                table: self.table,
                deck: self.deck.clone(),
                pool: self.original.clone(),
            }));
        }
        if let Some(last) = self.last_edit {
            let delay = Duration::from_millis(450).saturating_sub(last.elapsed());
            if editing && delay.is_zero() {
                validate_limited_pool(&self.original, &self.deck)?;
                self.last_edit = None;
                return Ok(Some(Request::SaveLimitedDeck {
                    table: self.table,
                    deck: self.deck.clone(),
                    pool: self.original.clone(),
                }));
            }
            ui.ctx()
                .request_repaint_after(delay.max(Duration::from_millis(50)));
        }
        Ok(None)
    }

    /// How many copies of a printing the pool supplied, how many are in the sideboard now,
    /// and so whether a copy may leave the main deck and whether some were added (basics).
    fn copies(&self, set: &str, number: &str, in_main: u16) -> (bool, bool) {
        let supplied = self.original.count_printing(Zone::Main, set, number)
            + self.original.count_printing(Zone::Sideboard, set, number);
        let sideboard = self.deck.count_printing(Zone::Sideboard, set, number);
        let can_leave = sideboard < supplied;
        let extra = u64::from(in_main) + sideboard > supplied;
        (can_leave, extra)
    }

    /// The main deck's curve, types and colours.
    fn curve(&self, ui: &mut egui::Ui, store: &Store, details: &mut CardDetails) {
        deck_curve(ui, "limited-curve", &self.deck, store, details);
    }

    /// One section as card pictures in columns by mana value. A click moves a copy to the
    /// other section, as in MTG Arena, or takes back an added basic land.
    #[allow(clippy::too_many_arguments)]
    fn picture_columns(
        &self,
        ui: &mut egui::Ui,
        zone: Zone,
        query: &str,
        editing: bool,
        store: &Store,
        details: &mut CardDetails,
        images: &mut CardImages,
    ) -> Option<(Zone, usize, PoolMove)> {
        let action = |entry: &Entry| {
            let (can_leave, extra) = self.copies(&entry.set_code, &entry.number, entry.quantity);
            match zone {
                Zone::Sideboard => Some((PoolMove::ToMain, "Click to put a copy in your deck.")),
                _ if can_leave => Some((PoolMove::ToPool, "Click to put a copy back in the pool.")),
                _ if extra => Some((PoolMove::RemoveAdded, "Click to take out an added copy.")),
                _ => None,
            }
        };
        picture_columns(
            ui,
            ("limited-card", zone),
            &self.deck.section(zone).entries,
            query,
            editing,
            action,
            store,
            details,
            images,
        )
        .map(|(index, action)| (zone, index, action))
    }

    /// The stock editor's two lists, with a button on each row.
    #[allow(clippy::too_many_arguments)]
    fn lists(
        &self,
        ui: &mut egui::Ui,
        query: &str,
        editing: bool,
        store: &Store,
        details: &mut CardDetails,
        images: &mut CardImages,
        moved: &mut Option<(Zone, usize)>,
        removed: &mut Option<usize>,
    ) {
        let height = (ui.available_height() - 96.0).max(240.0);
        ui.columns(2, |columns| {
            for (column, (zone, title, action)) in columns.iter_mut().zip([
                (Zone::Main, "Main deck", "To pool"),
                (Zone::Sideboard, "Pool / sideboard", "To main"),
            ]) {
                let section = self.deck.section(zone);
                column.strong(format!("{title} · {}", section.total()));
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("limited-editor", zone))
                    .auto_shrink([false, false])
                    .max_height(height)
                    .show(column, |ui| {
                        for (index, entry) in section.entries.iter().enumerate() {
                            let printing = PrintingRef {
                                set: entry.set_code.clone(),
                                number: entry.number.clone(),
                            };
                            if !entry.name.to_lowercase().contains(query)
                                && !printing.label().to_lowercase().contains(query)
                            {
                                continue;
                            }
                            let supplied = self.original.count_printing(
                                Zone::Main,
                                &printing.set,
                                &printing.number,
                            ) + self.original.count_printing(
                                Zone::Sideboard,
                                &printing.set,
                                &printing.number,
                            );
                            let sideboard = self.deck.count_printing(
                                Zone::Sideboard,
                                &printing.set,
                                &printing.number,
                            );
                            let extra = zone == Zone::Main
                                && u64::from(entry.quantity) + sideboard > supplied;
                            let can_move = zone == Zone::Sideboard || sideboard < supplied;
                            ui.push_id(index, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(format!("{} × {}", entry.quantity, entry.name))
                                        .on_hover_ui(|ui| {
                                            details.show_card(ui, &printing, store, images);
                                        });
                                    if ui
                                        .add_enabled(editing && can_move, egui::Button::new(action))
                                        .clicked()
                                    {
                                        *moved = Some((zone, index));
                                    }
                                    if extra
                                        && ui
                                            .add_enabled(editing, egui::Button::new("Remove added"))
                                            .clicked()
                                    {
                                        *removed = Some(index);
                                    }
                                });
                            });
                        }
                    });
            }
        });
    }
}

/// The setting holding the pool XMage first offered for the Limited event being built.
const FIRST_OFFER: &str = "limited-pool";

#[derive(serde::Serialize, serde::Deserialize)]
struct FirstOffer {
    table: String,
    deck: Deck,
}

/// The pool as XMage first offered it for this table. After a client restart XMage sends the
/// deck as last saved, with any basics added; the first offer, kept on this device, still
/// tells pool cards from added ones. A failed save only loses that distinction.
fn first_offer(store: &Store, table: Uuid, deck: &Deck) -> Deck {
    let table = table.to_string();
    if let Ok(Some(saved)) = store.setting::<FirstOffer>(FIRST_OFFER)
        && saved.table == table
    {
        return saved.deck;
    }
    let _ = store.save_setting(
        FIRST_OFFER,
        &FirstOffer {
            table,
            deck: deck.clone(),
        },
    );
    deck.clone()
}

/// A deck's main-deck curve, colours and card types, as the deck editor and MTG Arena show
/// them. It shows for an empty deck too, so what is below keeps its place.
pub(crate) fn deck_curve(
    ui: &mut egui::Ui,
    salt: &str,
    deck: &Deck,
    store: &Store,
    details: &mut CardDetails,
) {
    let cards: Vec<crate::deck_stats::StatCard> = deck
        .section(Zone::Main)
        .entries
        .iter()
        .map(|entry| {
            let (cost, type_line) = cost_and_type(details, store, entry);
            crate::deck_stats::StatCard {
                cost,
                type_line,
                quantity: u32::from(entry.quantity),
            }
        })
        .collect();
    let stats = crate::deck_stats::stats(&cards);
    egui::CollapsingHeader::new("Mana curve")
        .id_salt(salt)
        .default_open(true)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                crate::deck_editor::curve_chart(ui, &stats);
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    let pips: Vec<String> = ['W', 'U', 'B', 'R', 'G']
                        .iter()
                        .zip(stats.pips)
                        .filter(|(_, count)| *count > 0)
                        .map(|(colour, count)| format!("{{{colour}}} {count}"))
                        .collect();
                    if !pips.is_empty() {
                        crate::mana::label(ui, &pips.join("   "), |text| egui::RichText::new(text));
                    }
                    ui.weak(format!(
                        "{} creatures · {} spells · {} lands · average {:.2}",
                        stats.types[0], stats.spells, stats.lands, stats.average
                    ));
                });
            });
        });
}

/// Deck entries as card pictures in columns by mana value, lands last, as MTG Arena's deck
/// builder shows them. `action` gives what a click on an entry does, with its hint, or none;
/// the chosen entry's index and action come back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn picture_columns<T: Copy>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    entries: &[Entry],
    query: &str,
    editing: bool,
    action: impl Fn(&Entry) -> Option<(T, &'static str)>,
    store: &Store,
    details: &mut CardDetails,
    images: &mut CardImages,
) -> Option<(usize, T)> {
    const WIDTH: f32 = 112.0;
    const STRIP: f32 = 28.0;
    let steps = crate::deck_stats::CURVE_STEPS;
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); steps + 1];
    for (index, entry) in entries.iter().enumerate() {
        let printing = PrintingRef {
            set: entry.set_code.clone(),
            number: entry.number.clone(),
        };
        if !entry.name.to_lowercase().contains(query)
            && !printing.label().to_lowercase().contains(query)
        {
            continue;
        }
        let (cost, type_line) = cost_and_type(details, store, entry);
        let column = if type_line.split_whitespace().any(|word| word == "Land") {
            steps
        } else {
            (crate::deck_stats::mana_value(&cost) as usize).min(steps - 1)
        };
        columns[column].push(index);
    }
    if columns.iter().all(Vec::is_empty) {
        ui.weak(if entries.is_empty() {
            "Empty."
        } else {
            "No cards match the search."
        });
        return None;
    }
    let mut chosen = None;
    // The columns in rows, as many to a row as the width takes and at least four.
    let shown: Vec<usize> = (0..columns.len())
        .filter(|column| !columns[*column].is_empty())
        .collect();
    theme::tile_grid(
        ui,
        WIDTH,
        6.0,
        theme::LEAST_ACROSS,
        shown.len(),
        |ui, place, width| {
            let column = shown[place];
            let indices = &columns[column];
            let height = width * board::CARD_ASPECT;
            // The names' strip narrows with the card, never under its count.
            let strip = (STRIP * width / WIDTH).max(crate::deck_editor::BADGE_ROOM);
            let count: u32 = indices
                .iter()
                .map(|index| u32::from(entries[*index].quantity))
                .sum();
            let title = match column {
                column if column == steps => format!("Lands · {count}"),
                column if column == steps - 1 => format!("{column}+ · {count}"),
                value => format!("{value} · {count}"),
            };
            ui.label(egui::RichText::new(title).small().strong());
            let stack = egui::vec2(width, strip * (indices.len() - 1) as f32 + height);
            let (area, _) = ui.allocate_exact_size(stack, egui::Sense::hover());
            let mut hovered = None;
            let mut rects = Vec::new();
            // Cards overlap, so the pointer can be over several: only the topmost one under
            // it (the last in the column there) shows its picture and text.
            let pointer = ui.input(|input| input.pointer.hover_pos());
            let under = pointer.and_then(|at| {
                (0..indices.len()).rev().find(|row| {
                    egui::Rect::from_min_size(
                        area.min + egui::vec2(0.0, strip * *row as f32),
                        egui::vec2(width, height),
                    )
                    .contains(at)
                })
            });
            for (row, index) in indices.iter().enumerate() {
                let entry = &entries[*index];
                let rect = egui::Rect::from_min_size(
                    area.min + egui::vec2(0.0, strip * row as f32),
                    egui::vec2(width, height),
                );
                let choice = action(entry);
                let response = ui.interact(
                    rect,
                    ui.id().with((salt, *index)),
                    if editing && choice.is_some() {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                let topmost = Some(row) == under;
                if response.hovered() && topmost {
                    hovered = Some(rects.len());
                }
                let printing = PrintingRef {
                    set: entry.set_code.clone(),
                    number: entry.number.clone(),
                };
                let response = if topmost {
                    response.on_hover_ui(|ui| {
                        if let Some((_, hint)) = choice {
                            ui.colored_label(theme::palette().accent, hint);
                        }
                        details.show_card(ui, &printing, store, images);
                    })
                } else {
                    response
                };
                if response.clicked()
                    && topmost
                    && let Some((choice, _)) = choice
                {
                    chosen = Some((*index, choice));
                }
                rects.push((rect, *index));
            }
            // The hovered card draws last, whole, over the cards below it.
            let order = (0..rects.len())
                .filter(|row| Some(*row) != hovered)
                .chain(hovered);
            for row in order {
                let (rect, index) = rects[row];
                crate::deck_editor::deck_card(ui, rect, &entries[index], images);
            }
        },
    );
    chosen
}

/// An entry's cost (both halves of a split card) and front type line, from the catalogue.
fn cost_and_type(details: &mut CardDetails, store: &Store, entry: &Entry) -> (String, String) {
    let printing = PrintingRef {
        set: entry.set_code.clone(),
        number: entry.number.clone(),
    };
    let detail = details.get(&printing, store);
    let cost = if entry.name.contains(" // ") {
        detail
            .faces
            .iter()
            .map(|face| face.mana_cost.as_str())
            .collect::<Vec<_>>()
            .join(" // ")
    } else {
        detail
            .faces
            .first()
            .map(|face| face.mana_cost.clone())
            .unwrap_or_default()
    };
    let type_line = detail
        .faces
        .first()
        .map(|face| face.type_line.clone())
        .unwrap_or_default();
    (cost, type_line)
}

/// The time left, with the stock countdown sound once `warn_at` seconds remain.
fn countdown(ui: &mut egui::Ui, deadline: Instant, warn_at: u64, warned: &mut Option<Instant>) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    if seconds > 0 && seconds <= warn_at && *warned != Some(deadline) {
        *warned = Some(deadline);
        crate::sounds::play(crate::sounds::Sound::Countdown);
    }
    ui.label(format!("{}:{:02} remaining", seconds / 60, seconds % 60));
    ui.ctx().request_repaint_after(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_keeps_the_pool_first_offered() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let table = Uuid::from_u128(5);
        let pool = Deck::parse("NAME:Pool\nSB: 1 [DOM:143] Siege-Gang Commander\n", "pool")?;
        assert_eq!(first_offer(&store, table, &pool), pool);
        // XMage sends the deck as last saved, with the basics added before the restart.
        let saved = Deck::parse(
            "NAME:Pool\n14 [DOM:262] Mountain\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "pool",
        )?;
        assert_eq!(first_offer(&store, table, &saved), pool);
        // A new event starts again from what XMage offers.
        assert_eq!(first_offer(&store, Uuid::from_u128(6), &saved), saved);
        Ok(())
    }
}
