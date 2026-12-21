use crate::theme::CardPopup;
use crate::theme::ShowScroll;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use eframe::egui;
use uuid::Uuid;

use crate::board;
use crate::card_images::CardImages;
use crate::card_sort::PileSort;
use crate::catalogue::{Face, Store};
use crate::deck::{Deck, Entry, Zone};
use crate::deck_editor::land_cards;
use crate::deck_grid::{DeckGrids, GridAction, Outcome};
use crate::draft_log::DraftLog;
use crate::lands;
use crate::lobby_session::{LimitedRecovery, Request};
use crate::theme;
use crate::tournament::{
    BASICS, DraftCard, DraftProgress, DraftStart, PickSuggestion, PrintingRef, TournamentStart,
    TournamentView, validate_limited_pool,
};

pub struct TournamentScreen {
    pub start: TournamentStart,
    pub chat: crate::lobby_ui::RoomChat,
    pub view: Option<TournamentView>,
    pub draft: Option<DraftScreen>,
    pub limited: Option<LimitedEditor>,
    pub result: Option<String>,
    /// Match history identifies completed tables before the standings arrive.
    pub from_history: bool,
    pub confirm_quit: bool,
    /// Close window was clicked: back to the lobby while the tournament goes on.
    pub close_window: bool,
    cards: CardDetails,
}

impl TournamentScreen {
    pub fn new(start: TournamentStart) -> Self {
        Self {
            start,
            chat: Default::default(),
            view: None,
            draft: None,
            limited: None,
            result: None,
            from_history: false,
            confirm_quit: false,
            close_window: false,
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

    /// A player can get a result before the event ends. Reopened standings
    /// only carry the server's final state, with no separate result callback.
    pub fn finished(&self, guest: &str) -> bool {
        self.from_history
            || self.result.is_some()
            || self.view.as_ref().is_some_and(|view| {
                view.finished()
                    || (self.start.player.is_some()
                        && view
                            .players
                            .iter()
                            .any(|p| p.quit && p.name.eq_ignore_ascii_case(guest)))
            })
    }

    pub fn in_activity(&self) -> bool {
        self.draft.is_some() || self.limited.is_some()
    }

    /// The page on screen, each with its own scroll offset: stock opens the draft, the deck
    /// building and the standings as separate panels, each at its top.
    pub fn page(&self) -> &'static str {
        if self.draft.is_some() {
            "tournament-draft"
        } else if self.limited.is_some() {
            "tournament-deck"
        } else {
            "tournament-screen"
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
        images: &mut CardImages,
        can_watch_pairing: bool,
        guest: &str,
    ) -> Result<Option<Request>> {
        let watching = self.start.player.is_none() || self.finished(guest);
        if watching {
            self.confirm_quit = false;
        }
        let mut show_result = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(self.title());
            if !self.in_activity()
                && ui
                    .add_enabled(!busy, egui::Button::new("Refresh standings"))
                    .clicked()
            {
                show_result = Some(Request::RefreshTournament(self.start.id));
            }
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
                    show_result = Some(Request::CloseTournament(self.start.id));
                } else {
                    self.confirm_quit = true;
                }
            }
            // The stock Close Window, on the standings only: the screen goes, you stay in the
            // tournament. Stock's draft and deck building are panes of their own that stay, so
            // their running clocks stay in sight here too.
            if !watching
                && !self.in_activity()
                && ui
                    .button("Close window")
                    .on_hover_text(
                        "Back to the lobby; the tournament goes on. Its tab above brings it \
                         back, and deck building or a game opens it again.",
                    )
                    .clicked()
            {
                self.close_window = true;
            }
        });
        if self.confirm_quit {
            let mut cancel = false;
            let dialog =
                crate::theme::modal(ui.ctx(), egui::Id::new("withdraw-tournament"), |ui| {
                    crate::theme::dialog_heading(ui, "Withdraw from tournament?");
                    ui.label(if self.draft.is_some() {
                        // The stock draft screen's question.
                        "Are you sure you want to quit the draft tournament?"
                    } else {
                        "XMage will remove you from the event and any current pairing."
                    });
                    ui.horizontal(|ui| {
                        cancel = ui.button("Keep playing").clicked();
                        if ui.button("Withdraw").clicked() {
                            show_result = Some(Request::QuitTournament(self.start.id));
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
    // The stock Type, State, Start time and End time fields.
    ui.weak(&view.mode);
    ui.label(view.state_line(Instant::now()));
    if view.step_elapsed.is_some()
        && matches!(view.state.as_str(), "Constructing" | "Dueling" | "Drafting")
    {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
    let when = |at: Option<i64>| at.and_then(crate::clock::local_date_time);
    let start = when(view.start).unwrap_or_else(|| "–".into());
    ui.weak(match when(view.end) {
        Some(end) => format!("Started {start} · Ended {end}"),
        None => format!("Started {start}"),
    });
    let mut watch = None;
    ui.columns(2, |columns| {
        let [standings, rounds] = columns else { return };
        standings.strong("Standings");
        // A player a row, the name cut to the column with the whole name on hover, and the
        // stock State, Points, Results and History columns below it, wrapping to the
        // column's width.
        for player in &view.players {
            standings.horizontal(|ui| {
                crate::flags::show(ui, &player.flag);
                ui.add(egui::Label::new(&player.name).truncate())
                    .on_hover_text(&player.name);
            });
            standings.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(player.summary())
                        .small()
                        .color(crate::theme::palette().muted),
                );
                // The stock History column.
                if !player.history.is_empty() {
                    ui.label(
                        egui::RichText::new(&player.history)
                            .small()
                            .color(crate::theme::palette().muted),
                    );
                }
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
                    watch = Some(Request::WatchPairing(view.id, table));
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
    /// The card's colours and colour identity, as WUBRG letters.
    colours: String,
    identity: String,
}

impl Detail {
    /// What the stock sorts read of the card.
    fn sort_facts(&self) -> crate::card_sort::SortFacts {
        crate::card_sort::SortFacts::from_faces(
            &self.name,
            &self.faces,
            self.rarity.clone(),
            Some(self.colours.clone()),
            Some(self.identity.clone()),
        )
    }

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
        self.get_named(printing, store, None)
    }

    fn get_named<'a>(
        &'a mut self,
        printing: &PrintingRef,
        store: &Store,
        name: Option<&str>,
    ) -> &'a Detail {
        self.0.entry(printing.clone()).or_insert_with(|| {
            let (name, faces) = match name {
                Some(name) => store.deck_printing(&printing.set, &printing.number, name),
                None => store
                    .card_by_printing(&printing.set, &printing.number)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| (printing.label(), Vec::new())),
            };
            let rarity = store
                .rarity_of(&printing.set, &printing.number)
                .ok()
                .flatten()
                .unwrap_or_default();
            let colours = store
                .colours_of(&printing.set, &printing.number)
                .ok()
                .flatten()
                .unwrap_or_default();
            let identity = store
                .card_rules(&name)
                .ok()
                .flatten()
                .map(|rules| rules.identity)
                .unwrap_or_else(|| colours.clone());
            Detail {
                name,
                faces,
                rarity,
                colours,
                identity,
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
        let detail = self.get(printing, store);
        let name = detail.name.clone();
        // A split card lies on its side, as the stock client's enlarged view turns it.
        let sideways = detail.faces.first().is_some_and(|face| face.sideways);
        ui.horizontal_top(|ui| {
            let popup = crate::sizes::factor(crate::sizes::Area::Popup);
            let width = 220.0 * popup;
            let size = if sideways {
                egui::vec2(width * board::CARD_ASPECT, width)
            } else {
                egui::vec2(width, width * board::CARD_ASPECT)
            };
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            board::printing_picture_turned(
                ui,
                rect,
                &name,
                (&printing.set, &printing.number, false),
                images,
                sideways,
            );
            ui.vertical(|ui| {
                ui.set_max_width(260.0 * popup);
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
    pub start: DraftStart,
    position: (i64, i64),
    /// The stock Pack 1-3 lines.
    packs: Vec<String>,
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
    /// Until when a double-click only marks a card, as the stock draft's guard against a
    /// double-click meant for the pack before (DraftPanel PROTECTION_CLICKS_TIMEOUT_MS).
    protected_until: Option<Instant>,
    /// A test-mode server, where stock shortens the guard to 100 ms.
    test_mode: bool,
    /// A new pack came to pick from, for the stock "Pick the next card." blink.
    pick_due: bool,
    /// The pack area is empty (stock DraftGrid's `emptyGrid`): at first, and after your pick.
    /// The next pack then comes without the select sound, which your pick already played.
    pack_emptied: bool,
    /// How the picks show (the stock draft's list or card view, sort and piles), read from
    /// the settings when the screen first shows.
    picks_view: Option<PicksView>,
}

/// How the draft picks show, as the stock picks list's view buttons, Sort by and Piles do it;
/// saved as the stock client saves its draft view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PicksView {
    pictures: bool,
    sort: PileSort,
    piles: bool,
}

impl Default for PicksView {
    fn default() -> Self {
        Self {
            pictures: false,
            sort: PileSort::Unsorted,
            piles: false,
        }
    }
}

/// The setting key of the picks view.
const PICKS_VIEW: &str = "draft-picks-view";

/// How long the stock draft keeps a new pack's double-clicks from picking.
pub const PICK_PROTECTION: Duration = Duration::from_millis(1500);
/// The same on a test-mode server.
pub const PICK_PROTECTION_TEST: Duration = Duration::from_millis(100);

impl DraftScreen {
    pub fn new(start: DraftStart, log: Option<DraftLog>) -> Self {
        Self {
            start,
            position: (0, 0),
            packs: Vec::new(),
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
            protected_until: None,
            test_mode: false,
            pick_due: false,
            pack_emptied: true,
            picks_view: None,
        }
    }

    /// Shortens the pick guard on a test-mode server, as stock does.
    /// Whether a new pack came to pick from since last asked.
    pub fn take_pick_due(&mut self) -> bool {
        std::mem::take(&mut self.pick_due)
    }

    pub fn set_test_mode(&mut self, on: bool) {
        self.test_mode = on;
    }

    /// Whether a double-click picks now: stock lets it once the new pack's guard ran out.
    fn may_pick(&self, now: Instant) -> bool {
        self.protected_until.is_none_or(|until| now >= until)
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
        self.packs = progress.packs;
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
                if progress.position != self.position {
                    self.pick_due = true;
                    if self.pack_sound() {
                        crate::sounds::play(crate::sounds::Sound::DraftSelect);
                    }
                    // A new pack starts the guard once, as stock restarts its timer for a new
                    // pick number only.
                    self.protected_until = Some(
                        Instant::now()
                            + if self.test_mode {
                                PICK_PROTECTION_TEST
                            } else {
                                PICK_PROTECTION
                            },
                    );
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

    /// Whether a new pack plays the select sound, as stock DraftGrid.loadBooster does: only a
    /// pack that replaces one still shown (the server picked when time ran out); not the
    /// first pack, nor one after your own pick, which played it.
    fn pack_sound(&mut self) -> bool {
        !std::mem::take(&mut self.pack_emptied)
    }

    pub fn picked(&mut self, position: (i64, i64), picks: Option<Vec<DraftCard>>) {
        if self.position != position {
            return;
        }
        self.selected = None;
        self.booster.clear();
        self.pack_emptied = true;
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
        // The seats beside the packs where there is room for both, below them otherwise.
        const SEATS_WIDTH: f32 = 290.0;
        let beside = ui.available_width() >= 2.0 * SEATS_WIDTH + 40.0;
        let packs_width = if beside {
            ui.available_width() - SEATS_WIDTH - 2.0 * ui.spacing().item_spacing.x - 12.0
        } else {
            ui.available_width()
        };
        let header = |ui: &mut egui::Ui| {
            ui.vertical(|ui| {
                ui.set_width(packs_width);
                ui.horizontal_wrapped(|ui| {
                    if self.position.0 > 0 {
                        ui.strong(format!(
                            "Pack {} · Pick {}",
                            self.position.0, self.position.1
                        ));
                        // The stock draft's card number.
                        ui.weak(format!("Card #{}", self.position.1));
                    }
                    if let Some(deadline) = self.deadline {
                        // The stock draft warns six seconds before a pick is made for you,
                        // and colours its clock orange then red as time runs out.
                        countdown(ui, deadline, 6, &mut self.warned, true);
                    }
                });
                // The stock Pack 1-3 lines, each ticked once its pack is done.
                for (index, pack) in self.packs.iter().enumerate() {
                    let done = self.position.0 > index as i64 + 1;
                    ui.horizontal(|ui| {
                        ui.label(if done { "☑" } else { "☐" });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("Pack {}: {pack}", index + 1)).small(),
                            )
                            .truncate(),
                        )
                        .on_hover_text(pack);
                    });
                }
            });
            if !self.players.is_empty() {
                // Space, not a separator: a separator in a row reaches the window's foot.
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_max_width(SEATS_WIDTH);
                    seat_table(ui, &self.players, self.position.0);
                });
            }
        };
        if beside {
            ui.horizontal_top(header);
        } else {
            ui.vertical(header);
        }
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
                    ui.strong(format!(
                        "Pack · {}",
                        crate::theme::counted(self.booster.len() as u64, "card", "cards")
                    ));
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
                    146.0 * crate::sizes::factor(crate::sizes::Area::EditorCards),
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
                        let now = Instant::now();
                        if response.double_clicked() && self.may_pick(now) {
                            picked = Some(pick(card.id));
                        } else if response.clicked() || response.double_clicked() {
                            // Within the new pack's guard a double-click only marks the
                            // card, as a single click does (stock DraftGrid).
                            self.selected = Some(card.id);
                            // The stock grid marks the selected card for the server,
                            // which takes it if time runs out.
                            self.mark = Some(card.id);
                        }
                        response.card_popup(|ui| {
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
        // The stock picks list's view buttons, Sort by and Piles; the last choice is kept.
        let mut view = *self.picks_view.get_or_insert_with(|| {
            store
                .setting::<PicksView>(PICKS_VIEW)
                .ok()
                .flatten()
                .unwrap_or_default()
        });
        let before = view;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut view.pictures, false, "List")
                .on_hover_text("Your picks as a list, in pick order");
            ui.selectable_value(&mut view.pictures, true, "Cards")
                .on_hover_text("Your picks as card pictures");
        });
        ui.horizontal(|ui| {
            ui.add_enabled_ui(view.pictures, |ui| {
                crate::combo_box::ComboBox::from_id_salt("draft-picks-sort")
                    .width((ui.available_width() - 80.0).clamp(80.0, 130.0))
                    .truncate()
                    .selected_text(view.sort.label())
                    .show_ui(ui, |ui| {
                        for sort in PileSort::ALL {
                            ui.selectable_value(&mut view.sort, sort, sort.label());
                        }
                    })
                    .response
                    .on_hover_text("Sort the cards in the card view");
                ui.checkbox(&mut view.piles, "Piles")
                    .on_hover_text("Stack the cards in a pile for each sort group");
            });
        });
        if view != before {
            self.picks_view = Some(view);
            if let Err(error) = store.save_setting(PICKS_VIEW, &view) {
                self.log_error = Some(format!("Could not keep the picks view. {error:#}"));
            }
        }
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
        if view.pictures {
            toggle = pick_pictures(ui, &shown, view, store, details, images);
        }
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("draft-picks-limited")
            .max_height(520.0)
            .show_scroll(ui, |ui| {
                for card in shown.iter().filter(|_| !view.pictures) {
                    let response = pick_row(ui, details, store, images, card, false);
                    crate::theme::context_menu(&response, |ui| {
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
                                crate::theme::context_menu(&response, |ui| {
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

/// The picks as card pictures, as the stock picks list's card view lays them out: sorted by
/// name and then the chosen sort, in rows, or with Piles in a column of overlapping cards
/// for each sort group under its count. Gives a card right-clicked to hide.
fn pick_pictures(
    ui: &mut egui::Ui,
    shown: &[&DraftCard],
    view: PicksView,
    store: &Store,
    details: &mut CardDetails,
    images: &mut CardImages,
) -> Option<Uuid> {
    // The editor and draft card size applies, as stock's draft panels take it.
    let card_size = crate::sizes::factor(crate::sizes::Area::EditorCards);
    let width = 92.0 * card_size;
    let overlap = 20.0 * card_size;
    let height = width * board::CARD_ASPECT;
    let mut cards: Vec<(&DraftCard, (u32, String), String)> = shown
        .iter()
        .map(|card| {
            let detail = details.get(&card.printing, store);
            (
                *card,
                view.sort.pile(&detail.sort_facts()),
                detail.name.to_lowercase(),
            )
        })
        .collect();
    // By name, then by the sort's key and pile name (in brackets, as stock compares the card
    // type list's text, so "Artifact, Creature" comes before "Artifact").
    cards.sort_by(|a, b| a.2.cmp(&b.2));
    cards.sort_by_cached_key(|card| (card.1.0, format!("[{}]", card.1.1)));
    let groups: Vec<Vec<&DraftCard>> = if view.piles {
        cards
            .chunk_by(|a, b| a.1 == b.1)
            .map(|group| group.iter().map(|card| card.0).collect())
            .collect()
    } else {
        vec![cards.iter().map(|card| card.0).collect()]
    };
    let names: Vec<String> = cards
        .chunk_by(|a, b| a.1 == b.1)
        .map(|group| group[0].1.1.clone())
        .collect();
    let mut hide = None;
    let mut card_picture = |ui: &mut egui::Ui, rect: egui::Rect, card: &DraftCard| {
        let name = details.get(&card.printing, store).name.clone();
        board::printing_picture(
            ui,
            rect,
            &name,
            (&card.printing.set, &card.printing.number, false),
            images,
        );
        let response = ui.interact(
            rect,
            ui.id().with(("pick-picture", card.id)),
            egui::Sense::click(),
        );
        crate::theme::context_menu(&response, |ui| {
            if ui.button("Hide this card").clicked() {
                hide = Some(card.id);
                ui.close();
            }
        });
        response.card_popup(|ui| details.show_card(ui, &card.printing, store, images));
    };
    egui::ScrollArea::both()
        .scroll_source(crate::theme::SCROLL)
        .id_salt("draft-picks-pictures")
        .max_height(520.0)
        .show_scroll(ui, |ui| {
            if view.piles {
                ui.horizontal_top(|ui| {
                    for (group, name) in groups.iter().zip(&names) {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("{} {name}", group.len())).small(),
                                )
                                .truncate(),
                            );
                            let (column, _) = ui.allocate_exact_size(
                                egui::vec2(
                                    width,
                                    height + overlap * group.len().saturating_sub(1) as f32,
                                ),
                                egui::Sense::hover(),
                            );
                            for (index, card) in group.iter().enumerate() {
                                let rect = egui::Rect::from_min_size(
                                    column.min + egui::vec2(0.0, overlap * index as f32),
                                    egui::vec2(width, height),
                                );
                                card_picture(ui, rect, card);
                            }
                        });
                    }
                });
            } else {
                let cards = &groups[0];
                theme::tile_grid(ui, width, 6.0, 1, cards.len(), |ui, index, width| {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(width, width * board::CARD_ASPECT),
                        egui::Sense::hover(),
                    );
                    card_picture(ui, rect, cards[index]);
                });
            }
        });
    hide
}

/// The stock draft clock's colour: red at 10 s or less, orange at 30 s or less.
fn timer_colour(seconds: u64) -> Option<egui::Color32> {
    match seconds {
        0..=10 => Some(egui::Color32::RED),
        11..=30 => Some(egui::Color32::from_rgb(255, 160, 60)),
        _ => None,
    }
}

/// The stock draft's table: the seats in passing order, down the left side and up the right,
/// with the way packs go round (left for packs 1 and 3, right for pack 2).
fn seat_table(ui: &mut egui::Ui, players: &[String], pack: i64) {
    let right = players.len() / 2;
    let left = players.len() - right;
    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(if pack % 2 == 0 {
                "Passing right ↻"
            } else {
                "Passing left ↺"
            })
            .small()
            .strong(),
        )
        .on_hover_text(
            "Packs 1 and 3 go to the left; pack 2 goes to the right. The seats run down \
             the left side and back up the right.",
        );
        ui.horizontal_top(|ui| {
            let sides: [Vec<&String>; 2] = [
                players[..left].iter().collect(),
                players[left..].iter().rev().collect(),
            ];
            for side in sides {
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width().min(140.0));
                    for name in side {
                        ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate())
                            .on_hover_text(name);
                    }
                });
            }
        });
    });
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
    response.card_popup(|ui| details.show_card(ui, &card.printing, store, images))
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
    /// The stock editor's grids: the deck above, the pool as its sideboard below.
    Cards,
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
    pending_save: Option<Uuid>,
    interrupted: Option<LimitedRecovery>,
    warned: Option<Instant>,
    /// The deck and the pool in the stock editor's grids.
    grids: DeckGrids,
    /// The stock Mana Analyser, while it is open.
    analysis: Option<Box<crate::mana_analyser::Analysis>>,
    /// The stock land dialog, while it is open.
    lands: Option<crate::land_dialog::LandDialog>,
    /// When stock's "Submit in 1 min" submits the deck, once pressed.
    submit_at: Option<Instant>,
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
    /// After a catalogue refresh the grids' sort facts are read again, as the deck editor's
    /// are, so a pool opened before the catalogue was there sorts by type and cost.
    pub fn catalogue_refreshed(&mut self, store: &Store) {
        self.grids.facts.clear();
        self.grids.read_facts(&self.deck, store);
    }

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
            view: PoolView::Cards,
            deadline,
            original,
            deck,
            sideboarding,
            submitted: false,
            query: String::new(),
            basic_quantity: 1,
            last_edit: None,
            pending_save: None,
            interrupted: None,
            warned: None,
            grids: DeckGrids::remembered(store),
            analysis: None,
            lands: None,
            submit_at: None,
        }
    }

    pub fn saved(&mut self, save: Uuid) {
        if self.pending_save == Some(save) {
            self.pending_save = None;
        }
    }

    pub fn interrupted(&mut self, state: LimitedRecovery) {
        if self.sideboarding && !self.submitted {
            self.interrupted = Some(state);
            // Submit cancels the 450 ms autosave, so even a swap made just
            // before clicking Submit needs a new save after a failed send.
            if state == LimitedRecovery::Retry {
                self.last_edit = Some(Instant::now());
            }
        }
    }

    pub fn needs_attention(&self) -> bool {
        !self.submitted && self.interrupted.is_some() && self.deadline > Instant::now()
    }

    /// A reconnect can confirm a pairing from standings alone. Retry the
    /// most recent unacknowledged save, including a swap back to the original.
    pub fn resume_sideboard_save(&mut self) {
        if self.sideboarding && !self.submitted && self.pending_save.is_some() {
            self.last_edit = Some(Instant::now());
        }
    }

    /// Replaying the same sideboard must not reset unsaved swaps, search
    /// text or the selected view. A new server allocation wins.
    pub fn refresh_sideboard(&mut self, table: Uuid, deadline: Instant, deck: &Deck) -> bool {
        if self.table != table
            || !self.sideboarding
            || self.submitted
            || !self.original.same_allocation(deck)
        {
            return false;
        }
        self.deadline = deadline;
        if self.interrupted.is_some() {
            self.interrupted(LimitedRecovery::Retry);
        }
        // A dropped deckSave may never have reached XMage.
        if self.pending_save.is_some() || !self.deck.same_allocation(deck) {
            self.last_edit = Some(Instant::now());
        }
        true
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
        ui.horizontal_wrapped(|ui| {
            countdown(ui, self.deadline, 60, &mut self.warned, false);
            if let Some(state) = self.interrupted {
                ui.colored_label(
                    theme::palette().warning,
                    match state {
                        LimitedRecovery::Retry => {
                            "Submission interrupted. Check your deck and submit again."
                        }
                        LimitedRecovery::Unconfirmed => {
                            "Submission unconfirmed. Autosave paused while waiting for XMage."
                        }
                    },
                );
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                crate::theme::singleline(ui, &mut self.query).hint_text("Find a card or printing"),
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
        // Quick buttons add basics as the stock land dialog would, from the set it would
        // choose for this deck; Lands… opens that dialog.
        let mut quick: Option<[u32; 5]> = None;
        let mut suggest = false;
        let mut open_lands = false;
        ui.horizontal_wrapped(|ui| {
            theme::together(ui, |ui| {
                ui.label("Add basic lands");
                crate::stepper::number(ui, &mut self.basic_quantity, 1..=40, |value| value);
            });
            for (index, (name, _)) in BASICS.iter().enumerate() {
                if ui.add_enabled(editing, egui::Button::new(*name)).clicked() {
                    let mut counts = [0; 5];
                    counts[index] = u32::from(self.basic_quantity);
                    quick = Some(counts);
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
            open_lands = ui
                .add_enabled(editing, egui::Button::new("Lands…"))
                .on_hover_text("The stock land dialog: set, full art lands and deck size.")
                .clicked();
        });
        if suggest {
            quick = Some(lands::suggest(40, &land_cards(&self.deck, store)?));
        }
        if let Some(counts) = quick {
            match crate::land_dialog::LandDialog::new(store, &self.deck, false, 40) {
                Ok(mut dialog) => {
                    dialog.counts = counts;
                    self.add_lands(&dialog, store)?;
                }
                // Without a catalogue's basics yet, Dominaria's, which XMage has.
                Err(_) => {
                    for ((name, number), count) in crate::tournament::BASICS.iter().zip(counts) {
                        if count > 0 {
                            self.deck.add_printing(
                                Zone::Main,
                                Entry {
                                    set_code: "DOM".into(),
                                    number: (*number).into(),
                                    name: (*name).into(),
                                    quantity: count as u16,
                                },
                            )?;
                        }
                    }
                    self.last_edit = Some(Instant::now());
                }
            }
        }
        if open_lands {
            self.lands = Some(crate::land_dialog::LandDialog::new(
                store, &self.deck, false, 40,
            )?);
        }
        if let Some(mut dialog) = self.lands.take() {
            let main = self.deck.section(Zone::Main).total();
            match dialog.show(ui.ctx(), "limited-lands-dialog", main) {
                crate::land_dialog::Asked::Close => {}
                crate::land_dialog::Asked::Suggest => {
                    dialog.counts =
                        lands::suggest(dialog.deck_size, &land_cards(&self.deck, store)?);
                    self.lands = Some(dialog);
                }
                crate::land_dialog::Asked::Add => self.add_lands(&dialog, store)?,
                crate::land_dialog::Asked::Nothing => self.lands = Some(dialog),
            }
        }
        // Stock's colour, type and rarity filters on the pool.
        let title = if self.grids.pool_filter.narrows() {
            "Pool filters · on"
        } else {
            "Pool filters"
        };
        egui::CollapsingHeader::new(title)
            .id_salt("limited-pool-filters")
            .show(ui, |ui| {
                let filter = &mut self.grids.pool_filter;
                crate::viewer::colour_toggles(ui, &mut filter.colours);
                crate::viewer::type_toggles(ui, &mut filter.types);
                crate::viewer::rarity_toggles(ui, &mut filter.rarities);
                if filter.narrows() && ui.button("Reset").clicked() {
                    *filter = crate::card_sort::CardFilter::default();
                }
            });
        self.grids.read_facts(&self.deck, store);
        let query = self.query.trim().to_lowercase();
        let mut moved = None;
        let mut removed = None;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, PoolView::Cards, "Cards");
            ui.selectable_value(&mut self.view, PoolView::Pictures, "Pictures");
            ui.selectable_value(&mut self.view, PoolView::List, "List");
        });
        if self.view == PoolView::Cards {
            self.curve(ui, store, details);
            self.grid_view(ui, editing, store, images, &query)?;
        } else if self.view == PoolView::Pictures {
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
                    .show_scroll(ui, |ui| {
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
        let count = format!("{main} main-deck cards · 40 minimum");
        if self.view != PoolView::List {
            ui.weak(&count);
        }
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            submit = ui
                .add_enabled(editing && main >= 40, egui::Button::new("Submit deck"))
                .clicked();
            // Stock's delayed submit: a minute after it is pressed, the deck as it is then
            // goes in, the button counting the seconds down meanwhile.
            match self.submit_at {
                None => {
                    if ui
                        .add_enabled(editing, egui::Button::new("Submit in 1 min").small())
                        .on_hover_text("Submit your deck in 60 seconds!")
                        .clicked()
                    {
                        self.submit_at = Some(Instant::now() + Duration::from_secs(60));
                    }
                }
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now()).as_secs();
                    ui.add_enabled(false, egui::Button::new(format!("Submit ({left})")).small())
                        .on_disabled_hover_text(format!(
                            "Submit your deck in {}!",
                            crate::theme::counted(left, "second", "seconds")
                        ));
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
            }
            if self.view == PoolView::List {
                ui.weak(count);
            }
        });
        if submit {
            return self.submit();
        }
        Ok(None)
    }

    fn submit(&mut self) -> Result<Option<Request>> {
        self.submit_at = None;
        validate_limited_pool(&self.original, &self.deck)?;
        self.last_edit = None;
        Ok(Some(Request::SubmitLimitedDeck {
            table: self.table,
            deck: self.deck.clone(),
            pool: self.original.clone(),
        }))
    }

    /// The lobby polls all editors, including those behind another tournament or match.
    pub fn timed_request(&mut self, context: &egui::Context) -> Result<Option<Request>> {
        let now = Instant::now();
        if self.submitted || self.deadline <= now {
            return Ok(None);
        }
        if let Some(at) = self.submit_at {
            if now >= at {
                return self.submit();
            }
            context.request_repaint_after(at - now);
        }
        if self.interrupted != Some(LimitedRecovery::Unconfirmed)
            && let Some(last) = self.last_edit
        {
            let delay = Duration::from_millis(450).saturating_sub(last.elapsed());
            if delay.is_zero() {
                validate_limited_pool(&self.original, &self.deck)?;
                self.last_edit = None;
                let save = Uuid::new_v4();
                self.pending_save = Some(save);
                return Ok(Some(Request::SaveLimitedDeck {
                    save,
                    table: self.table,
                    deck: self.deck.clone(),
                    pool: self.original.clone(),
                }));
            }
            context.request_repaint_after(delay);
        }
        Ok(None)
    }

    /// The deck and the pool as the stock editor shows them in Limited: its two grids, where a
    /// double-click moves a copy between them.
    fn grid_view(
        &mut self,
        ui: &mut egui::Ui,
        editing: bool,
        store: &Store,
        images: &mut CardImages,
        query: &str,
    ) -> Result<()> {
        self.grids.sync_matching(&self.deck, store, query);
        let mut painter = crate::deck_editor::EditorPainter { store, images };
        let actions = ui
            .add_enabled_ui(editing, |ui| {
                self.grids.show(ui, Some(&self.deck), &mut painter)
            })
            .inner;
        for (role, action) in actions {
            match self.grids.apply(&mut self.deck, role, action)? {
                Outcome::Changed => self.last_edit = Some(Instant::now()),
                Outcome::Unchanged => {}
                Outcome::Other(GridAction::Analyse) => {
                    self.analysis = Some(Box::new(self.grids.analysis(role)));
                }
                Outcome::Other(GridAction::SortChosen) => self.grids.remember_sort(role, store)?,
                Outcome::Other(_) => {}
            }
        }
        self.grids.sync_matching(&self.deck, store, query);
        if let Some(analysis) = self.analysis.take() {
            let modal = theme::modal(ui.ctx(), egui::Id::new("limited-mana-analyser"), |ui| {
                theme::dialog_heading(ui, "Mana Analyser");
                crate::mana_analyser::show(ui, &analysis);
                ui.button("Close").clicked()
            });
            if !modal.inner && !modal.should_close() {
                self.analysis = Some(analysis);
            }
        }
        Ok(())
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
    /// Whether an entry shows: its name or printing holds what was typed, and in the pool,
    /// it passes the colour, type and rarity filters.
    fn shows(&self, zone: Zone, entry: &Entry, query: &str) -> bool {
        crate::deck::matches_query(&entry.name, &entry.set_code, &entry.number, query)
            && (zone != Zone::Sideboard
                || self
                    .grids
                    .facts
                    .get(&crate::deck_grid::printing_key(
                        &entry.set_code,
                        &entry.number,
                    ))
                    .is_none_or(|facts| self.grids.pool_filter.passes(facts)))
    }

    /// The land dialog's lands join the main deck; stock's full-art message comes back as
    /// the error the editor shows.
    fn add_lands(&mut self, dialog: &crate::land_dialog::LandDialog, store: &Store) -> Result<()> {
        let mut random = crate::deck_generator::Random::from_clock();
        let (chosen, messages) = dialog.pick(store, &mut random)?;
        for (printing, faces) in &chosen {
            self.deck.add(Zone::Main, printing, faces, 1)?;
        }
        if !chosen.is_empty() {
            self.last_edit = Some(Instant::now());
        }
        anyhow::ensure!(messages.is_empty(), "{}", messages.join("\n"));
        Ok(())
    }

    fn curve(&self, ui: &mut egui::Ui, store: &Store, details: &mut CardDetails) {
        // Deck building and sideboarding have different starting decks.
        let salt = if self.sideboarding {
            "limited-sideboard-curve"
        } else {
            "limited-curve"
        };
        deck_curve(ui, salt, &self.deck, store, details);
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
            |entry| self.shows(zone, entry, query),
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
        // Leave the tabs and submission controls on screen together. The
        // columns have their own scrolling for long pools.
        let controls = ui.text_style_height(&egui::TextStyle::Body)
            + ui.spacing().interact_size.y
            + 4.0 * ui.spacing().item_spacing.y;
        // A short window may need page scrolling. Keep several rows
        // usable in a long pool without reserving empty rows for a short one.
        let rows = self
            .deck
            .section(Zone::Main)
            .entries
            .len()
            .max(self.deck.section(Zone::Sideboard).entries.len())
            .clamp(1, 4) as f32;
        let minimum =
            rows * ui.spacing().interact_size.y + (rows - 1.0) * ui.spacing().item_spacing.y;
        let height = (ui.available_height() - controls).max(minimum);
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
                    .min_scrolled_height(height)
                    .auto_shrink([false, false])
                    .max_height(height)
                    .show_scroll(column, |ui| {
                        for (index, entry) in section.entries.iter().enumerate() {
                            let printing = PrintingRef {
                                set: entry.set_code.clone(),
                                number: entry.number.clone(),
                            };
                            if !self.shows(zone, entry, query) {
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
                                        .card_popup(|ui| {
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

/// Older clients stored just one pool. Keep recent originals across restarts, including
/// simultaneous events, without letting past tournaments grow this setting indefinitely.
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
    const POOLS: &str = "limited-pools";
    let mut offers = store
        .setting::<Vec<FirstOffer>>(POOLS)
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            store
                .setting::<FirstOffer>(FIRST_OFFER)
                .ok()
                .flatten()
                .into_iter()
                .collect()
        });
    let original = offers
        .iter()
        .position(|saved| saved.table == table)
        .map_or_else(|| deck.clone(), |i| offers.remove(i).deck);
    offers.insert(
        0,
        FirstOffer {
            table,
            deck: original.clone(),
        },
    );
    offers.truncate(32);
    let _ = store.save_setting(POOLS, &offers);
    original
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
        // An empty pool build has no curve yet. Keep the cards in view.
        .default_open(!cards.is_empty())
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
                        "{} · {} · {} · average {:.2}",
                        crate::theme::counted(stats.types[0].into(), "creature", "creatures"),
                        crate::theme::counted(stats.spells.into(), "spell", "spells"),
                        crate::theme::counted(stats.lands.into(), "land", "lands"),
                        stats.average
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
    keep: impl Fn(&Entry) -> bool,
    editing: bool,
    action: impl Fn(&Entry) -> Option<(T, &'static str)>,
    store: &Store,
    details: &mut CardDetails,
    images: &mut CardImages,
) -> Option<(usize, T)> {
    let card_size = crate::sizes::factor(crate::sizes::Area::EditorCards);
    let base_width = 112.0 * card_size;
    let strip_room = 28.0 * card_size;
    let steps = crate::deck_stats::CURVE_STEPS;
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); steps + 1];
    for (index, entry) in entries.iter().enumerate() {
        if !keep(entry) {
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
        base_width,
        6.0,
        theme::LEAST_ACROSS,
        shown.len(),
        |ui, place, width| {
            let column = shown[place];
            let indices = &columns[column];
            let height = width * board::CARD_ASPECT;
            // The names' strip narrows with the card, never under its count.
            let strip = (strip_room * width / base_width).max(crate::deck_editor::BADGE_ROOM);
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
                    response.card_popup(|ui| {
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
    let detail = details.get_named(&printing, store, Some(&entry.name));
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
fn countdown(
    ui: &mut egui::Ui,
    deadline: Instant,
    warn_at: u64,
    warned: &mut Option<Instant>,
    coloured: bool,
) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    if seconds > 0 && seconds <= warn_at && *warned != Some(deadline) {
        *warned = Some(deadline);
        crate::sounds::play(crate::sounds::Sound::Countdown);
    }
    let text = egui::RichText::new(format!("{}:{:02} remaining", seconds / 60, seconds % 60));
    // The stock draft clock: red from 10 s, orange from 30 s.
    ui.label(match timer_colour(seconds) {
        Some(colour) if coloured => text.color(colour).strong(),
        _ => text,
    });
    ui.ctx().request_repaint_after(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_limited_sideboard_saves_the_last_edit_without_resubmitting() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let table = Uuid::from_u128(17);
        let original = Deck::parse("40 [DOM:250] Plains\nSB: 2 [DOM:251] Island", "Limited")?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let ctx = egui::Context::default();
        for repeated_offer in [true, false] {
            let mut editor = LimitedEditor::new(table, deadline, original.clone(), true, &store);
            editor.deck.move_copy(Zone::Sideboard, 0)?;
            editor.last_edit = Some(Instant::now());
            let edited = editor.deck.clone();
            assert!(matches!(
                editor.submit()?,
                Some(Request::SubmitLimitedDeck { .. })
            ));
            assert!(editor.last_edit.is_none());
            editor.interrupted(LimitedRecovery::Unconfirmed);
            assert!(editor.needs_attention());
            editor.last_edit = Some(Instant::now() - Duration::from_secs(1));
            assert!(editor.timed_request(&ctx)?.is_none());
            if repeated_offer {
                assert!(editor.refresh_sideboard(table, deadline, &original));
            } else {
                editor.interrupted(LimitedRecovery::Retry);
            }
            assert_eq!(editor.deadline, deadline);
            assert_eq!(editor.interrupted, Some(LimitedRecovery::Retry));
            assert!(editor.last_edit.is_some());
            editor.last_edit = Some(Instant::now() - Duration::from_secs(1));
            let Some(Request::SaveLimitedDeck { save, deck, .. }) = editor.timed_request(&ctx)?
            else {
                panic!("no autosave")
            };
            assert_eq!(deck, edited);
            editor.saved(save);
            assert!(editor.needs_attention());
            assert!(editor.timed_request(&ctx)?.is_none());
            assert!(
                matches!(editor.submit()?, Some(Request::SubmitLimitedDeck { deck,.. }) if deck == edited)
            );
            editor.submitted = true;
            assert!(!editor.needs_attention());
        }
        Ok(())
    }

    #[test]
    fn standings_only_reconnect_retries_a_lost_sideboard_save_even_after_reverting() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let table = Uuid::from_u128(14);
        let original = Deck::parse("40 [DOM:250] Plains\nSB: 2 [DOM:251] Island", "Limited")?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut editor = LimitedEditor::new(table, deadline, original.clone(), true, &store);
        let save = |editor: &mut LimitedEditor| -> Result<_> {
            assert!(editor.last_edit.is_some());
            editor.last_edit = Some(Instant::now() - Duration::from_secs(1));
            let Some(Request::SaveLimitedDeck { save, deck, .. }) =
                editor.timed_request(&egui::Context::default())?
            else {
                panic!("expected a save")
            };
            Ok((save, deck))
        };
        editor.deck.move_copy(Zone::Main, 0)?;
        editor.last_edit = Some(Instant::now());
        let (first, _) = save(&mut editor)?;
        editor.resume_sideboard_save();
        let (_, retry) = save(&mut editor)?;
        assert_eq!(retry, editor.deck);
        editor.deck = original.clone();
        editor.last_edit = Some(Instant::now());
        save(&mut editor)?;
        editor.saved(first);
        editor.resume_sideboard_save();
        let (last, retry) = save(&mut editor)?;
        assert_eq!(retry, original);
        assert_eq!(editor.deadline, deadline);
        editor.saved(last);
        editor.resume_sideboard_save();
        assert!(editor.last_edit.is_none());
        Ok(())
    }

    #[test]
    fn a_repeated_limited_sideboard_preserves_pending_changes_only_for_its_original_split()
    -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let table = Uuid::from_u128(14);
        let original = Deck::parse("40 [DOM:250] Plains\nSB: 2 [DOM:251] Island", "Limited")?;
        let now = Instant::now();
        let mut editor = LimitedEditor::new(table, now, original.clone(), true, &store);
        editor.deck.move_copy(Zone::Main, 0)?;
        editor.deck.move_copy(Zone::Sideboard, 0)?;
        editor.query = "Island".into();
        let edited = editor.deck.clone();
        let deadline = now + Duration::from_secs(60);
        assert!(editor.refresh_sideboard(table, deadline, &original));
        assert_eq!(editor.deadline, deadline);
        assert_eq!(editor.deck, edited);
        assert_eq!(editor.query, "Island");
        assert!(editor.last_edit.is_some());
        editor.last_edit = Some(now - Duration::from_secs(1));
        assert!(
            matches!(editor.timed_request(&egui::Context::default())?, Some(Request::SaveLimitedDeck {deck, ..}) if deck == edited)
        );
        assert!(!editor.refresh_sideboard(Uuid::nil(), now, &original));
        assert!(!editor.refresh_sideboard(table, now, &edited));
        editor.submitted = true;
        assert!(!editor.refresh_sideboard(table, now, &original));
        Ok(())
    }

    #[test]
    fn limited_search_filters_both_grids_without_changing_the_submitted_pool() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let mut deck = Deck::parse(
            "1 [DOM:1] Karn, Scion of Urza\nSB: 2 [DOM:10] Charge\nSB: 1 [DOM:12] Daring Archaeologist",
            "Limited",
        )?;
        let mut grids = DeckGrids::remembered(&store);
        grids.sync(&deck, &store);
        let counts = |g: &DeckGrids| (g.main.len(), g.side.len());
        assert_eq!(counts(&grids), (1, 3));
        grids.sync_matching(&deck, &store, "no such card");
        assert_eq!(counts(&grids), (0, 0));
        grids.sync_matching(&deck, &store, "[dom:10]");
        assert_eq!(counts(&grids), (0, 2));
        let copy = grids.side.cards().next().unwrap().clone();
        grids.apply(
            &mut deck,
            crate::deck_grid::Role::Sideboard,
            GridAction::Move(vec![copy]),
        )?;
        grids.sync_matching(&deck, &store, "charg");
        assert_eq!(counts(&grids), (1, 1));
        grids.sync_matching(&deck, &store, "");
        assert_eq!(counts(&grids), (2, 2));
        assert_eq!(deck.section(Zone::Main).total(), 2);
        assert_eq!(deck.section(Zone::Sideboard).total(), 2);
        Ok(())
    }

    #[test]
    fn a_catalogue_refresh_gives_the_pool_its_sort_facts() -> Result<()> {
        use crate::catalogue::Face;
        use crate::deck::{Entry, Zone};
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let mut deck = crate::deck::Deck::new("Sealed".into());
        let giant = Entry {
            set_code: "ELD".into(),
            number: "115".into(),
            name: "Bonecrusher Giant".into(),
            quantity: 1,
        };
        deck.add_printing(Zone::Main, giant)?;
        let mut editor = LimitedEditor::new(Uuid::nil(), Instant::now(), deck, true, &store);
        let key = crate::deck_grid::printing_key("ELD", "115");
        editor.grids.read_facts(&editor.deck, &store);
        assert_eq!(editor.grids.facts[&key].type_line, "", "no catalogue yet");
        let face = Face {
            name: "Bonecrusher Giant".into(),
            type_line: "Creature — Giant".into(),
            ..Face::default()
        };
        store.insert_test_printing("giant", "Bonecrusher Giant", "ELD", "115", &[face])?;
        editor.catalogue_refreshed(&store);
        assert_eq!(editor.grids.facts[&key].type_line, "Creature — Giant");
        Ok(())
    }

    #[test]
    fn the_draft_header_says_packs_and_colours_the_clock_as_stock_does() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            crate::tournament::pack_labels(
                &names(&["DOM", "DOM", "M19"]),
                &names(&["Dominaria", "Dominaria", "Core Set 2019"]),
                false
            ),
            ["DOM - Dominaria", "DOM - Dominaria", "M19 - Core Set 2019"]
        );
        assert_eq!(
            crate::tournament::pack_labels(&names(&["c", "c", "c"]), &names(&["My Cube"; 3]), true),
            ["My Cube"; 3]
        );
        assert_eq!(
            crate::tournament::pack_labels(&[], &names(&["A", "B"]), false),
            ["Random Boosters"; 3]
        );
        assert_eq!(timer_colour(10), Some(egui::Color32::RED));
        assert_eq!(
            timer_colour(30),
            Some(egui::Color32::from_rgb(255, 160, 60))
        );
        assert_eq!(timer_colour(31), None);
    }

    #[test]
    fn picks_fall_into_the_stock_piles() {
        let pile = |sort: PileSort, detail: &Detail| sort.pile(&detail.sort_facts());
        let detail = |cost: &str, type_line: &str, colours: &str, rarity: &str| Detail {
            name: "Card".into(),
            faces: vec![Face {
                name: "Card".into(),
                type_line: type_line.into(),
                mana_cost: cost.into(),
                rules: String::new(),
                stats: String::new(),
                sideways: false,
            }],
            rarity: rarity.into(),
            colours: colours.into(),
            identity: colours.into(),
        };
        let bear = detail("{1}{G}", "Creature — Bear", "G", "common");
        let charm = detail("{U}{R}", "Instant", "UR", "uncommon");
        let land = detail("", "Land", "", "rare");
        assert_eq!(pile(PileSort::CardType, &bear), (0, "Creature".into()));
        assert_eq!(pile(PileSort::CardType, &land).1, "Land");
        let golem = detail("{3}", "Legendary Artifact Creature — Golem", "", "rare");
        assert_eq!(
            pile(PileSort::CardType, &golem).1,
            "Artifact, Creature",
            "every type, supertypes left out, as stock"
        );
        assert_eq!(
            pile(PileSort::Name, &bear).1,
            "Card",
            "a pile for each name"
        );
        assert_eq!(
            pile(PileSort::CastingCost, &charm),
            (2, "Mana value 2".into())
        );
        // Stock's colour order: colorless, black, blue, green, red, white, multicolored.
        let colour =
            |letters: &str| pile(PileSort::Colour, &detail("", "Instant", letters, "common"));
        let order: Vec<u32> = ["", "B", "U", "G", "R", "W", "UR"]
            .iter()
            .map(|letters| colour(letters).0)
            .collect();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
        assert_eq!(pile(PileSort::Colour, &bear).1, "Green");
        assert_eq!(pile(PileSort::Colour, &charm).1, "Multicolor");
        assert_eq!(colour("WB"), colour("UR"), "one multicolored pile");
        // Identity: a pile for each combination, in stock's hash order.
        assert_eq!(pile(PileSort::ColourIdentity, &land).1, "Colorless");
        assert_eq!(pile(PileSort::ColourIdentity, &charm).1, "Blue, Red");
        let identity = |letters: &str| {
            pile(
                PileSort::ColourIdentity,
                &detail("", "Instant", letters, "common"),
            )
            .0
        };
        assert!(identity("") < identity("G") && identity("G") < identity("R"));
        assert!(identity("RG") < identity("B") && identity("U") < identity("W"));
        assert_ne!(identity("WB"), identity("UR"));
        // Stock's Rarity order: Land (the basics), Common … Mythic, Special, Bonus.
        assert_eq!(pile(PileSort::Rarity, &land), (4, "Rare".into()));
        let forest = detail("", "Basic Land — Forest", "", "common");
        assert_eq!(pile(PileSort::Rarity, &forest), (1, "Land".into()));
        assert_eq!(
            pile(PileSort::Rarity, &detail("", "Instant", "", "bonus")),
            (7, "Bonus".into())
        );
        let mut walker = detail("{2}{W}", "Legendary Planeswalker — Ajani", "W", "mythic");
        assert_eq!(pile(PileSort::EdhPower, &walker), (6, "EDH: 6".into()));
        walker.faces[0].rules = "+1: You gain 2 life.\nTake an extra turn after this one.".into();
        assert_eq!(
            pile(PileSort::EdhPower, &walker).0,
            7,
            "every rules line counts"
        );
        assert_eq!(pile(PileSort::EdhPower, &bear), (0, "EDH: 0".into()));
    }

    #[test]
    fn a_new_pack_guards_double_clicks_as_stock_does() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let id = Uuid::from_u128(1);
        let card = |n: u128| DraftCard {
            id: Uuid::from_u128(n),
            printing: crate::tournament::PrintingRef {
                set: "DOM".into(),
                number: n.to_string(),
            },
        };
        let progress = |position: (i64, i64), booster: Vec<DraftCard>| DraftProgress {
            id,
            position,
            packs: Vec::new(),
            players: Vec::new(),
            pick: Some(crate::tournament::DraftPick {
                booster,
                picks: Vec::new(),
                seconds: 60,
                picking: true,
                suggestions: Vec::new(),
            }),
        };
        let start = DraftStart {
            table: Uuid::nil(),
            id,
            player: Uuid::nil(),
        };
        let mut draft = DraftScreen::new(start, None);
        assert!(draft.may_pick(Instant::now()), "no pack, no guard");
        draft.update(progress((1, 1), vec![card(2), card(3)]), None, &store);
        let now = Instant::now();
        assert!(!draft.may_pick(now), "a double-click only marks at first");
        assert!(draft.may_pick(now + PICK_PROTECTION));
        // The same pack sent again (the server repeats it until loaded) keeps the guard.
        let until = draft.protected_until;
        std::thread::sleep(Duration::from_millis(5));
        draft.update(progress((1, 1), vec![card(2), card(3)]), None, &store);
        assert_eq!(draft.protected_until, until);
        // A test-mode server shortens it to 100 ms.
        draft.set_test_mode(true);
        draft.update(progress((1, 2), vec![card(4)]), None, &store);
        let guard = draft.protected_until.unwrap() - Instant::now();
        assert!(guard <= PICK_PROTECTION_TEST, "{guard:?}");
        // The select sound, as stock DraftGrid.loadBooster plays it: a pack replacing one still
        // shown sounds; the first pack and one after your own pick, which sounded, don't.
        let mut fresh = DraftScreen::new(start, None);
        assert!(!fresh.pack_sound(), "the first pack");
        assert!(fresh.pack_sound(), "a pack the server picked from for you");
        fresh.update(progress((1, 1), vec![card(2), card(3)]), None, &store);
        fresh.picked((1, 1), None);
        assert!(!fresh.pack_sound(), "your pick played it");
        assert!(fresh.pack_sound());
        Ok(())
    }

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
        drop(store);
        let store = Store::open(directory.path())?;
        assert_eq!(first_offer(&store, table, &saved), pool);
        let mut editor = LimitedEditor::new(
            table,
            Instant::now() + Duration::from_secs(90),
            saved,
            false,
            &store,
        );
        let context = egui::Context::default();
        editor.last_edit = Some(Instant::now() - Duration::from_secs(1));
        assert!(
            matches!(editor.timed_request(&context)?, Some(Request::SaveLimitedDeck { table: id, .. }) if id == table)
        );
        editor.submit_at = Some(Instant::now());
        assert!(
            matches!(editor.timed_request(&context)?, Some(Request::SubmitLimitedDeck { table: id, .. }) if id == table)
        );
        assert!(editor.timed_request(&context)?.is_none());
        Ok(())
    }
}
