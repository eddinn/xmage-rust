use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use eframe::egui;
use uuid::Uuid;

use crate::catalogue::{Face, Store};
use crate::deck::{Deck, Entry, Zone};
use crate::lobby_session::Request;
use crate::tournament::{
    BASICS, DraftCard, DraftProgress, DraftStart, PrintingRef, TournamentStart, TournamentView,
    validate_limited_pool,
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

    pub fn in_activity(&self) -> bool {
        self.draft.is_some() || self.limited.is_some()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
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
            let watching = self.start.player.is_none() || self.result.is_some();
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
                egui::Modal::new(egui::Id::new("withdraw-tournament")).show(ui.ctx(), |ui| {
                    ui.heading("Withdraw from tournament?");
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
            let request = editor.show(ui, blocked, store, &mut self.cards)?;
            return Ok(show_result.or(request));
        }
        if let Some(draft) = &mut self.draft {
            let request = draft.show(ui, blocked, store, &mut self.cards);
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
        egui::Grid::new("tournament-standings")
            .striped(true)
            .show(standings, |ui| {
                for column in ["Player", "Points", "Record"] {
                    ui.strong(column);
                }
                ui.end_row();
                for player in &view.players {
                    ui.label(&player.name).on_hover_text(&player.state);
                    ui.label(player.points.to_string());
                    ui.label(&player.record);
                    ui.end_row();
                }
            });
        rounds.strong("Round pairings");
        if view.pairings.is_empty() {
            rounds.weak("XMage will publish pairings once the round begins.");
        }
        for pairing in &view.pairings {
            rounds.horizontal_wrapped(|ui| {
                ui.strong(format!("Round {}", pairing.round));
                ui.label(&pairing.players);
                ui.weak(&pairing.state);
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
struct CardDetails(HashMap<PrintingRef, Detail>);

struct Detail {
    name: String,
    faces: Vec<Face>,
}

impl CardDetails {
    fn get<'a>(&'a mut self, printing: &PrintingRef, store: &Store) -> &'a Detail {
        self.0.entry(printing.clone()).or_insert_with(|| {
            let (name, faces) = store
                .card_by_printing(&printing.set, &printing.number)
                .ok()
                .flatten()
                .unwrap_or_else(|| (printing.label(), Vec::new()));
            Detail { name, faces }
        })
    }

    fn show(&mut self, ui: &mut egui::Ui, printing: &PrintingRef, store: &Store) {
        let detail = self.get(printing, store);
        ui.strong(&detail.name);
        ui.weak(printing.label());
        for face in &detail.faces {
            if detail.faces.len() > 1 {
                ui.strong(&face.name);
            }
            ui.label(format!("{}  {}", face.type_line, face.mana_cost));
            if !face.stats.is_empty() {
                ui.weak(&face.stats);
            }
            ui.label(&face.rules);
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
}

impl DraftScreen {
    pub fn new(start: DraftStart) -> Self {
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
        }
    }

    pub fn update(&mut self, progress: DraftProgress, deadline: Option<Instant>) {
        if self.start.id != progress.id {
            return;
        }
        self.sets = progress.sets;
        self.players = progress.players;
        if let Some(pick) = progress.pick {
            if progress.position < self.position {
                return;
            }
            self.picks = pick.picks;
            if pick.picking && !pick.booster.is_empty() {
                self.position = progress.position;
                self.booster = pick.booster;
                self.deadline = deadline;
                self.selected = None;
            }
        }
    }

    pub fn picked(&mut self, position: (i64, i64), picks: Option<Vec<DraftCard>>) {
        if self.position != position {
            return;
        }
        self.selected = None;
        self.booster.clear();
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
    ) -> Option<Request> {
        let ready =
            !self.booster.is_empty() && self.deadline.is_none_or(|time| time > Instant::now());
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
        ui.columns(2, |columns| {
            let [booster, picked_cards] = columns else {
                return;
            };
            booster.strong(format!("Booster · {} cards", self.booster.len()));
            if self.booster.is_empty() {
                booster.label("Waiting for the next booster…");
            }
            egui::ScrollArea::vertical()
                .id_salt("draft-booster-limited")
                .max_height(320.0)
                .show(booster, |ui| {
                    for card in &self.booster {
                        let label = details.get(&card.printing, store).name.clone();
                        ui.push_id(card.id, |ui| {
                            let response = ui.add_enabled(
                                ready && !busy,
                                egui::Button::selectable(self.selected == Some(card.id), label),
                            );
                            if response.double_clicked() {
                                picked = Some(Request::PickDraft {
                                    draft: self.start.id,
                                    position: self.position,
                                    card: card.id,
                                });
                            } else if response.clicked() {
                                self.selected = Some(card.id);
                            }
                            response.on_hover_ui(|ui| details.show(ui, &card.printing, store));
                        });
                    }
                });
            if let Some(card) = self
                .booster
                .iter()
                .find(|card| self.selected == Some(card.id))
            {
                if booster
                    .add_enabled(ready && !busy, egui::Button::new("Pick selected card"))
                    .clicked()
                {
                    picked = Some(Request::PickDraft {
                        draft: self.start.id,
                        position: self.position,
                        card: card.id,
                    });
                }
                booster.separator();
                details.show(booster, &card.printing, store);
            }
            picked_cards.strong(format!("Your picks · {}", self.picks.len()));
            egui::ScrollArea::vertical()
                .id_salt("draft-picks-limited")
                .max_height(360.0)
                .show(picked_cards, |ui| {
                    for card in &self.picks {
                        let label = &details.get(&card.printing, store).name;
                        ui.label(label)
                            .on_hover_ui(|ui| details.show(ui, &card.printing, store));
                    }
                });
        });
        picked
    }
}

pub struct LimitedEditor {
    pub table: Uuid,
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

impl LimitedEditor {
    pub fn new(
        table: Uuid,
        deadline: Instant,
        mut deck: Deck,
        sideboarding: bool,
        store: &Store,
    ) -> Self {
        for zone in [Zone::Main, Zone::Sideboard] {
            for entry in &mut deck.section_mut(zone).entries {
                if entry.set_code.eq_ignore_ascii_case("DOM")
                    && let Some((name, _)) =
                        BASICS.iter().find(|(_, number)| *number == entry.number)
                {
                    entry.name = (*name).into();
                } else if let Ok(Some((name, _))) =
                    store.card_by_printing(&entry.set_code, &entry.number)
                {
                    entry.name = name;
                }
            }
        }
        Self {
            table,
            deadline,
            original: deck.clone(),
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
        ui.horizontal_wrapped(|ui| {
            ui.label("Add basic lands");
            ui.add(egui::DragValue::new(&mut self.basic_quantity).range(1..=40));
            for (name, number) in BASICS {
                if ui.add_enabled(editing, egui::Button::new(name)).clicked() {
                    added = Some(Entry {
                        set_code: "DOM".into(),
                        number: number.into(),
                        name: name.into(),
                        quantity: self.basic_quantity,
                    });
                }
            }
        });
        if let Some(land) = added {
            self.deck.add_printing(Zone::Main, land)?;
            self.last_edit = Some(Instant::now());
        }
        let query = self.query.trim().to_lowercase();
        let mut moved = None;
        let mut removed = None;
        ui.columns(2, |columns| {
            for (column, (zone, title, action)) in columns.iter_mut().zip([
                (Zone::Main, "Main deck", "To pool"),
                (Zone::Sideboard, "Pool / sideboard", "To main"),
            ]) {
                let section = self.deck.section(zone);
                column.strong(format!("{title} · {}", section.total()));
                egui::ScrollArea::vertical()
                    .id_salt(("limited-editor", zone))
                    .max_height(360.0)
                    .show(column, |ui| {
                        for (index, entry) in section.entries.iter().enumerate() {
                            let printing = PrintingRef {
                                set: entry.set_code.clone(),
                                number: entry.number.clone(),
                            };
                            if !entry.name.to_lowercase().contains(&query)
                                && !printing.label().to_lowercase().contains(&query)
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
                                        .on_hover_ui(|ui| details.show(ui, &printing, store));
                                    if ui
                                        .add_enabled(editing && can_move, egui::Button::new(action))
                                        .clicked()
                                    {
                                        moved = Some((zone, index));
                                    }
                                    if extra
                                        && ui
                                            .add_enabled(editing, egui::Button::new("Remove added"))
                                            .clicked()
                                    {
                                        removed = Some(index);
                                    }
                                });
                            });
                        }
                    });
            }
        });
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
                }));
            }
            ui.ctx()
                .request_repaint_after(delay.max(Duration::from_millis(50)));
        }
        Ok(None)
    }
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
