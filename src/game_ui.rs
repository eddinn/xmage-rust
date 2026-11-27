use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, RichText};
use uuid::Uuid;

use crate::board::{self, CardDraw, Look, Positions};
use crate::card_images::CardImages;
use crate::catalogue::Store;
use crate::game::{
    Amount, Answer, CardList, GameCard, GameEvent, GamePlayer, GamePreferences, GamePrompt,
    GameResult, GameUpdate, GameView, ManaColor, PlayerAction, STOPS, StartedGame, plain_text,
};
use crate::motion::Motion;
use crate::theme;

use crate::wire::{ChatEvent, RollbackRequest};

const ERROR_REPORT_LOG_LINES: usize = 20;
const DEFAULT_CARD_WIDTH: f32 = 140.0;
/// How long a life total glows and shows its change after it moves.
const LIFE_FLASH_SECONDS: f64 = 1.4;

/// A player's last life total and when it last changed, for the life flash.
#[derive(Clone, Copy)]
struct LifeMark {
    value: i64,
    change: i64,
    at: f64,
}

pub struct MatchPanel {
    start: StartedGame,
    title: String,
    view: Option<Arc<GameView>>,
    view_id: Option<i64>,
    prompt: Option<Prompt>,
    status: Option<String>,
    ended: bool,
    holding: bool,
    settings: Option<GamePreferences>,
    confirmation: Option<PlayerAction>,
    rollback: Option<RollbackRequest>,
    messages: VecDeque<String>,
    error: Option<String>,
    result: Option<GameResult>,
    result_open: bool,
    card_list: Option<CardList>,
    /// The smallest card size the seats fitted last frame, which the hand follows.
    fitted_width: f32,
    motion: Motion,
    life: HashMap<Uuid, LifeMark>,
    chat_enabled: bool,
    chat_open: bool,
    chat_input: String,
    chat: VecDeque<ChatEvent>,
    log: VecDeque<ChatEvent>,
    log_selected: bool,
}

struct Prompt {
    id: i64,
    kind: GamePrompt,
    view: Arc<GameView>,
    amounts: Vec<i32>,
    search: String,
}

pub enum MatchAction {
    Answer { message_id: i64, answer: Answer },
    Player(PlayerAction),
    Rollback { message_id: i64, approved: bool },
    Preferences(GamePreferences),
    Chat(String),
    Leave,
}

impl MatchPanel {
    pub fn new(start: StartedGame, title: String, chat_enabled: bool) -> Self {
        Self {
            start,
            title,
            chat_enabled,
            view: None,
            view_id: None,
            prompt: None,
            status: None,
            ended: false,
            holding: false,
            settings: None,
            confirmation: None,
            rollback: None,
            messages: VecDeque::new(),
            error: None,
            result: None,
            result_open: false,
            card_list: None,
            fitted_width: DEFAULT_CARD_WIDTH,
            motion: Motion::default(),
            life: HashMap::new(),
            chat_open: true,
            chat_input: String::new(),
            chat: VecDeque::new(),
            log: VecDeque::new(),
            log_selected: false,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn watching(&self) -> bool {
        self.start.player.is_none()
    }

    pub fn update(&mut self, event: GameEvent) {
        if self.start.game != event.game || self.ended {
            return;
        }
        let newest = self.view_id.is_none_or(|latest| event.message_id >= latest);
        if newest {
            self.view = Some(Arc::clone(&event.view));
            self.view_id = Some(event.message_id);
        }
        match event.kind {
            GameUpdate::Prompt(kind) => {
                if matches!(kind, GamePrompt::Select { combat: None, .. }) {
                    self.holding = false;
                }
                self.prompt = Some(Prompt::new(event.message_id, kind, event.view));
                self.status = None;
            }
            GameUpdate::Status(message) if newest => self.status = Some(message),
            GameUpdate::Personal(message) => {
                if !message.trim().is_empty() && self.messages.len() < 16 {
                    self.messages.push_back(message);
                }
            }
            GameUpdate::End(message) => {
                self.ended = true;
                self.status = Some(message);
                self.prompt = None;
                self.rollback = None;
            }
            _ => {}
        }
    }

    pub fn answered(&mut self, id: i64) {
        if self.prompt.as_ref().is_some_and(|prompt| prompt.id == id) {
            self.prompt = None;
            self.status = None;
        }
    }

    pub fn action_sent(&mut self, action: PlayerAction) {
        match action {
            PlayerAction::HoldPriority => self.holding = true,
            PlayerAction::ReleasePriority => self.holding = false,
            _ => {}
        }
    }

    pub fn receive_rollback(&mut self, request: RollbackRequest) {
        self.rollback = Some(request);
    }

    pub fn rollback_replied(&mut self, message_id: i64) {
        if self
            .rollback
            .as_ref()
            .is_some_and(|request| request.message_id == message_id)
        {
            self.rollback = None;
        }
    }

    pub fn receive_error(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn receive_result(&mut self, result: GameResult) {
        if result.game == self.start.game {
            self.result = Some(result);
            self.result_open = true;
        }
    }

    pub fn show_cards(&mut self, list: CardList) {
        self.card_list = Some(list);
    }

    /// The server's error text plus the latest game log lines, as the stock client reports it.
    fn error_report(&self, error: &str) -> String {
        let mut report = error.trim_end().to_owned();
        let recent = self.log.len().saturating_sub(ERROR_REPORT_LOG_LINES);
        if recent < self.log.len() {
            report.push_str("\n\nLast game log entries:\n");
            for entry in self.log.iter().skip(recent) {
                report.push_str(&entry.message);
                report.push('\n');
            }
        }
        report
    }

    pub fn chat_sent(&mut self) {
        self.chat_input.clear();
    }

    pub fn receive_chat(&mut self, mut event: ChatEvent) {
        let entries = if event.kind == "GAME" {
            &mut self.log
        } else {
            &mut self.chat
        };
        if entries
            .iter()
            .any(|entry| entry.message_id == event.message_id)
        {
            return;
        }
        if entries.len() >= 300 {
            entries.pop_front();
        }
        event.message = plain_text(&event.message);
        entries.push_back(event);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        preferences: GamePreferences,
        store: &Store,
        images: &mut CardImages,
    ) -> Option<MatchAction> {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(&self.title)
                .on_hover_text(format!("Game {}", self.start.game));
            if !self.watching() && ui.button("Phase stops").clicked() {
                self.settings = Some(preferences);
            }
            ui.toggle_value(&mut self.chat_open, "Chat and log");
            if self.result.is_some() && ui.button("Game result").clicked() {
                self.result_open = true;
            }

            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(if self.watching() {
                        "Stop watching"
                    } else {
                        "Leave match"
                    }),
                )
                .clicked()
            {
                action = Some(MatchAction::Leave);
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some(view) = self.view.clone() {
            self.show_game(ui, &view, busy, &mut action, images);
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Waiting for XMage to initialize the game…");
            });
        }
        if let Some(list) = &mut self.card_list {
            list.resolve(|set, number| {
                store
                    .card_by_printing(set, number)
                    .ok()
                    .flatten()
                    .map(|(name, _)| name)
            });
        }
        self.show_card_list(ui.ctx());
        if let Some(request) = &self.rollback {
            egui::Modal::new(egui::Id::new("rollback-request")).show(ui.ctx(), |ui| {
                ui.heading("Rollback requested");
                ui.strong(&request.requester);
                ui.label(plain_text(&request.message));
                ui.horizontal(|ui| {
                    for (label, approved) in [("Deny", false), ("Accept", true)] {
                        if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                            action = Some(MatchAction::Rollback {
                                message_id: request.message_id,
                                approved,
                            });
                        }
                    }
                });
            });
        } else {
            self.show_dialogs(ui.ctx(), &mut action);
        }
        action
    }

    fn show_game(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        busy: bool,
        action: &mut Option<MatchAction>,
        images: &mut CardImages,
    ) {
        let player = self.start.player;
        let now = ui.ctx().input(|input| input.time);
        self.motion.begin(now);
        for seat in &view.players {
            let mark = self.life.entry(seat.id).or_insert(LifeMark {
                value: seat.life,
                change: 0,
                at: f64::NEG_INFINITY,
            });
            if mark.value != seat.life {
                *mark = LifeMark {
                    value: seat.life,
                    change: seat.life - mark.value,
                    at: now,
                };
            }
        }
        // The hand follows last frame's fitted size, within a range that keeps it readable.
        let width = self.fitted_width.clamp(96.0, 170.0);
        let mut positions = Positions::default();
        let attackers: HashSet<Uuid> = view
            .combat
            .iter()
            .flat_map(|group| &group.attackers)
            .map(|card| card.id)
            .collect();
        let blockers: HashSet<Uuid> = view
            .combat
            .iter()
            .flat_map(|group| &group.blockers)
            .map(|card| card.id)
            .collect();
        let local = view.players.iter().find(|entry| Some(entry.id) == player);
        let enabled = player.is_some()
            && !busy
            && !self.ended
            && self.settings.is_none()
            && self.confirmation.is_none()
            && self.rollback.is_none();
        ui.horizontal_wrapped(|ui| {
            theme::pill(ui, format!("Turn {}", view.turn), theme::ACCENT);
            if !view.active_player.is_empty() {
                theme::pill(ui, format!("{}'s turn", view.active_player), theme::TEXT);
            }
            if !view.priority_player.is_empty() {
                theme::pill(
                    ui,
                    format!("Priority · {}", view.priority_player),
                    theme::WARNING,
                );
            }
            if let Some(skip) = local.and_then(|entry| entry.skip) {
                theme::pill(ui, format!("Auto-pass · {}", skip.label()), theme::INFO);
            }
            ui.add_space(6.0);
            phase_strip(ui, &view.step);
        });
        ui.add_space(4.0);
        let mut answer = None;
        egui::SidePanel::right("match-activity")
            .frame(
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .inner_margin(egui::Margin::same(12))
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER)),
            )
            .resizable(true)
            .default_width(300.0)
            .width_range(220.0..=460.0)
            .show_inside(ui, |ui| {
                if self.chat_open {
                    let height = (ui.available_height() * 0.42).max(150.0);
                    ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                        self.show_chat(ui, busy, action)
                    });
                    ui.separator();
                }
                let mut column = BoardInteraction {
                    player,
                    answer: &mut answer,
                    prompt: self.prompt.as_ref().filter(|_| enabled),
                    draw: CardDraw {
                        images: &mut *images,
                        positions: &mut positions,
                        motion: &mut self.motion,
                    },
                    width,
                    attackers: &attackers,
                    blockers: &blockers,
                    now,
                    life: &self.life,
                    deck_views: false,
                    deck_request: None,
                };
                column.stack_column(ui, view);
            });

        if let Some(player_id) = player {
            egui::TopBottomPanel::bottom("match-hand")
                .frame(
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER)),
                )
                .show_inside(ui, |ui| {
                    if let Some(prompt) = &mut self.prompt {
                        ui.label(RichText::new(prompt.message()).strong());
                        egui::ScrollArea::vertical()
                            .id_salt("game-choice")
                            .max_height(155.0)
                            .show(ui, |ui| {
                                let mut draw = CardDraw {
                                    images: &mut *images,
                                    positions: &mut positions,
                                    motion: &mut self.motion,
                                };
                                let width = (width * 0.75).min(96.0);
                                prompt.controls(
                                    ui,
                                    player_id,
                                    enabled,
                                    &mut answer,
                                    &mut draw,
                                    width,
                                )
                            });
                    } else if let Some(status) = &self.status {
                        ui.label(status);
                    }
                    if self.ended {
                        ui.strong("Game ended");
                    }
                    self.action_bar(ui, enabled, view, local, &mut answer, action);
                    ui.label(format!("Your hand · {}", view.hand.len()));
                    // The hand always fits one row, shrinking cards as it grows.
                    let count = view.hand.len().max(1) as f32;
                    let hand_width = ((ui.available_width() - 8.0 * (count - 1.0)) / count)
                        .clamp(*board::FIT_WIDTHS.start(), width);
                    let mut board = BoardInteraction {
                        player,
                        answer: &mut answer,
                        prompt: self.prompt.as_ref().filter(|_| enabled),
                        draw: CardDraw {
                            images: &mut *images,
                            positions: &mut positions,
                            motion: &mut self.motion,
                        },
                        width: hand_width,
                        attackers: &attackers,
                        blockers: &blockers,
                        now,
                        life: &self.life,
                        deck_views: false,
                        deck_request: None,
                    };
                    board.cards(ui, &view.hand, false, hand_width);
                });
        } else if let Some(status) = &self.status {
            ui.label(status);
        }

        theme::paint_felt(ui.painter(), ui.available_rect_before_wrap());
        let mut board = BoardInteraction {
            player,
            answer: &mut answer,
            prompt: self.prompt.as_ref().filter(|_| enabled),
            draw: CardDraw {
                images: &mut *images,
                positions: &mut positions,
                motion: &mut self.motion,
            },
            width: self.fitted_width,
            attackers: &attackers,
            blockers: &blockers,
            now,
            life: &self.life,
            deck_views: enabled,
            deck_request: None,
        };
        board.seats(ui, view, local);
        self.fitted_width = board.width;
        if let Some(request) = board.deck_request {
            *action = Some(MatchAction::Player(request));
        }
        // Arrows go on top of the board and hand but under dialogs and tooltips.
        let arrows = board::arrows(view, &positions);
        let painter = ui.painter();
        for arrow in &arrows {
            let age = self.motion.arrow_age(arrow.from_id, arrow.to_id);
            board::paint_arrow(painter, arrow, now, age);
        }
        // Keep drawing while anything moves; a still board doesn't repaint.
        let flashing = self
            .life
            .values()
            .any(|mark| now - mark.at < LIFE_FLASH_SECONDS);
        let breathing = enabled && self.prompt.is_some();
        // Movement runs at up to 60 frames a second; the steady glow of arrows and choices at
        // 30, which keeps software rendering (as under WSLg) affordable.
        if self.motion.animating() || flashing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        } else if !arrows.is_empty() || breathing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        if enabled && !ui.ctx().wants_keyboard_input() {
            if let Some(skip) = ui.input(|input| {
                [
                    (Key::F3, PlayerAction::CancelSkip),
                    (Key::F4, PlayerAction::NextTurn),
                    (Key::F5, PlayerAction::EndStep),
                    (Key::F7, PlayerAction::NextMain),
                    (Key::F9, PlayerAction::OwnTurn),
                    (Key::F10, PlayerAction::StackResolved),
                    (Key::F11, PlayerAction::BeforeOwnTurn),
                ]
                .into_iter()
                .find_map(|(key, action)| input.key_pressed(key).then_some(action))
            }) {
                *action = Some(MatchAction::Player(skip));
            }
            if ui.input(|input| input.key_pressed(Key::F2)) {
                answer = self.prompt.as_ref().and_then(Prompt::confirm_key);
            }
        }
        if action.is_none()
            && let (Some(answer), Some(prompt), Some(player_id)) = (answer, &self.prompt, player)
            && prompt.kind.accepts(&answer, &prompt.view, player_id)
        {
            *action = Some(MatchAction::Answer {
                message_id: prompt.id,
                answer,
            });
        }
    }

    fn action_bar(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        view: &GameView,
        local: Option<&GamePlayer>,
        answer: &mut Option<Answer>,
        action: &mut Option<MatchAction>,
    ) {
        ui.horizontal_wrapped(|ui| {
            let priority = self.prompt.as_ref().is_some_and(|prompt| {
                matches!(prompt.kind, GamePrompt::Select { combat: None, .. })
            });
            if let Some(local) = local {
                for (index, color) in ManaColor::ALL.into_iter().enumerate() {
                    if local.mana[index] > 0 {
                        let mana = Answer::Mana(color);
                        let can_pay = enabled
                            && self.prompt.as_ref().is_some_and(|prompt| {
                                self.start.player.is_some_and(|player| {
                                    prompt.kind.accepts(&mana, &prompt.view, player)
                                })
                            });
                        let label = format!("{} ×{}", color.symbol(), local.mana[index]);
                        if ui.add_enabled(can_pay, egui::Button::new(label)).clicked() {
                            *answer = Some(mana);
                        }
                    }
                }
            }
            ui.add_enabled_ui(enabled, |ui| {
                ui.menu_button("Auto-pass", |ui| {
                    for skip in PlayerAction::SKIPS {
                        if ui.button(skip.label()).clicked() {
                            *action = Some(MatchAction::Player(skip));
                            ui.close();
                        }
                    }
                });
                if ui.button(PlayerAction::CancelSkip.label()).clicked() {
                    *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
                }
                let hold = if self.holding {
                    PlayerAction::ReleasePriority
                } else {
                    PlayerAction::HoldPriority
                };
                if ui
                    .add_enabled(priority, egui::Button::new(hold.label()))
                    .clicked()
                {
                    *action = Some(MatchAction::Player(hold));
                }
                ui.menu_button("Game actions", |ui| {
                    let undo = priority
                        && view.stack.is_empty()
                        && local.is_some_and(|entry| entry.undo_available);
                    if ui
                        .add_enabled(undo, egui::Button::new(PlayerAction::Undo.label()))
                        .clicked()
                    {
                        *action = Some(MatchAction::Player(PlayerAction::Undo));
                        ui.close();
                    }
                    if view.rollback_allowed && local.is_some_and(|entry| entry.priority) {
                        for (turns, label) in [
                            "Current turn",
                            "Previous turn",
                            "Two turns back",
                            "Three turns back",
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if ui.button(format!("Rollback · {label}")).clicked() {
                                self.confirmation = Some(PlayerAction::Rollback(turns as i32));
                                ui.close();
                            }
                        }
                    }
                    if ui.button(PlayerAction::Concede.label()).clicked() {
                        self.confirmation = Some(PlayerAction::Concede);
                        ui.close();
                    }
                });
            });
        });
    }

    fn show_chat(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<MatchAction>) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.log_selected, false, "Chat");
            ui.selectable_value(&mut self.log_selected, true, "Game log");
        });
        if !self.chat_enabled {
            ui.weak("Match chat unavailable.");
            return;
        }
        if !self.log_selected {
            let input = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut self.chat_input)
                    .char_limit(500)
                    .hint_text("Message"),
            );
            if ui.input(|state| state.key_pressed(Key::F12)) {
                input.request_focus();
            }
            let send = ui
                .add_enabled(
                    !busy && !self.chat_input.trim().is_empty(),
                    egui::Button::new("Send"),
                )
                .clicked();
            let enter = input.lost_focus() && ui.input(|state| state.key_pressed(Key::Enter));
            if (send || enter) && !self.chat_input.trim().is_empty() && !busy {
                *action = Some(MatchAction::Chat(self.chat_input.clone()));
                input.request_focus();
            }
        }
        let entries = if self.log_selected {
            &self.log
        } else {
            &self.chat
        };
        egui::ScrollArea::vertical()
            .id_salt(("match-activity-scroll", self.log_selected))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for entry in entries {
                    if entry.sender.is_empty() || self.log_selected {
                        ui.label(&entry.message);
                    } else {
                        ui.label(format!("{} · {}", entry.sender, entry.message));
                    }
                }
            });
    }

    fn show_dialogs(&mut self, context: &egui::Context, action: &mut Option<MatchAction>) {
        if let Some(settings) = &mut self.settings {
            let response = egui::Modal::new(egui::Id::new("phase-stops")).show(context, |ui| {
                ui.heading("Phase stops and priority");
                egui::ScrollArea::vertical()
                    .max_height(485.0)
                    .show(ui, |ui| {
                        egui::Grid::new("stop-grid").striped(true).show(ui, |ui| {
                            ui.label("Step");
                            ui.strong("Your turn");
                            ui.strong("Opponents’ turns");
                            ui.end_row();
                            for (index, (label, _)) in STOPS.into_iter().enumerate() {
                                ui.label(label);
                                ui.checkbox(&mut settings.own_turn[index], "");
                                ui.checkbox(&mut settings.opponent_turn[index], "");
                                ui.end_row();
                            }
                        });
                        ui.separator();
                        ui.checkbox(
                            &mut settings.all_end_steps,
                            "End-step auto-pass stops on any turn",
                        );
                        ui.checkbox(
                            &mut settings.all_main_steps,
                            "Main-step auto-pass stops on any turn",
                        );
                        ui.checkbox(&mut settings.stop_attackers, "Stop for available attackers");
                        ui.checkbox(
                            &mut settings.stop_blockers,
                            "Stop when attacked with possible blockers",
                        );
                        ui.checkbox(
                            &mut settings.stop_no_blockers,
                            "Stop when attacked with no blockers",
                        );
                        ui.checkbox(
                            &mut settings.stop_new_stack,
                            "Stop auto-pass when an object joins the stack",
                        );
                        ui.checkbox(&mut settings.pass_after_cast, "Pass after casting a spell");
                        ui.checkbox(
                            &mut settings.pass_after_activation,
                            "Pass after activating an ability",
                        );
                        ui.checkbox(
                            &mut settings.confirm_mana_loss,
                            "Confirm before losing unspent mana",
                        );
                        ui.checkbox(
                            &mut settings.automatic_mana,
                            "Use mana from the pool automatically",
                        );
                        ui.checkbox(
                            &mut settings.restricted_mana,
                            "Restrict automatic use of mana already in the pool",
                        );
                        ui.checkbox(
                            &mut settings.first_mana_ability,
                            "Choose the first mana ability when tapping lands",
                        );
                        ui.checkbox(
                            &mut settings.auto_order_triggers,
                            "Automatically order identical triggers",
                        );
                        ui.checkbox(
                            &mut settings.remember_replacements,
                            "Reuse replacement choices for the same card",
                        );
                    });
                ui.horizontal(|ui| (ui.button("Apply").clicked(), ui.button("Cancel").clicked()))
                    .inner
            });
            if response.inner.0 {
                *action = Some(MatchAction::Preferences(*settings));
            }
            if response.inner.0 || response.inner.1 || response.should_close() {
                self.settings = None;
            }
        }
        if let Some(command) = self.confirmation {
            let response =
                egui::Modal::new(egui::Id::new("confirm-game-action")).show(context, |ui| {
                    ui.heading(command.label());
                    let message = match command {
                        PlayerAction::Rollback(0) => {
                            "Ask the table to return to the start of the current turn?".into()
                        }
                        PlayerAction::Rollback(turns) => format!(
                            "Ask the table to return to the start of the turn {turns} turns ago?"
                        ),
                        _ => "XMage will record this game as a loss.".into(),
                    };
                    ui.label(message);
                    ui.horizontal(|ui| {
                        (
                            ui.button("Confirm").clicked(),
                            ui.button("Cancel").clicked(),
                        )
                    })
                    .inner
                });
            if response.inner.0 {
                *action = Some(MatchAction::Player(command));
            }
            if response.inner.0 || response.inner.1 || response.should_close() {
                self.confirmation = None;
            }
        } else if let Some(error) = &self.error {
            let response = egui::Modal::new(egui::Id::new("game-error")).show(context, |ui| {
                ui.heading("XMage reported a game error");
                ui.label(
                    "The server hit an error while running this game. \
                     Copy the report to send it to the server's operators.",
                );
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(error).monospace()).selectable(true));
                    });
                ui.horizontal(|ui| {
                    (
                        ui.button("Copy report").clicked(),
                        ui.button("Close").clicked(),
                    )
                })
                .inner
            });
            if response.inner.0 {
                context.copy_text(self.error_report(error));
            }
            if response.inner.1 || response.should_close() {
                self.error = None;
            }
        } else if let Some(message) = self.messages.front() {
            let response = egui::Modal::new(egui::Id::new("game-message")).show(context, |ui| {
                ui.heading("Game message");
                ui.label(message);
                ui.button("OK").clicked()
            });
            if response.inner || response.should_close() {
                self.messages.pop_front();
            }
        } else if let Some(result) = self.result.as_ref().filter(|_| self.result_open) {
            let response = egui::Modal::new(egui::Id::new("game-result")).show(context, |ui| {
                let heading = RichText::new(if result.game_info.is_empty() {
                    "Game over"
                } else {
                    &result.game_info
                })
                .heading();
                ui.label(if result.won {
                    heading.color(Color32::from_rgb(126, 204, 148))
                } else {
                    heading
                });
                if !result.match_info.is_empty() {
                    ui.strong(&result.match_info);
                }
                if !result.additional_info.is_empty() {
                    ui.label(&result.additional_info);
                }
                ui.horizontal_wrapped(|ui| {
                    if result.wins_needed > 0 {
                        ui.label(format!(
                            "Your wins · {} of {}",
                            result.wins, result.wins_needed
                        ));
                    }
                    if let Some(duration) = result.duration {
                        let seconds = duration.as_secs();
                        ui.label(format!(
                            "Game length · {}:{:02}",
                            seconds / 60,
                            seconds % 60
                        ));
                    }
                });
                egui::Grid::new("game-result-players")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Player");
                        ui.strong("Life");
                        ui.strong("Match wins");
                        ui.end_row();
                        for player in &result.players {
                            let mut name = if player.local {
                                format!("{} (you)", player.name)
                            } else {
                                player.name.clone()
                            };
                            if player.left {
                                name.push_str(" · left");
                            }
                            ui.label(name);
                            ui.label(player.life.to_string());
                            ui.label(player.wins.to_string());
                            ui.end_row();
                        }
                    });
                ui.button("Close").clicked()
            });
            if response.inner || response.should_close() {
                self.result_open = false;
            }
        }
    }

    fn show_card_list(&mut self, context: &egui::Context) {
        let Some(list) = &self.card_list else {
            return;
        };
        let mut open = true;
        egui::Window::new(&list.title)
            .id(egui::Id::new("match-card-list"))
            .open(&mut open)
            .collapsible(false)
            .default_width(320.0)
            .show(context, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(440.0)
                    .show(ui, |ui| {
                        for section in &list.sections {
                            ui.strong(format!("{} · {}", section.label, section.total()));
                            if section.cards.is_empty() {
                                ui.weak("No cards");
                            }
                            for card in &section.cards {
                                ui.label(format!("{} × {}", card.copies, card.name))
                                    .on_hover_text(format!("[{}:{}]", card.set, card.number));
                            }
                            ui.add_space(6.0);
                        }
                    });
            });
        if !open {
            self.card_list = None;
        }
    }
}

impl Prompt {
    fn new(id: i64, kind: GamePrompt, view: Arc<GameView>) -> Self {
        let amounts = match &kind {
            GamePrompt::Amount { range, .. } => vec![range.initial],
            GamePrompt::MultiAmount { amounts, .. } => {
                amounts.iter().map(|amount| amount.initial).collect()
            }
            _ => Vec::new(),
        };
        Self {
            id,
            kind,
            view,
            amounts,
            search: String::new(),
        }
    }

    fn message(&self) -> &str {
        match &self.kind {
            GamePrompt::StartingPlayer(_) => "Choose who plays first",
            GamePrompt::MultiAmount { .. } => "Assign amounts",
            GamePrompt::Mulligan(message)
            | GamePrompt::Other(message)
            | GamePrompt::Question { message, .. }
            | GamePrompt::Target { message, .. }
            | GamePrompt::Select { message, .. }
            | GamePrompt::Mana { message, .. }
            | GamePrompt::Ability { message, .. }
            | GamePrompt::Choice { message, .. }
            | GamePrompt::Pile { message, .. }
            | GamePrompt::Amount { message, .. } => message,
        }
    }

    fn confirm_key(&self) -> Option<Answer> {
        match &self.kind {
            GamePrompt::Select { .. } => Some(Answer::Boolean(false)),
            GamePrompt::Question { yes, .. } if yes == "Yes" || yes == "OK" => {
                Some(Answer::Boolean(true))
            }
            GamePrompt::Mana { confirm: true, .. } => Some(Answer::Boolean(true)),
            _ => None,
        }
    }

    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        player: Uuid,
        enabled: bool,
        answer: &mut Option<Answer>,
        draw: &mut CardDraw<'_>,
        width: f32,
    ) {
        ui.add_enabled_ui(enabled, |ui| match &self.kind {
            GamePrompt::StartingPlayer(targets) => {
                ui.horizontal_wrapped(|ui| {
                    for seat in &self.view.players {
                        if targets.contains(&seat.id) {
                            let label = if seat.id == player {
                                "Play first".to_owned()
                            } else if self.view.players.len() == 2 {
                                "Draw first".to_owned()
                            } else {
                                format!("{} plays first", seat.name)
                            };
                            respond(ui, label, Answer::Choose(seat.id), answer);
                        }
                    }
                });
            }
            GamePrompt::Mulligan(_) => {
                ui.horizontal(|ui| {
                    respond(ui, "Keep hand", Answer::Boolean(false), answer);
                    respond(ui, "Mulligan", Answer::Boolean(true), answer);
                });
            }
            GamePrompt::Question { yes, no, .. } => {
                ui.horizontal_wrapped(|ui| {
                    respond(ui, yes, Answer::Boolean(true), answer);
                    respond(ui, no, Answer::Boolean(false), answer);
                });
            }
            GamePrompt::Target {
                targets,
                cards,
                required,
                ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    for seat in &self.view.players {
                        if targets.contains(&seat.id) {
                            respond(ui, &seat.name, Answer::Choose(seat.id), answer);
                        }
                    }
                    for card in cards {
                        let look = Look {
                            selectable: targets.contains(&card.id),
                            ..Look::default()
                        };
                        if draw.card(ui, card, width, look) {
                            *answer = Some(Answer::Choose(card.id));
                        }
                    }
                    if !required {
                        respond(ui, "Done", Answer::Boolean(false), answer);
                    }
                });
            }
            GamePrompt::Select {
                special, combat, ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    respond(
                        ui,
                        if combat.is_some() {
                            "Confirm combat choices"
                        } else {
                            "Pass priority"
                        },
                        Answer::Boolean(false),
                        answer,
                    );
                    if let Some(label) = special {
                        respond(ui, label, Answer::Text(Some("special".into())), answer);
                    }
                });
            }
            GamePrompt::Mana { confirm, .. } => {
                ui.horizontal_wrapped(|ui| {
                    if *confirm {
                        respond(ui, "Confirm", Answer::Boolean(true), answer);
                    }
                    if self.view.special {
                        respond(
                            ui,
                            "Special action",
                            Answer::Text(Some("special".into())),
                            answer,
                        );
                    }
                    respond(ui, "Cancel payment", Answer::Boolean(false), answer);
                });
            }
            GamePrompt::Ability { choices, .. } => {
                for (id, label) in choices {
                    respond(ui, label, Answer::Choose(*id), answer);
                }
                respond(ui, "Cancel", Answer::Boolean(false), answer);
            }
            GamePrompt::Choice {
                choices, required, ..
            } => {
                if choices.len() > 8 {
                    ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Find a choice"));
                }
                let search = self.search.to_lowercase();
                ui.horizontal_wrapped(|ui| {
                    for (key, label) in choices {
                        if search.is_empty() || label.to_lowercase().contains(&search) {
                            respond(ui, label, Answer::Text(Some(key.clone())), answer);
                        }
                    }
                });
                if !required {
                    respond(ui, "Cancel", Answer::Text(None), answer);
                }
            }
            GamePrompt::Pile { piles, .. } => {
                for (index, cards) in piles.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            respond(
                                ui,
                                format!("Pile {}", index + 1),
                                Answer::Boolean(index == 0),
                                answer,
                            );
                            for card in cards {
                                draw.card(ui, card, width, Look::default());
                            }
                        });
                    });
                }
            }
            GamePrompt::Amount { range, .. } => {
                amount_field(ui, range, &mut self.amounts[0]);
                respond(ui, "Confirm", Answer::Integer(self.amounts[0]), answer);
                respond(ui, "Cancel", Answer::Boolean(false), answer);
            }
            GamePrompt::MultiAmount { range, amounts } => {
                for (amount, value) in amounts.iter().zip(&mut self.amounts) {
                    amount_field(ui, amount, value);
                }
                let total: i64 = self.amounts.iter().map(|value| i64::from(*value)).sum();
                ui.label(format!(
                    "Total {total} · allowed {}–{}",
                    range.min, range.max
                ));
                let valid = (i64::from(range.min)..=i64::from(range.max)).contains(&total);
                if ui
                    .add_enabled(valid, egui::Button::new("Confirm"))
                    .clicked()
                {
                    *answer = Some(Answer::Text(Some(
                        self.amounts
                            .iter()
                            .map(i32::to_string)
                            .collect::<Vec<_>>()
                            .join(" "),
                    )));
                }
                respond(ui, "Cancel", Answer::Boolean(false), answer);
            }
            GamePrompt::Other(_) => {
                ui.weak("This XMage prompt is unavailable in the Rust client.");
            }
        });
    }
}

struct BoardInteraction<'a> {
    player: Option<Uuid>,
    answer: &'a mut Option<Answer>,
    prompt: Option<&'a Prompt>,
    draw: CardDraw<'a>,
    width: f32,
    attackers: &'a HashSet<Uuid>,
    blockers: &'a HashSet<Uuid>,
    now: f64,
    life: &'a HashMap<Uuid, LifeMark>,
    deck_views: bool,
    deck_request: Option<PlayerAction>,
}

impl BoardInteraction<'_> {
    /// Draws every seat in its fixed region, fitting each seat's cards so nothing scrolls.
    fn seats(&mut self, ui: &mut egui::Ui, view: &GameView, local: Option<&GamePlayer>) {
        let mut seats: Vec<_> = view
            .players
            .iter()
            .filter(|entry| Some(entry.id) != self.player)
            .collect();
        seats.extend(local);
        // The local player, or the last seat for a spectator, sits at the bottom; seats above
        // are mirrored so every player's lands face their own edge.
        let bottom = seats.len().saturating_sub(1);
        let area = ui.available_rect_before_wrap();
        let regions = board::seat_regions(area, seats.len(), 10.0);
        let (attackers, blockers) = (self.attackers, self.blockers);
        let role =
            |id: Uuid| u8::from(attackers.contains(&id)) + 2 * u8::from(blockers.contains(&id));
        let mut smallest = f32::INFINITY;
        for (index, (seat, region)) in seats.iter().zip(&regions).enumerate() {
            let top = index != bottom;
            let open: Vec<usize> = self
                .open_zones(ui.ctx(), seat)
                .iter()
                .map(|(_, cards)| cards.len())
                .collect();
            let width = board::fit_width(region.size(), |width, area| {
                board::seat_height(width, area, seat, top, &open, &role)
            });
            smallest = smallest.min(width);
            self.width = width;
            let painter = ui.painter();
            painter.rect_filled(*region, 14.0_f32, Color32::from_black_alpha(70));
            painter.rect_stroke(
                *region,
                14.0_f32,
                egui::Stroke::new(
                    1.0_f32,
                    if seat.active {
                        theme::ACCENT.gamma_multiply(0.5)
                    } else {
                        Color32::from_white_alpha(18)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            // Each player's name sits at their own edge of the table.
            let layout = if top {
                egui::Layout::top_down(egui::Align::Min)
            } else {
                egui::Layout::bottom_up(egui::Align::Min)
            };
            let mut seat_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(region.shrink(board::SEAT_MARGIN))
                    .layout(layout)
                    .id_salt(("seat", seat.id)),
            );
            seat_ui.set_clip_rect(region.intersect(ui.clip_rect()));
            self.battlefield(&mut seat_ui, seat, top);
        }
        ui.allocate_rect(area, egui::Sense::hover());
        if smallest.is_finite() {
            self.width = smallest;
        }
    }

    /// The right column under the chat: the stack, newest first, then revealed and looked-at
    /// cards, sized to fit the column.
    fn stack_column(&mut self, ui: &mut egui::Ui, view: &GameView) {
        let mut sections: Vec<(String, Vec<&GameCard>)> = vec![(
            format!("STACK · {}", view.stack.len()),
            view.stack.iter().rev().collect(),
        )];
        for zone in &view.zones {
            let label = if zone.label.is_empty() {
                "Visible cards"
            } else {
                &zone.label
            };
            sections.push((label.to_uppercase(), zone.cards.iter().collect()));
        }
        let counts: Vec<usize> = sections.iter().map(|(_, cards)| cards.len()).collect();
        let width = board::fit_sections(
            ui.available_size() - egui::vec2(0.0, 8.0),
            &counts,
            30.0,
            150.0,
        );
        for (index, (title, cards)) in sections.into_iter().enumerate() {
            ui.label(RichText::new(title).small().strong().color(theme::MUTED));
            if cards.is_empty() && index == 0 {
                ui.weak("Nothing on the stack");
            }
            self.cards(ui, cards, false, width);
            ui.add_space(6.0);
        }
    }

    fn legal(&self, id: Uuid) -> bool {
        match (self.prompt, self.player) {
            (Some(prompt), Some(player)) => {
                prompt
                    .kind
                    .accepts(&Answer::Choose(id), &prompt.view, player)
            }
            _ => false,
        }
    }

    fn look(&self, card: &GameCard, battlefield: bool) -> Look {
        Look {
            selectable: self.legal(card.id),
            attacking: self.attackers.contains(&card.id),
            blocking: self.blockers.contains(&card.id),
            battlefield,
        }
    }

    /// Cards in wrapped rows, bottom-aligned so tapped cards keep their bottom edge.
    fn cards<'card>(
        &mut self,
        ui: &mut egui::Ui,
        cards: impl IntoIterator<Item = &'card GameCard>,
        battlefield: bool,
        width: f32,
    ) {
        let cards: Vec<_> = cards.into_iter().collect();
        let sizes: Vec<_> = cards
            .iter()
            .map(|card| board::slot_size(width, battlefield && card.tapped))
            .collect();
        let rects = board::flow(ui, &sizes, egui::vec2(8.0, 10.0));
        for (card, rect) in cards.into_iter().zip(rects) {
            let look = self.look(card, battlefield);
            if self.draw.card_at(ui, rect, card, look) {
                *self.answer = Some(Answer::Choose(card.id));
            }
        }
    }

    /// One seat inside its region. A top seat reads down from its name; the bottom seat reads up
    /// from its name, so lands face each player's edge and creatures meet in the middle.
    fn battlefield(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, top: bool) {
        let local = Some(seat.id) == self.player;
        self.seat_header(ui, seat, local);
        self.zone_toggles(ui, seat);
        for (label, cards) in self.open_zones(ui.ctx(), seat) {
            ui.label(
                RichText::new(label.to_uppercase())
                    .small()
                    .strong()
                    .color(theme::MUTED),
            );
            let width = self.width * board::ZONE_SCALE;
            self.cards(ui, cards, false, width);
        }
        self.permanents(ui, seat, top);
    }

    fn seat_header(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, local: bool) {
        let ring = if seat.priority {
            theme::WARNING
        } else if seat.active {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        let mark = self.life.get(&seat.id).copied();
        let player = ui.horizontal(|ui| {
            // An avatar disc with the player's initial, ringed for the turn or priority.
            let (disc, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
            let painter = ui.painter().clone();
            if seat.active || seat.priority {
                painter.circle_filled(disc.center(), 22.0, ring.gamma_multiply(0.16));
            }
            painter.circle_filled(disc.center(), 18.0, theme::RAISED);
            painter.circle_stroke(disc.center(), 18.0, egui::Stroke::new(2.0_f32, ring));
            let initial: String = seat
                .name
                .chars()
                .take(1)
                .flat_map(char::to_uppercase)
                .collect();
            painter.text(
                disc.center(),
                egui::Align2::CENTER_CENTER,
                initial,
                egui::FontId::proportional(17.0),
                theme::TEXT,
            );

            // The life total glows red or green when it changes and shows the change rising.
            let (life, _) = ui.allocate_exact_size(egui::vec2(58.0, 40.0), egui::Sense::hover());
            let elapsed = mark.map_or(f64::INFINITY, |mark| self.now - mark.at);
            let glow = 1.0 - theme::ease_in(elapsed, LIFE_FLASH_SECONDS);
            let change = mark.map_or(0, |mark| mark.change);
            let tone = if change < 0 {
                theme::DANGER
            } else {
                theme::ACCENT
            };
            painter.text(
                life.left_center(),
                egui::Align2::LEFT_CENTER,
                seat.life.to_string(),
                egui::FontId::proportional(28.0),
                theme::mix(theme::TEXT, tone, glow),
            );
            if glow > 0.0 && change != 0 {
                let rise = 1.0 - glow;
                painter.text(
                    life.right_top() + egui::vec2(-4.0, 6.0 - 16.0 * rise),
                    egui::Align2::RIGHT_TOP,
                    format!("{change:+}"),
                    egui::FontId::proportional(15.0),
                    tone.gamma_multiply(glow),
                );
            }

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    RichText::new(if local { "You" } else { &seat.name })
                        .strong()
                        .size(15.0)
                        .color(theme::TEXT),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    theme::pill(ui, format!("{} library", seat.library_count), theme::MUTED);
                    theme::pill(ui, format!("{} hand", seat.hand_count), theme::MUTED);
                    if seat.clock > 0 {
                        theme::pill(
                            ui,
                            format!("{}:{:02}", seat.clock / 60, seat.clock % 60),
                            if seat.priority {
                                theme::WARNING
                            } else {
                                theme::MUTED
                            },
                        );
                    }
                    if seat.priority {
                        theme::pill(ui, "Priority", theme::WARNING);
                    }
                });
            });
            // XMage answers deck requests for the player's own seat and computers only.
            if self.deck_views && (local || !seat.human) {
                ui.menu_button("Deck", |ui| {
                    for request in [
                        PlayerAction::ViewDeck(seat.id),
                        PlayerAction::ViewSideboard(seat.id),
                    ] {
                        if ui.button(request.label()).clicked() {
                            self.deck_request = Some(request);
                            ui.close();
                        }
                    }
                });
            }
        });
        // Arrows that attack or target a player point at the avatar and life total.
        self.draw
            .positions
            .players
            .insert(seat.id, player.response.rect);
    }

    fn permanents(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, top: bool) {
        if seat.battlefield.is_empty() {
            ui.weak("No permanents");
            return;
        }
        let role = |id: Uuid| {
            if self.attackers.contains(&id) {
                1
            } else if self.blockers.contains(&id) {
                2
            } else {
                0
            }
        };
        let mut rows = board::rows(seat, top, role);
        // A bottom seat is laid out from its edge upward, so its rows come in reverse.
        if !top {
            rows.reverse();
        }
        let width = self.width;
        for row in rows {
            let sizes: Vec<_> = row
                .iter()
                .map(|slot| board::slot_rects(slot, width).0)
                .collect();
            let areas = board::flow(ui, &sizes, egui::vec2(10.0, 10.0));
            ui.add_space(4.0);
            for (slot, area) in row.iter().zip(areas) {
                let looks: Vec<_> = slot
                    .attachments
                    .iter()
                    .chain(&slot.pile)
                    .map(|card| (card.id, self.look(card, true)))
                    .collect();
                let look = |card: &GameCard| {
                    looks
                        .iter()
                        .find(|(id, _)| *id == card.id)
                        .map_or_else(Look::default, |(_, look)| *look)
                };
                if let Some(id) = self.draw.slot_at(ui, area, slot, width, look) {
                    *self.answer = Some(Answer::Choose(id));
                }
            }
        }
    }

    fn zones(seat: &GamePlayer) -> Vec<(&'static str, &[GameCard])> {
        let mut zones: Vec<(&'static str, &[GameCard])> =
            vec![("Graveyard", &seat.graveyard), ("Exile", &seat.exile)];
        if !seat.command.is_empty() {
            zones.push(("Command", &seat.command));
        }
        zones
    }

    /// The zones to show open: those the player opened, and any holding a legal choice.
    fn open_zones<'seat>(
        &self,
        context: &egui::Context,
        seat: &'seat GamePlayer,
    ) -> Vec<(&'static str, &'seat [GameCard])> {
        Self::zones(seat)
            .into_iter()
            .filter(|(label, cards)| {
                let opened = context.data(|data| {
                    data.get_temp::<bool>(zone_id(seat.id, label))
                        .unwrap_or(false)
                });
                !cards.is_empty() && (opened || cards.iter().any(|card| self.legal(card.id)))
            })
            .collect()
    }

    fn zone_toggles(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (label, cards) in Self::zones(seat) {
                let id = zone_id(seat.id, label);
                let opened = ui
                    .ctx()
                    .data(|data| data.get_temp::<bool>(id).unwrap_or(false));
                let toggle = ui.add_enabled(
                    !cards.is_empty(),
                    egui::Button::new(RichText::new(format!("{label} · {}", cards.len())).small())
                        .selected(opened)
                        .corner_radius(99),
                );
                if toggle.clicked() {
                    ui.ctx().data_mut(|data| data.insert_temp(id, !opened));
                }
            }
        });
    }
}

fn zone_id(seat: Uuid, label: &str) -> egui::Id {
    egui::Id::new(("seat-zone", seat, label))
}

fn respond(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    value: Answer,
    answer: &mut Option<Answer>,
) {
    let label = label.into();
    if !label.text().is_empty() && ui.button(label).clicked() {
        *answer = Some(value);
    }
}

fn amount_field(ui: &mut egui::Ui, amount: &Amount, value: &mut i32) {
    ui.horizontal(|ui| {
        ui.label(&amount.label);
        ui.add(egui::DragValue::new(value).range(amount.min..=amount.max));
    });
}

/// The turn's steps as a track with a highlight that slides to the current step.
fn phase_strip(ui: &mut egui::Ui, step: &str) {
    const STEPS: [(&str, &str); 11] = [
        ("UNTAP", "Untap"),
        ("UPKEEP", "Upkeep"),
        ("DRAW", "Draw"),
        ("PRECOMBAT_MAIN", "Main 1"),
        ("BEGIN_COMBAT", "Combat"),
        ("DECLARE_ATTACKERS", "Attack"),
        ("DECLARE_BLOCKERS", "Block"),
        ("COMBAT_DAMAGE", "Damage"),
        ("END_COMBAT", "End combat"),
        ("POSTCOMBAT_MAIN", "Main 2"),
        ("END_TURN", "End"),
    ];
    let displayed = match step {
        "FIRST_COMBAT_DAMAGE" => "COMBAT_DAMAGE",
        "CLEANUP" => "END_TURN",
        other => other,
    };
    let font = egui::FontId::proportional(12.5);
    let galleys: Vec<_> = STEPS
        .iter()
        .map(|(_, label)| {
            // Laid out without a colour, so each label takes the colour it is painted with.
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let padding = egui::vec2(10.0, 4.0);
    let size = egui::vec2(
        galleys
            .iter()
            .map(|galley| galley.size().x + padding.x * 2.0)
            .sum(),
        galleys[0].size().y + padding.y * 2.0,
    );
    let (track, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(track, 99.0_f32, theme::RAISED);
    let mut left = track.left();
    let mut slots = Vec::with_capacity(STEPS.len());
    for galley in &galleys {
        let width = galley.size().x + padding.x * 2.0;
        slots.push(egui::Rect::from_min_size(
            egui::pos2(left, track.top()),
            egui::vec2(width, track.height()),
        ));
        left += width;
    }
    let current = STEPS.iter().position(|(value, _)| *value == displayed);
    // The highlight slides within the track. Animating its offset from the track's left edge,
    // not its screen position, keeps it settled wherever the row places the track.
    let highlight = current.map(|index| {
        let id = ui.id().with("phase-highlight");
        let offset = ui.ctx().animate_value_with_time(
            id.with("offset"),
            slots[index].left() - track.left(),
            0.25,
        );
        let width = ui
            .ctx()
            .animate_value_with_time(id.with("width"), slots[index].width(), 0.25);
        egui::Rect::from_min_size(
            egui::pos2(track.left() + offset, track.top()),
            egui::vec2(width, track.height()),
        )
    });
    if let Some(pill) = highlight {
        painter.rect_filled(
            pill.expand(2.0),
            99.0_f32,
            theme::ACCENT.gamma_multiply(0.18),
        );
        painter.rect_filled(pill, 99.0_f32, theme::ACCENT);
    }
    // A label turns dark only while the sliding highlight sits under it.
    for (galley, slot) in galleys.into_iter().zip(&slots) {
        let covered = highlight.is_some_and(|pill| pill.contains(slot.center()));
        let color = if covered {
            theme::BACKGROUND
        } else {
            theme::MUTED
        };
        painter.galley(slot.min + padding, galley, color);
    }
}
