use std::collections::VecDeque;
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, RichText};
use uuid::Uuid;

use crate::catalogue::Store;
use crate::game::{
    Amount, Answer, GameCard, GameEvent, GamePlayer, GamePreferences, GamePrompt, GameUpdate,
    GameView, ManaColor, PlayerAction, STOPS, StartedGame, plain_text,
};
use crate::wire::{ChatEvent, RollbackRequest};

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
    ) -> Option<MatchAction> {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(&self.title)
                .on_hover_text(format!("Game {}", self.start.game));
            if !self.watching() && ui.button("Phase stops").clicked() {
                self.settings = Some(preferences);
            }
            ui.toggle_value(&mut self.chat_open, "Chat and log");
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
            self.show_game(ui, &view, busy, &mut action, store);
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Waiting for XMage to initialize the game…");
            });
        }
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
        store: &Store,
    ) {
        let player = self.start.player;
        let local = view.players.iter().find(|entry| Some(entry.id) == player);
        let enabled = player.is_some()
            && !busy
            && !self.ended
            && self.settings.is_none()
            && self.confirmation.is_none()
            && self.rollback.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("Turn {}", view.turn));
            if !view.step.is_empty() {
                ui.label(step_label(&view.step));
            }
            if !view.active_player.is_empty() {
                ui.label(format!("Active · {}", view.active_player));
            }
            if !view.priority_player.is_empty() {
                ui.label(format!("Priority · {}", view.priority_player));
            }
            if let Some(skip) = local.and_then(|entry| entry.skip) {
                ui.strong(format!("Auto-pass · {}", skip.label()));
            }
        });
        phase_strip(ui, &view.step);
        if self.chat_open {
            egui::SidePanel::right("match-activity")
                .resizable(true)
                .default_width(258.0)
                .width_range(195.0..=380.0)
                .show_inside(ui, |ui| self.show_chat(ui, busy, action));
        }

        let mut answer = None;
        if let Some(player_id) = player {
            egui::TopBottomPanel::bottom("match-hand").show_inside(ui, |ui| {
                if let Some(prompt) = &mut self.prompt {
                    ui.label(RichText::new(prompt.message()).strong());
                    egui::ScrollArea::vertical()
                        .id_salt("game-choice")
                        .max_height(155.0)
                        .show(ui, |ui| {
                            prompt.controls(ui, player_id, enabled, &mut answer, store)
                        });
                } else if let Some(status) = &self.status {
                    ui.label(status);
                }
                if self.ended {
                    ui.strong("Game ended");
                }
                self.action_bar(ui, enabled, view, local, &mut answer, action);
                ui.label(format!("Your hand · {}", view.hand.len()));
                egui::ScrollArea::horizontal()
                    .id_salt("game-hand-cards")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let mut board = BoardInteraction {
                                player,
                                answer: &mut answer,
                                prompt: self.prompt.as_ref().filter(|_| enabled),
                                store,
                            };
                            for card in &view.hand {
                                board.card(ui, card);
                            }
                        })
                    });
            });
        } else if let Some(status) = &self.status {
            ui.label(status);
        }

        let mut board = BoardInteraction {
            player,
            answer: &mut answer,
            prompt: self.prompt.as_ref().filter(|_| enabled),
            store,
        };
        egui::ScrollArea::vertical()
            .id_salt("battlefield-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                board.show(ui, view, local);
            });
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
        store: &Store,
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
                        if card_tile(ui, card, targets.contains(&card.id), store) {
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
                                card_tile(ui, card, false, store);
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
    store: &'a Store,
}

impl BoardInteraction<'_> {
    fn show(&mut self, ui: &mut egui::Ui, view: &GameView, local: Option<&GamePlayer>) {
        if !view.stack.is_empty() {
            ui.group(|ui| {
                ui.strong(format!("Stack · {}", view.stack.len()));
                self.cards(ui, view.stack.iter().rev());
            });
        }
        if !view.combat.is_empty() {
            ui.group(|ui| {
                ui.strong("Combat");
                for (index, group) in view.combat.iter().enumerate() {
                    ui.push_id(("combat", index), |ui| {
                        ui.label(format!("Attacking {}", group.defender));
                        self.cards(ui, &group.attackers);
                        if group.blocked {
                            ui.weak("Blocked by");
                            self.cards(ui, &group.blockers);
                        }
                    });
                }
            });
        }
        let mut seats: Vec<_> = view
            .players
            .iter()
            .filter(|entry| Some(entry.id) != self.player)
            .collect();
        seats.extend(local);
        if seats.len() > 2 && ui.available_width() >= 660.0 {
            for row in seats.chunks(2) {
                ui.columns(2, |columns| {
                    for (column, seat) in columns.iter_mut().zip(row) {
                        self.battlefield(column, seat);
                    }
                });
            }
        } else {
            for seat in seats {
                self.battlefield(ui, seat);
            }
        }
        for (index, zone) in view.zones.iter().enumerate() {
            ui.push_id(("visible-zone", index), |ui| {
                self.zone(
                    ui,
                    if zone.label.is_empty() {
                        "Visible cards"
                    } else {
                        &zone.label
                    },
                    &zone.cards,
                );
            });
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

    fn card(&mut self, ui: &mut egui::Ui, card: &GameCard) {
        if card_tile(ui, card, self.legal(card.id), self.store) {
            *self.answer = Some(Answer::Choose(card.id));
        }
    }

    fn cards<'card>(
        &mut self,
        ui: &mut egui::Ui,
        cards: impl IntoIterator<Item = &'card GameCard>,
    ) {
        let cards: Vec<_> = cards.into_iter().collect();
        let spacing = ui.spacing().item_spacing.x;
        let columns = ((ui.available_width() + spacing) / (TAPPED_CARD_WIDTH + spacing))
            .floor()
            .max(1.0) as usize;
        for row in cards.chunks(columns) {
            ui.horizontal_top(|ui| {
                for card in row {
                    self.card(ui, card);
                }
            });
        }
    }

    fn battlefield(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        let local = Some(seat.id) == self.player;
        ui.push_id(seat.id, |ui| {
            egui::Frame::new()
                .fill(if local {
                    Color32::from_rgb(24, 44, 36)
                } else {
                    Color32::from_rgb(26, 35, 33)
                })
                .corner_radius(6)
                .inner_margin(9)
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 18.0).max(100.0));
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(if local { "You" } else { &seat.name });
                        ui.label(format!("{} life", seat.life));
                        ui.label(format!(
                            "{} library · {} hand",
                            seat.library_count, seat.hand_count
                        ));
                        if seat.clock > 0 {
                            ui.weak(format!("{}:{:02}", seat.clock / 60, seat.clock % 60));
                        }
                        if seat.active {
                            ui.weak("Turn");
                        }
                        if seat.priority {
                            ui.strong("Priority");
                        }
                    });
                    if seat.battlefield.is_empty() {
                        ui.weak("No permanents");
                    } else {
                        for (label, lands) in [("Permanents", false), ("Lands", true)] {
                            let cards = seat
                                .battlefield
                                .iter()
                                .filter(|card| {
                                    card.types.split_whitespace().any(|kind| kind == "LAND")
                                        == lands
                                })
                                .collect::<Vec<_>>();
                            if !cards.is_empty() {
                                ui.weak(label);
                                self.cards(ui, cards);
                            }
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        self.zone(ui, "Graveyard", &seat.graveyard);
                        self.zone(ui, "Exile", &seat.exile);
                        if !seat.command.is_empty() {
                            self.zone(ui, "Command", &seat.command);
                        }
                    });
                });
            ui.add_space(5.0);
        });
    }

    fn zone(&mut self, ui: &mut egui::Ui, label: &str, cards: &[GameCard]) {
        let selecting = cards.iter().any(|card| self.legal(card.id));
        ui.push_id(label, |ui| {
            let mut show_cards = |ui: &mut egui::Ui| self.cards(ui, cards);
            if selecting {
                ui.strong(label);
                show_cards(ui);
            } else {
                ui.collapsing(format!("{label} · {}", cards.len()), show_cards);
            }
        });
    }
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

const TAPPED_CARD_WIDTH: f32 = 118.0;

fn card_tile(ui: &mut egui::Ui, card: &GameCard, selectable: bool, store: &Store) -> bool {
    let size = if card.tapped {
        egui::vec2(TAPPED_CARD_WIDTH, 62.0)
    } else {
        egui::vec2(100.0, 80.0)
    };
    let sense = if selectable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui
        .push_id(card.id, |ui| ui.allocate_exact_size(size, sense))
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, selectable, &card.name)
    });
    let background = if selectable && response.hovered() {
        Color32::from_rgb(59, 112, 84)
    } else if selectable {
        Color32::from_rgb(44, 92, 69)
    } else {
        Color32::from_rgb(32, 51, 44)
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 4.0, background);
    let inner = rect.shrink(6.0);
    let color = ui.visuals().strong_text_color();
    let mut title = egui::text::LayoutJob::simple(
        card.name.clone(),
        egui::FontId::proportional(12.0),
        color,
        inner.width(),
    );
    title.wrap.max_rows = 2;
    let title = painter.layout_job(title);
    let detail_y = inner.min.y + title.size().y + 3.0;
    painter.galley(inner.min, title, color);
    let mut labels = [card.stats.as_str(), card.mana.as_str(), "", ""];
    if card.tapped {
        labels[2] = "Tapped";
    }
    if card.summoning_sickness {
        labels[3] = "Summoning sick";
    }
    for (line, label) in labels
        .into_iter()
        .filter(|label| !label.is_empty())
        .enumerate()
    {
        let y = detail_y + 12.0 * line as f32;
        if y + 11.0 > inner.max.y {
            break;
        }
        painter.text(
            egui::pos2(inner.min.x, y),
            egui::Align2::LEFT_TOP,
            label,
            egui::FontId::proportional(11.0),
            color,
        );
    }
    let clicked = selectable && response.clicked();
    let mut detail = format!("{}\n{}\n{}", card.name, card.types, card.rules);
    if !card.set.is_empty() {
        detail.push_str(&format!("\n{} #{}", card.set, card.number));
    }
    if card.damage > 0 {
        detail.push_str(&format!("\n{} damage marked", card.damage));
    }
    for (name, count) in &card.counters {
        detail.push_str(&format!("\n{count} {name}"));
    }
    if card.attached_to.is_some() {
        detail.push_str("\nAttached");
    }
    if !card.targets.is_empty() {
        detail.push_str(&format!("\n{} targets", card.targets.len()));
    }
    response.on_hover_ui(|ui| {
        ui.set_max_width(260.0);
        show_match_art(ui, card, store);
        ui.label(detail.trim());
    });
    clicked
}

#[derive(Clone)]
struct MatchArtwork {
    set: String,
    number: String,
    name: String,
    token: bool,
    texture: Option<egui::TextureHandle>,
}

fn show_match_art(ui: &mut egui::Ui, card: &GameCard, store: &Store) {
    let id = egui::Id::new("match-art-preview");
    let cached = ui.ctx().data_mut(|data| data.get_temp::<MatchArtwork>(id));
    let preview = match cached {
        Some(cached)
            if cached.set == card.set
                && cached.number == card.number
                && cached.name == card.name
                && cached.token == card.token =>
        {
            cached
        }
        _ => {
            let texture = store
                .match_art(&card.set, &card.number, &card.name, card.token)
                .ok()
                .flatten()
                .map(|source| {
                    let image = image::DynamicImage::ImageRgba8(source)
                        .thumbnail(320, 448)
                        .into_rgba8();
                    let size = [image.width() as usize, image.height() as usize];
                    ui.ctx().load_texture(
                        "Match artwork",
                        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                        egui::TextureOptions::LINEAR,
                    )
                });
            let preview = MatchArtwork {
                set: card.set.clone(),
                number: card.number.clone(),
                name: card.name.clone(),
                token: card.token,
                texture,
            };
            ui.ctx()
                .data_mut(|data| data.insert_temp(id, preview.clone()));
            preview
        }
    };
    if let Some(texture) = preview.texture {
        let size = texture.size_vec2();
        let scale = (180.0 / size.x).min(245.0 / size.y).min(1.0);
        ui.image((texture.id(), size * scale));
    }
}

fn phase_strip(ui: &mut egui::Ui, step: &str) {
    let displayed = match step {
        "FIRST_COMBAT_DAMAGE" => "COMBAT_DAMAGE",
        "CLEANUP" => "END_TURN",
        other => other,
    };
    ui.horizontal_wrapped(|ui| {
        for (value, label) in [
            ("UNTAP", "Untap"),
            ("UPKEEP", "Upkeep"),
            ("DRAW", "Draw"),
            ("PRECOMBAT_MAIN", "Main 1"),
            ("BEGIN_COMBAT", "Begin combat"),
            ("DECLARE_ATTACKERS", "Attack"),
            ("DECLARE_BLOCKERS", "Block"),
            ("COMBAT_DAMAGE", "Damage"),
            ("END_COMBAT", "End combat"),
            ("POSTCOMBAT_MAIN", "Main 2"),
            ("END_TURN", "End"),
        ] {
            if value == displayed {
                ui.strong(label);
            } else {
                ui.weak(label);
            }
        }
    });
}

fn step_label(value: &str) -> String {
    value
        .split('_')
        .filter_map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| format!("{first}{}", letters.as_str().to_ascii_lowercase()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}
