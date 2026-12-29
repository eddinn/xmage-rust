//! The table itself: the seats, stack, hand dock, action bar and the effects drawn over them.
use super::*;
use crate::theme::ShowScroll;

/// Leave room for the two-point outside stroke and a clear point before
/// the first row of counts, even when the sidebar's compact gap is only four.
pub(super) fn priority_outline(identity: egui::Rect, counts: Option<egui::Rect>) -> egui::Rect {
    let mut outline = identity.expand(6.0);
    if let Some(counts) = counts {
        outline.max.y = outline
            .bottom()
            .min(counts.top() - 3.0)
            .max(identity.bottom());
    }
    outline
}

/// Where the table's parts go: fixed rectangles that never move or resize while the game runs.
/// The table on the left holds the seats and your dock; the right column the chat and the
/// stack. Only cards move, and they resize to fit their space.
struct TableLayout {
    /// Everything below the top line.
    area: egui::Rect,
    /// The right column: chat, stack and revealed cards.
    column: egui::Rect,
    /// The felt, seats and dock together.
    table: egui::Rect,
    /// Your dock at the bottom of the table, when you play in this game.
    dock: Option<egui::Rect>,
    /// The table above the dock.
    seats_area: egui::Rect,
}

impl TableLayout {
    fn new(area: egui::Rect, playing: bool) -> Self {
        let column = egui::Rect::from_min_max(
            egui::pos2(area.right() - COLUMN_WIDTH, area.top()),
            area.max,
        );
        let table = egui::Rect::from_min_max(
            area.min,
            egui::pos2(column.left() - LAYOUT_GAP, area.bottom()),
        );
        let dock = playing.then(|| {
            // The hand's size grows or shrinks the dock, as stock's hand card size does.
            let hand = crate::sizes::factor(crate::sizes::Area::HandAndStack);
            let height = (table.height() * 0.24 * hand)
                .clamp(150.0 * hand, 250.0 * hand)
                .min(table.height() * 0.45);
            egui::Rect::from_min_max(egui::pos2(table.left(), table.bottom() - height), table.max)
        });
        let seats_area = dock.map_or(table, |dock| {
            egui::Rect::from_min_max(
                table.min,
                egui::pos2(table.right(), dock.top() - LAYOUT_GAP),
            )
        });
        Self {
            area,
            column,
            table,
            dock,
            seats_area,
        }
    }
}

/// What the parts of the table read in one frame.
struct TableFrame<'v> {
    view: &'v GameView,
    /// You, when you play in this game rather than watch it.
    player: Option<Uuid>,
    /// Your seat.
    local: Option<&'v GamePlayer>,
    /// Whether you can answer now: nothing under way and no dialog over the table.
    enabled: bool,
    /// Whether the menus and action buttons answer.
    menus: bool,
    now: f64,
    /// Seconds since this view arrived; none where the clocks stand still.
    clock_elapsed: Option<f64>,
    attackers: HashSet<Uuid>,
    blockers: HashSet<Uuid>,
    seats_area: egui::Rect,
}

/// The cards of one side of each combat group: its attackers or its blockers.
fn combatants(
    view: &GameView,
    side: impl Fn(&crate::game::CombatGroup) -> &Vec<GameCard>,
) -> HashSet<Uuid> {
    view.combat
        .iter()
        .flat_map(side)
        .map(|card| card.id)
        .collect()
}

impl MatchPanel {
    pub(super) fn show_game(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        busy: bool,
        action: &mut Option<MatchAction>,
        store: &Store,
        images: &mut CardImages,
    ) {
        let player = self.start.player;
        let now = ui.ctx().input(|input| input.time);
        let lively = match &self.prompt {
            Some(prompt) if crate::effects::fades() => {
                liveliness(prompt.since.elapsed().as_secs_f32())
            }
            _ => 0.0,
        };
        ui.ctx()
            .data_mut(|data| data.insert_temp(glow_id(), lively));
        if self.drawn_view != self.view_id {
            self.drawn_view = self.view_id;
            self.view_at = now;
        }
        // A step looked back at, a replay and a finished game keep the time they were saved with.
        let running = self.rewind.is_none() && !self.ended;
        let clock_elapsed = running.then_some(now - self.view_at);
        self.motion.begin(now);
        // A step looked back at is no change: the life and counters it had before the game went
        // on would flash, there and on the way back.
        if self.rewind.is_none() {
            self.note_changes(view, now);
        }
        let local = view.players.iter().find(|entry| Some(entry.id) == player);
        let pending = self
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.pending_activation);
        let menus = player.is_some() && !self.ended && !self.local_out();
        let enabled = menus
            && !busy
            && self.settings.is_none()
            && self.confirmation.is_none()
            && self.requests.is_empty();
        // The menus and action buttons stay usable while an answer is out: their items are
        // always the same, each turned off on its own when it can't be used. Dialogs above
        // them are modal and block them anyway.
        let menus = menus && pending.is_none();
        self.top_line(ui, view, busy, menus, local, action);
        ui.add_space(4.0);

        let layout = TableLayout::new(ui.available_rect_before_wrap(), player.is_some());
        theme::paint_felt(ui.painter(), layout.table);
        let frame = TableFrame {
            view,
            player,
            local,
            enabled: enabled && pending.is_none(),
            menus,
            now,
            clock_elapsed,
            attackers: combatants(view, |group| &group.attackers),
            blockers: combatants(view, |group| &group.blockers),
            seats_area: layout.seats_area,
        };
        let seats_area = layout.seats_area;
        let mut positions = self.fresh_positions();
        let mut answer = None;
        self.show_column(
            ui,
            &frame,
            layout.column,
            &mut answer,
            &mut positions,
            store,
            images,
        );
        let hand_rect = match (layout.dock, player) {
            (Some(dock), Some(player_id)) => Some(self.show_dock(
                ui,
                &frame,
                (dock, player_id),
                &mut answer,
                action,
                &mut positions,
                (store, images),
            )),
            _ => None,
        };
        let felt = self.show_board(
            ui,
            &frame,
            hand_rect,
            &mut answer,
            action,
            &mut positions,
            images,
        );
        ui.allocate_rect(layout.area, egui::Sense::hover());
        self.paint_priority_ring(ui, view, &positions);
        // Cards flying to their graveyard or exile.
        if !self.departures.is_empty() && self.rewind.is_none() {
            self.draw_departures(ui, &positions, images);
        }
        if !self.casts.is_empty() && self.rewind.is_none() {
            self.draw_casts(ui, seats_area, images);
        }
        if self.rewind.is_none() && !self.floating.is_empty() {
            self.draw_floating_numbers(ui, &positions, now, seats_area);
        }
        crate::theme::context_menu(&felt, |ui| {
            self.table_menu(ui, view, local, menus, frame.enabled, action)
        });
        if frame.enabled {
            self.ability_menu(ui.ctx(), seats_area, &mut answer);
        }
        self.choice_window(
            ui.ctx(),
            (seats_area, layout.table),
            store,
            images,
            frame.enabled,
            &mut answer,
        );
        // A right-click opens the inspector, which follows the card's state until it is closed.
        let inspected = positions
            .inspected
            .or(self.inspected.as_ref().map(|card| card.id));
        if let Some(id) = inspected
            && let Some(card) = find_card(view, self.prompt.as_ref(), &self.hands, id)
        {
            self.inspected = Some(card.clone());
        }
        self.show_inspector(ui.ctx(), images, seats_area);

        let (youngest_arrow, aiming) = self.draw_arrows(ui, &frame, &positions);
        let reveal_right = self.draw_reveal(ui, view, seats_area, store, images);
        self.draw_drawn_cards(ui, seats_area, images);
        self.draw_instruction(ui, &frame);
        self.draw_turn_banner(ui, seats_area, reveal_right);
        // Choices and results over each player's seat, as MTG Arena announces them.
        if self.rewind.is_none() {
            self.show_announcements(ui.ctx(), &positions, reveal_right);
        }
        self.draw_result_banner(ui, now, seats_area);
        self.keep_drawing(ui, &frame, youngest_arrow, aiming);
        self.keys(ui, &frame, action, &mut answer);
        self.auto_pay_step(&frame, action, &mut answer);
        self.show_recap(ui.ctx(), seats_area);
        if enabled {
            self.send_answer(ui, &frame, answer, action);
        }
    }

    /// Notes what changed since the last view: each player's life, and the damage, power and
    /// toughness and counters that float off each permanent for a moment.
    fn note_changes(&mut self, view: &GameView, now: f64) {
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
        let mut still_here = HashSet::new();
        for card in view.players.iter().flat_map(|seat| &seat.battlefield) {
            still_here.insert(card.id);
            let numbers = CardNumbers {
                damage: card.damage,
                stats: card.stats.clone(),
                counters: card.counters.clone(),
            };
            match self.card_numbers.get(&card.id) {
                Some(before) if *before != numbers && crate::effects::fades() => {
                    for (text, good) in number_changes(before, &numbers) {
                        self.floating.push((card.id, text, good, now));
                    }
                }
                _ => {}
            }
            self.card_numbers.insert(card.id, numbers);
        }
        self.card_numbers.retain(|id, _| still_here.contains(id));
        self.floating
            .retain(|(_, _, _, at)| now - at < crate::effects::seconds(f64::from(FLOAT_SECONDS)));
    }

    /// One fixed line: whose turn it is, the steps, and your priority actions on the right, or
    /// the rewind controls while looking back.
    pub(super) fn top_line(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        busy: bool,
        menus: bool,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let player = self.start.player;
        // The steps' width as last drawn, so the pills before them take only what is left.
        let strip_id = egui::Id::new(("phase-strip-width", self.start.game));
        let strip_width = ui
            .ctx()
            .data(|data| data.get_temp::<f32>(strip_id))
            .unwrap_or(0.0);
        let placed = ui
            .horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                let turn = format!("Turn {}", view.turn);
                let mut pills = vec![(turn, theme::ACCENT)];
                if !view.active_player.is_empty() {
                    pills.push((format!("{}'s turn", view.active_player), theme::TEXT));
                }
                if !view.priority_player.is_empty() {
                    pills.push((
                        format!("Priority · {}", view.priority_player),
                        theme::WARNING,
                    ));
                }
                // Long names are cut to the room the steps leave, the whole on hover.
                let room = ui.available_width() - strip_width - 6.0 - spacing;
                // Spectators also have a status after the steps. Reserve its share before
                // fitting names, then let it use any room the shorter names left over.
                let status = self.status.as_deref().filter(|_| player.is_none());
                let room = room
                    - status.map_or(0.0, |text| {
                        (theme::pill_width(ui, text) + spacing).min(room / (pills.len() + 1) as f32)
                    });
                let each = (room - spacing * (pills.len() - 1) as f32) / pills.len() as f32;
                let whole: f32 = pills
                    .iter()
                    .map(|(text, _)| theme::pill_width(ui, text) + spacing)
                    .sum();
                for (text, color) in &pills {
                    let shown = if whole <= room {
                        text.clone()
                    } else {
                        theme::pill_fitting(ui, text, each.max(60.0))
                    };
                    let pill = theme::pill(ui, &shown, *color);
                    if &shown != text {
                        pill.on_hover_text(text);
                    }
                }
                // Full control, holding priority and auto-pass show on their own buttons, so
                // this line keeps its width and the screen never shifts.
                ui.add_space(6.0);
                let marks = local.map(|entry| StopMarks {
                    preferences: self.preferences,
                    own_turn: entry.name == view.active_player,
                    editable: !busy && menus,
                });
                let strip = ui.scope(|ui| phase_strip(ui, &view.step, marks));
                let width = strip.response.rect.width();
                if (width - strip_width).abs() > 0.5 {
                    ui.ctx().data_mut(|data| data.insert_temp(strip_id, width));
                    ui.ctx().request_discard("the steps were measured");
                }
                if let Some(changed) = strip.inner {
                    *action = Some(MatchAction::Preferences(changed));
                }
                if let Some(status) = status {
                    let shown = theme::pill_fitting(ui, status, ui.available_width());
                    let pill = theme::pill(ui, &shown, theme::MUTED);
                    if shown != status {
                        pill.on_hover_text(status);
                    }
                }
                // Your actions sit at the right end when there's room for them, their width
                // taken from their labels; a narrow window gives them a row of their own
                // instead of overlapping.
                if player.is_some()
                    && self.rewind.is_none()
                    && ui.available_width() >= self.action_bar_width(ui) + 12.0
                {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.action_bar(ui, menus, view, local, action);
                    });
                    true
                } else {
                    false
                }
            })
            .inner;
        // Looking back, the rewind controls take the place of your actions.
        if self.rewind.is_some() {
            self.rewind_controls(ui);
        } else if player.is_some() && !placed {
            // At the right of a line of their own, in the same order as on the status line. A
            // game keeps its room (see `theme::GAME_ROOM`), so one line holds them.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| self.action_bar(ui, menus, view, local, action),
            );
        }
    }

    /// The right column: chat on top, then the stack and revealed cards, as rounded cards.
    #[allow(clippy::too_many_arguments)]
    fn show_column(
        &mut self,
        ui: &mut egui::Ui,
        frame: &TableFrame,
        column: egui::Rect,
        answer: &mut Option<Answer>,
        positions: &mut Positions,
        store: &Store,
        images: &mut CardImages,
    ) {
        let stack_card = if self.chat_open {
            // Room for the tabs, the message box and a few lines of chat even in the game's
            // least room, where 45 % left the messages a sliver under the controls (seen on
            // Windows, 2026-12-09); the stack keeps its own least height below.
            let room = column.height() - LAYOUT_GAP;
            let chat_card = egui::Rect::from_min_size(
                column.min,
                egui::vec2(
                    column.width(),
                    (room * 0.45)
                        .max(CHAT_LEAST)
                        .min(room - STACK_LEAST)
                        .max(150.0),
                ),
            );
            column_card(ui.painter(), chat_card);
            let mut chat_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(chat_card.shrink(12.0))
                    .id_salt("match-chat"),
            );
            chat_ui.set_clip_rect(chat_card.intersect(ui.clip_rect()));
            self.show_chat(&mut chat_ui, store, images);
            egui::Rect::from_min_max(
                egui::pos2(column.left(), chat_card.bottom() + LAYOUT_GAP),
                column.max,
            )
        } else {
            column
        };
        column_card(ui.painter(), stack_card);
        // Your spells rise to the middle of the table, and their card on the stack waits until
        // they come down to it; permanents fresh from the stack glide down from it.
        let centre = cast_centre(frame.seats_area);
        let mut cast_hidden = HashSet::new();
        let (rise, hold) = (
            crate::effects::seconds_f32(CAST_RISE_SECONDS),
            crate::effects::seconds_f32(CAST_HOLD_SECONDS),
        );
        for flight in &mut self.casts {
            let age = flight.start.elapsed().as_secs_f32();
            if age < rise + hold && self.rewind.is_none() {
                cast_hidden.insert(flight.stack_id);
            } else if !flight.seeded {
                self.motion.seed(flight.stack_id, centre);
                flight.seeded = true;
            }
        }
        self.casts.retain(|flight| !flight.seeded);
        for (permanent, from) in std::mem::take(&mut self.pending_drops) {
            self.motion.seed(permanent, from);
        }
        let mut stack_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(stack_card.shrink(12.0))
                .id_salt("match-stack"),
        );
        stack_ui.set_clip_rect(stack_card.shrink(1.0).intersect(ui.clip_rect()));
        let mut stack = BoardInteraction {
            fresh: HashSet::new(),
            landed: HashMap::new(),
            commander_damage: Vec::new(),
            hidden: cast_hidden,
            player: frame.player,
            answer,
            prompt: self.prompt.as_ref().filter(|_| frame.enabled),
            draw: CardDraw {
                images,
                positions,
                motion: &mut self.motion,
            },
            width: DEFAULT_CARD_WIDTH,
            attackers: &frame.attackers,
            blockers: &frame.blockers,
            now: frame.now,
            life: &self.life,
            clock_elapsed: frame.clock_elapsed,
            menus: SeatMenus::default(),
            request: None,
            talk: None,
        };
        stack.stack_column(&mut stack_ui, frame.view, &self.hands);
    }

    /// Your dock: what XMage asks on the left, your hand on the right; returns where the hand
    /// goes. While XMage waits for you it takes the stock client's phase tint: blue in a main
    /// phase, red in combat, green otherwise. Cards to choose from outside the battlefield open
    /// in a window over the table.
    #[allow(clippy::too_many_arguments)]
    fn show_dock(
        &mut self,
        ui: &mut egui::Ui,
        frame: &TableFrame,
        (dock, player_id): (egui::Rect, Uuid),
        answer: &mut Option<Answer>,
        action: &mut Option<MatchAction>,
        positions: &mut Positions,
        (store, images): (&Store, &mut CardImages),
    ) -> egui::Rect {
        let (view, enabled, local, seats_area) =
            (frame.view, frame.enabled, frame.local, frame.seats_area);
        let hint = self.keymap.last_hint(Command::Confirm);
        let waiting = enabled && self.prompt.is_some();
        glass(ui.painter(), dock, false);
        if waiting {
            let breath = breath(ui, 2.2);
            let tint = phase_tint(&view.step);
            ui.painter()
                .rect_filled(dock, 14.0_f32, tint.gamma_multiply(0.07 + 0.04 * breath));
            ui.painter().rect_stroke(
                dock,
                14.0_f32,
                egui::Stroke::new(1.5_f32, tint.gamma_multiply(0.45 + 0.3 * breath)),
                egui::StrokeKind::Inside,
            );
        }
        let inner = dock.shrink(12.0);
        let panel = egui::Rect::from_min_size(
            inner.min,
            egui::vec2((inner.width() * 0.3).clamp(240.0, 400.0), inner.height()),
        );
        ui.painter().vline(
            panel.right() + 8.0,
            inner.y_range(),
            egui::Stroke::new(1.0_f32, Color32::from_white_alpha(16)),
        );
        let hand_rect =
            egui::Rect::from_min_max(egui::pos2(panel.right() + 18.0, inner.top()), inner.max);
        // The question's column takes 4 points of the dock's margin below, as far as its clip
        // reaches: a prompt a point or two taller than the panel cut its last button's foot
        // with too little to scroll (the layout sweep, Add mana at 1600 × 1200,
        // 2026-12-13).
        let mut column = panel;
        column.max.y += 4.0;
        let mut prompt_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(column)
                .id_salt("match-prompt"),
        );
        prompt_ui.set_clip_rect(panel.expand(4.0).intersect(ui.clip_rect()));
        let clock = self.waiting_clock(view);
        if clock.is_some()
            && let Some((_, since)) = &self.waiting_for
        {
            ui.ctx()
                .request_repaint_after(until_next_second(since.elapsed().as_secs_f64()));
        }
        // Where passing leads: the object that resolves next, or the next step you stop at.
        let stops = if self.full_control {
            self.preferences.full_control()
        } else {
            self.preferences
        };
        let pass_detail = self
            .prompt
            .as_ref()
            .and_then(|prompt| match prompt.view.stack.first() {
                Some(top) if !top.name.is_empty() => Some(top.name.clone()),
                Some(_) => None,
                None => pass_destination(&prompt.view, player_id, &stops),
            });
        let question = self.prompt.as_ref().map(|prompt| {
            egui::Id::new((std::mem::discriminant(&prompt.kind), prompt.shown_message()))
        });
        let game = egui::Id::new(("game", self.start.game));
        let can_undo = self.can_undo(view, local);
        let _ = choice_scroll(&mut prompt_ui, game, question, |ui| {
            if let Some(prompt) = &mut self.prompt {
                // The objects it names show their card on hover, as in the stock dialogs.
                let mut words = |ui: &mut egui::Ui| {
                    linked_text(
                        ui,
                        (&prompt.shown_message(), &prompt.links),
                        (&prompt.view, None, &self.hands, &self.seen),
                        (store, images),
                        |text| RichText::new(text).strong(),
                    )
                };
                if matches!(prompt.kind, GamePrompt::Question { .. }) {
                    // Myr Battlesphere's rules can fill the whole dock. Let the words
                    // scroll independently, leaving the Yes/No row and Always in sight.
                    egui::ScrollArea::vertical()
                        .id_salt((game, "question-words", prompt.id))
                        .scroll_source(crate::theme::SCROLL)
                        .min_scrolled_height(20.0)
                        .max_height((column.height() - 80.0).max(20.0))
                        .auto_shrink([false, true])
                        .show_scroll(ui, words);
                } else {
                    words(ui);
                }
                prompt.controls(
                    ui,
                    player_id,
                    enabled,
                    &hint,
                    pass_detail.as_deref(),
                    can_undo,
                    answer,
                    action,
                );
                if let Some(requested_at) = prompt.undo_requested_at {
                    // Undo has no success flag. Only describe a tap we can still
                    // see on the same permanent in a newer server view.
                    let tapped = self.confirmed_blocker.and_then(|id| {
                        let seat = local?;
                        let before = prompt.before_blocks(player_id)?;
                        if self.view_id? <= requested_at
                            || !seat.priority
                            || !before.battlefield.iter().any(|c| c.id == id && c.tapped)
                        {
                            return None;
                        }
                        seat.battlefield.iter().find(|c| c.id == id && c.tapped)
                    });
                    if let Some(card) = tapped {
                        ui.colored_label(theme::WARNING, format!("{} is still tapped.", card.name));
                        if matches!(prompt.rollback, RollbackStatus::Idle)
                            && view.rollback_allowed
                            && ui
                                .add_enabled(enabled, egui::Button::new("Request rollback…"))
                                .on_hover_text("Ask everyone to restart the entire current turn.")
                                .clicked()
                        {
                            self.confirmation = Some(PlayerAction::Rollback(0));
                        }
                    } else {
                        ui.colored_label(
                            theme::WARNING,
                            "Undo requested. Check the battlefield before passing.",
                        );
                    }
                }
                match &prompt.rollback {
                    RollbackStatus::Idle => {}
                    RollbackStatus::Requested { .. } => {
                        ui.weak("Rollback requested.");
                    }
                    RollbackStatus::Denied(name) => {
                        let message = format!("Rollback denied by {name}.");
                        ui.add(
                            egui::Label::new(RichText::new(&message).color(theme::WARNING))
                                .truncate(),
                        )
                        .on_hover_text(message);
                    }
                }
                if std::mem::take(&mut prompt.cancel_attack_clicked)
                    && let Some(Answer::Choose(first)) = answer
                {
                    let mut taken = self.kept_attacking.clone();
                    taken.push(*first);
                    self.cancelling_attack = Some(taken);
                }
                if std::mem::take(&mut prompt.auto_pay_clicked) {
                    self.auto_paying = true;
                    self.auto_paid = Some(prompt.id);
                    self.auto_paid_message = Some(prompt.message().to_owned());
                }
                if prompt.has_card_choices() {
                    ui.weak("Choose from the cards shown over the table.");
                }
            } else if self.replay {
                ui.weak("A replay: the game as it was saved.");
            } else if self.rewind.is_some() {
                ui.weak(if self.ended {
                    "Looking back."
                } else {
                    "Looking back. The game goes on meanwhile."
                });
            } else if !self.ended && local.is_some_and(|seat| seat.left) {
                ui.strong("You are out of the game.");
                ui.weak("Watching the remaining players.");
            } else if let Some(status) = &self.status {
                ui.label(status);
            } else if clock.is_none() {
                ui.weak("Waiting for the game…");
            }
            // Who you wait for, and for how long, as XMage Nexus shows it.
            if let Some((text, late)) = &clock {
                ui.label(RichText::new(text).color(if *late {
                    theme::WARNING
                } else {
                    theme::MUTED
                }));
            }
            // An auto-pass under way, which Cancel auto-pass (or its key) stops.
            if !self.ended
                && let Some(skip) = local.filter(|seat| !seat.left).and_then(|entry| entry.skip)
            {
                ui.label(RichText::new(format!("Auto-pass: {}", skip.label())).color(theme::INFO));
            }
            if self.ended && !self.replay {
                ui.strong("Game ended");
            }
        });

        // Cards to choose from outside the battlefield, such as a library search, open over
        // the table instead of growing the dock.
        if let Some(prompt) = &mut self.prompt
            && prompt.has_card_choices()
        {
            let message = prompt.shown_message();
            let mut draw = CardDraw {
                images,
                positions,
                motion: &mut self.motion,
            };
            // A window in the middle of the table, as the stock ShowCardsDialog: the cards wrap
            // into rows and scroll, however many there are (a whole library). As stock's, it
            // can be dragged aside; each new question starts it in the middle. Its size stays
            // fitted to the table.
            let (stacked, split) = match &prompt.kind {
                GamePrompt::Target { cards, message, .. } => (
                    super::prompt::stacked(cards),
                    super::changes::library_split(message).is_some(),
                ),
                _ => (false, false),
            };
            let (width, height) =
                card_window_size(seats_area, prompt.cards().len(), stacked, split);
            egui::Window::new("Choose")
                .id(egui::Id::new(("prompt-cards", prompt.id)))
                .default_pos(seats_area.center())
                .pivot(egui::Align2::CENTER_CENTER)
                .fixed_size(egui::vec2(width, height))
                .constrain_to(seats_area)
                .title_bar(false)
                .resizable(false)
                .movable(true)
                .show(ui.ctx(), |ui| {
                    // A long message scrolls in at most a third of the window, so it never
                    // pushes the cards out past the table.
                    egui::ScrollArea::vertical()
                        .id_salt("message")
                        .scroll_source(crate::theme::SCROLL)
                        .max_height((height / 3.0).max(40.0))
                        .auto_shrink([false, true])
                        .show_scroll(ui, |ui| ui.label(RichText::new(message).strong()));
                    ui.add_space(4.0);
                    egui::ScrollArea::both()
                        .scroll_source(crate::theme::SCROLL)
                        .auto_shrink([false, false])
                        .show_scroll(ui, |ui| {
                            // Room for the rings of the outer cards, which the scrolling
                            // area would cut off at its edges.
                            egui::Frame::new()
                                .inner_margin(board::RING_REACH)
                                .show(ui, |ui| {
                                    prompt.card_choices(
                                        ui,
                                        enabled,
                                        answer,
                                        action,
                                        &mut draw,
                                        choice_card_width(),
                                    );
                                });
                        });
                });
        }
        hand_rect
    }

    /// The seats and your hand, with the opening hand large over the table while you decide on
    /// a mulligan; returns the empty table's response, which answers a right-click with the
    /// game menu.
    #[allow(clippy::too_many_arguments)]
    fn show_board(
        &mut self,
        ui: &mut egui::Ui,
        frame: &TableFrame,
        hand_rect: Option<egui::Rect>,
        answer: &mut Option<Answer>,
        action: &mut Option<MatchAction>,
        positions: &mut Positions,
        images: &mut CardImages,
    ) -> egui::Response {
        let (view, player, seats_area) = (frame.view, frame.player, frame.seats_area);
        let mulligan = frame.enabled
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| matches!(prompt.kind, GamePrompt::Mulligan(_)));
        // The empty table answers a right-click with the game menu; cards and seats drawn
        // after it take their own clicks.
        let felt = ui.interact(
            seats_area,
            egui::Id::new(("table-felt", self.start.game)),
            egui::Sense::click(),
        );
        let fresh = match (self.rewind, self.shown_recap()) {
            (None, Some(recap)) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
                recap.fresh.clone()
            }
            _ => HashSet::new(),
        };
        // Permanents that landed in the last moment get a burst of light, redrawn while it lasts.
        self.landed
            .retain(|_, at| at.elapsed().as_secs_f32() < board::landing_seconds());
        let landed: HashMap<Uuid, f32> = if self.rewind.is_none() {
            self.landed
                .iter()
                .map(|(id, at)| (*id, at.elapsed().as_secs_f32()))
                .collect()
        } else {
            HashMap::new()
        };
        if !landed.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let slides = std::mem::take(&mut self.pending_slides);
        let still = HashMap::new();
        let mut board = BoardInteraction {
            hidden: HashSet::new(),
            commander_damage: view.commander_damage.clone(),
            fresh,
            landed,
            player,
            answer,
            prompt: self.prompt.as_ref().filter(|_| frame.enabled),
            draw: CardDraw {
                images,
                positions,
                motion: &mut self.motion,
            },
            width: DEFAULT_CARD_WIDTH,
            attackers: &frame.attackers,
            blockers: &frame.blockers,
            now: frame.now,
            life: if self.rewind.is_none() {
                &self.life
            } else {
                &still
            },
            clock_elapsed: frame.clock_elapsed,
            menus: SeatMenus {
                player_actions: frame.menus,
                hand_requests: !self.ended && !frame.local.is_some_and(|seat| seat.left),
                modes: self.modes.unwrap_or_default(),
                shown: view
                    .shown_hands
                    .iter()
                    .map(|hand| hand.label.clone())
                    .collect(),
                muted: self.muted_players.clone(),
                ignored: self.ignored.clone(),
            },
            request: None,
            talk: None,
        };
        board.seats(ui, view, frame.local, seats_area);
        // Cards you just drew slide out of your library into your hand.
        if let Some(me) = player
            && let Some(library) = board.draw.positions.libraries.get(&me).copied()
        {
            for id in &slides {
                board.draw.motion.seed(*id, library);
            }
        }
        // While you decide on a mulligan, the opening hand shows large over the table, as in
        // MTG Arena; the dock keeps the question and its answers.
        if let Some(rect) = hand_rect {
            let rect = if mulligan {
                ui.painter()
                    .rect_filled(seats_area, 14.0_f32, Color32::from_black_alpha(160));
                opening_hand_rect(seats_area, view.hand.len())
            } else {
                rect
            };
            let mut hand_ui =
                ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("match-hand"));
            hand_ui.set_clip_rect(rect.expand(12.0).intersect(ui.clip_rect()));
            hand_ui.label(
                RichText::new(format!(
                    "{} · {}",
                    if mulligan {
                        "OPENING HAND"
                    } else {
                        "YOUR HAND"
                    },
                    view.hand.len()
                ))
                .small()
                .strong()
                .color(theme::MUTED),
            );
            board.hand(&mut hand_ui, &view.hand, &mut self.hand_order);
        }
        if let Some(request) = board.request {
            *action = Some(MatchAction::Player(request));
        }
        if let Some(talk) = board.talk {
            self.seat_talk(talk, action);
        }
        felt
    }

    pub(super) fn seat_talk(&mut self, talk: SeatTalk, action: &mut Option<MatchAction>) {
        match talk {
            SeatTalk::Mute(name, true) => {
                self.muted_players.insert(name);
            }
            SeatTalk::Mute(name, false) => {
                self.muted_players.remove(&name);
            }
            // The lobby keeps the ignore list. This reply never acknowledges a typed line.
            SeatTalk::Ignore(name, on) => {
                *action = Some(MatchAction::Ignore(name, on));
            }
        }
    }

    /// The priority ring: on the name and life of the player with priority, fading in where
    /// priority arrives (it doesn't travel between seats; the operator, 2026-11-29).
    fn paint_priority_ring(&mut self, ui: &egui::Ui, view: &GameView, positions: &Positions) {
        let holder = view
            .players
            .iter()
            .find(|seat| seat.priority)
            .map(|seat| seat.id);
        let Some(rect) = holder.and_then(|id| positions.players.get(&id)) else {
            return;
        };
        let length = crate::effects::seconds_f32(PRIORITY_MOVE_SECONDS);
        let fade_in = match self.priority_move {
            Some((_, to, at)) if Some(to) == holder && crate::effects::moves() => {
                (at.elapsed().as_secs_f32() / length).min(1.0)
            }
            _ => 1.0,
        };
        if fade_in < 1.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        } else {
            self.priority_move = None;
        }
        let counts = holder
            .and_then(|id| {
                positions
                    .commander_totals
                    .get(&id)
                    .or_else(|| positions.libraries.get(&id))
            })
            .copied();
        let rect = priority_outline(*rect, counts);
        // Keep the soft glow above the counts too.
        let mut clip = ui.clip_rect();
        if let Some(counts) = counts {
            clip.max.y = clip.bottom().min(counts.top());
        }
        let painter = ui.painter_at(clip);
        painter.rect_stroke(
            rect.expand(3.0),
            12.0_f32,
            egui::Stroke::new(6.0_f32, theme::WARNING.gamma_multiply(0.12 * fade_in)),
            egui::StrokeKind::Outside,
        );
        painter.rect_stroke(
            rect,
            10.0_f32,
            egui::Stroke::new(2.0_f32, theme::WARNING.gamma_multiply(0.75 * fade_in)),
            egui::StrokeKind::Outside,
        );
    }

    /// This frame's card places, empty: no card shows enlarged under the pointer while the
    /// ability menu is open by the card clicked, as the picture covered the menu.
    fn fresh_positions(&self) -> Positions {
        Positions {
            no_preview: matches!(
                self.prompt.as_ref().map(|prompt| &prompt.kind),
                Some(GamePrompt::Ability { .. })
            ),
            ..Positions::default()
        }
    }

    /// Your spells rising from your hand to the middle of the table.
    fn draw_casts(&mut self, ui: &egui::Ui, seats_area: egui::Rect, images: &mut CardImages) {
        let (rise, centre) = (
            crate::effects::seconds_f32(CAST_RISE_SECONDS),
            cast_centre(seats_area),
        );
        let mut draw = CardDraw {
            images,
            positions: &mut self.fresh_positions(),
            motion: &mut self.motion,
        };
        for flight in &self.casts {
            let age = flight.start.elapsed().as_secs_f32();
            let from = flight.from.unwrap_or_else(|| {
                egui::Rect::from_center_size(
                    egui::pos2(seats_area.center().x, seats_area.bottom()),
                    centre.size() * 0.5,
                )
            });
            let t = egui::emath::easing::cubic_out((age / rise).min(1.0));
            let rect = egui::Rect::from_min_max(
                from.min.lerp(centre.min, t),
                from.max.lerp(centre.max, t),
            );
            draw.floating(ui.ctx(), &flight.card, rect, Look::default());
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }

    /// Changes float up off their cards and fade, several on one card one above another.
    fn draw_floating_numbers(
        &self,
        ui: &egui::Ui,
        positions: &Positions,
        now: f64,
        seats_area: egui::Rect,
    ) {
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new(("floating-numbers", self.start.game)),
            ))
            .with_clip_rect(seats_area);
        let mut stacked: HashMap<Uuid, usize> = HashMap::new();
        for (id, text, good, at) in &self.floating {
            let Some(rect) = positions.cards.get(id) else {
                continue;
            };
            let age =
                ((now - at) as f32 / crate::effects::seconds_f32(FLOAT_SECONDS)).clamp(0.0, 1.0);
            let line = stacked.entry(*id).or_default();
            // Rising off the card, or still where it appears when nothing should move.
            let rise = if crate::effects::moves() {
                26.0 * age
            } else {
                0.0
            };
            let at =
                rect.center() - egui::vec2(0.0, rise + 18.0 * *line as f32 + rect.height() * 0.1);
            *line += 1;
            let color = if *good { theme::ACCENT } else { theme::DANGER };
            let fade = 1.0 - age * age;
            let font = egui::FontId::proportional((rect.width() * 0.2).clamp(13.0, 22.0));
            let galley = painter.layout_no_wrap(text.clone(), font, color);
            let plate = egui::Rect::from_center_size(at, galley.size() + egui::vec2(10.0, 4.0));
            painter.rect_filled(plate, 6.0, Color32::from_black_alpha((170.0 * fade) as u8));
            painter.galley(
                plate.min + egui::vec2(5.0, 2.0),
                galley,
                color.gamma_multiply(fade),
            );
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }

    /// The arrows of combat and targets over the board and hand but under dialogs and
    /// tooltips, the links from abilities on the stack to their sources, and the aiming arrow
    /// while you choose a target. Returns the youngest arrow's age and whether you aim.
    fn draw_arrows(
        &mut self,
        ui: &egui::Ui,
        frame: &TableFrame,
        positions: &Positions,
    ) -> (f64, bool) {
        let (view, now) = (frame.view, frame.now);
        let arrows = board::arrows(view, positions);
        let painter = ui.painter();
        // Each ability on the stack is linked to the permanent it comes from, under the arrows.
        for ability in view.stack.iter().filter(|card| card.ability) {
            if let (Some(source), Some(on_stack)) = (
                ability.source.and_then(|id| positions.cards.get(&id)),
                positions.cards.get(&ability.id),
            ) && source.center().distance(on_stack.center()) > 24.0
            {
                board::paint_link(
                    painter,
                    source.center(),
                    egui::pos2(on_stack.left() + 6.0, on_stack.top() + 14.0),
                    theme::ACCENT,
                );
            }
        }
        let mut youngest_arrow = f64::MAX;
        let mut aiming = false;
        for arrow in &arrows {
            let age = self.motion.arrow_age(arrow.from_id, arrow.to_id);
            youngest_arrow = youngest_arrow.min(age);
            // Without movement an arrow is drawn whole and still.
            if crate::effects::moves() {
                let flow = if crate::effects::fades() {
                    liveliness(age as f32)
                } else {
                    0.0
                };
                board::paint_arrow(painter, arrow, now, age, flow);
            } else {
                board::paint_arrow(painter, arrow, 0.0, 10.0, 0.0);
            }
        }
        // MTG Arena's aiming arrow: while you choose a target on the table, an arrow runs from
        // the spell or ability being put on the stack, the newest object there, to the pointer,
        // and onto a legal target under it.
        if frame.enabled
            && let Some(prompt) = &self.prompt
            && !prompt.opens_window()
            && let GamePrompt::Target { targets, .. } = &prompt.kind
            && let Some(source) = view.stack.first()
            && let Some(from) = positions.cards.get(&source.id).map(|rect| rect.center())
            && let Some(pointer) = ui.input(|input| input.pointer.hover_pos())
        {
            let target = targets.iter().find_map(|id| {
                positions
                    .cards
                    .get(id)
                    .or_else(|| positions.players.get(id))
                    .filter(|rect| rect.contains(pointer))
                    .map(|rect| (*id, rect.center()))
            });
            let (to_id, to) = target.unwrap_or((Uuid::nil(), pointer));
            if from.distance(to) > 24.0 {
                let aim = board::Arrow {
                    from_id: source.id,
                    to_id,
                    from,
                    to,
                    color: board::AIM,
                };
                // Fully drawn at once: it follows the pointer rather than growing, and flows
                // while you aim.
                let flow = if crate::effects::fades() { 1.0 } else { 0.0 };
                board::paint_arrow(painter, &aim, now, 10.0, flow);
                aiming = flow > 0.0;
            }
        }
        (youngest_arrow, aiming)
    }

    /// Another player's spell, large over the left of the table for a moment; returns the right
    /// edge of the card while it shows.
    fn draw_reveal(
        &mut self,
        ui: &egui::Ui,
        view: &GameView,
        seats_area: egui::Rect,
        store: &Store,
        images: &mut CardImages,
    ) -> Option<f32> {
        if self.rewind.is_some() {
            self.reveal = None;
        }
        let reveal = self.reveal.as_ref()?;
        let (card, found) = named_card(
            (view, self.prompt.as_ref(), &self.hands, &self.seen),
            reveal.id,
            &reveal.name,
            store,
        )?;
        // XMage's line can come before the view that shows the spell: it waits a moment for
        // the game to show it, so it shows in the printing played, and its time starts when
        // it shows.
        if !reveal.shown {
            if found == Found::Catalogue && reveal.since.elapsed() < REVEAL_WAIT {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
                return None;
            }
            if let Some(reveal) = &mut self.reveal {
                reveal.shown = true;
                reveal.since = std::time::Instant::now();
            }
        }
        let age = self.reveal.as_ref()?.since.elapsed().as_secs_f32();
        if age > REVEAL_SECONDS {
            self.reveal = None;
            return None;
        }
        // In over a fifth of a second, out over the last half second.
        let opacity = if crate::effects::fades() {
            (age / 0.2).min(1.0) * ((REVEAL_SECONDS - age) / 0.5).min(1.0)
        } else {
            1.0
        };
        let width = (seats_area.height() * 0.5).clamp(150.0, 260.0);
        let size = egui::vec2(width, width * board::CARD_ASPECT);
        let at = egui::pos2(
            seats_area.left() + seats_area.width() * 0.18,
            seats_area.center().y - size.y / 2.0,
        );
        egui::Area::new(egui::Id::new(("cast-reveal", self.start.game)))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .interactable(false)
            .show(ui.ctx(), |ui| {
                ui.set_opacity(opacity);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect_filled(
                    rect.expand(6.0),
                    width * 0.06,
                    Color32::from_black_alpha(150),
                );
                board::printing_picture(
                    ui,
                    rect,
                    &card.name,
                    (&card.set, &card.number, card.token),
                    images,
                );
            });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        Some(at.x + size.x + 6.0)
    }

    /// Cards you just drew, large at the right of the table, then into the hand.
    fn draw_drawn_cards(&mut self, ui: &egui::Ui, seats_area: egui::Rect, images: &mut CardImages) {
        let Some((cards, since)) = &self.drawn else {
            return;
        };
        let age = since.elapsed().as_secs_f32();
        let length = crate::effects::seconds_f32(DRAWN_SECONDS);
        if age > length || self.rewind.is_some() || !crate::effects::fades() {
            self.drawn = None;
            return;
        }
        let opacity = (age / 0.2).min(1.0) * ((length - age) / 0.4).min(1.0);
        let width = (seats_area.height() * 0.42).clamp(130.0, 220.0);
        let size = egui::vec2(width, width * board::CARD_ASPECT);
        let shown = cards.len().min(3);
        let row = size.x * shown as f32 + 12.0 * (shown as f32 - 1.0);
        let at = egui::pos2(
            seats_area.right() - seats_area.width() * 0.04 - row,
            seats_area.center().y - size.y / 2.0,
        );
        egui::Area::new(egui::Id::new(("drawn-cards", self.start.game)))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .interactable(false)
            .show(ui.ctx(), |ui| {
                ui.set_opacity(opacity);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for card in cards.iter().take(shown) {
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect.expand(6.0),
                            width * 0.06,
                            Color32::from_black_alpha(150),
                        );
                        board::printing_picture(
                            ui,
                            rect,
                            &card.name,
                            (&card.set, &card.number, card.token),
                            images,
                        );
                    }
                });
            });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }

    /// What XMage asks you to do on the table floats in its middle, as MTG Arena's "Choose
    /// attackers." does: attackers and blockers, targets you click on the table, and paying
    /// mana with your lands. The dock keeps the answers; this takes no clicks.
    fn draw_instruction(&mut self, ui: &egui::Ui, frame: &TableFrame) {
        let (now, seats_area) = (frame.now, frame.seats_area);
        let Some(prompt) = &self.prompt else {
            return;
        };
        if !frame.enabled
            || self.rewind.is_some()
            || prompt.opens_window()
            || prompt.has_card_choices()
            || !matches!(
                prompt.kind,
                GamePrompt::Select {
                    combat: Some(_),
                    ..
                } | GamePrompt::Target { .. }
                    | GamePrompt::Mana { .. }
            )
            || prompt.message().trim().is_empty()
        {
            return;
        }
        // It fades in over a quarter of a second when the question comes.
        let since = match self.instruction_since {
            Some((id, at)) if id == prompt.id => at,
            _ => {
                self.instruction_since = Some((prompt.id, now));
                now
            }
        };
        let opacity = if crate::effects::fades() {
            ((now - since) / 0.25).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        if opacity < 1.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        let message = prompt.shown_message();
        egui::Area::new(egui::Id::new(("table-instruction", self.start.game)))
            .order(egui::Order::Middle)
            .interactable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(seats_area.center())
            .show(ui.ctx(), |ui| {
                ui.set_opacity(opacity * 0.92);
                egui::Frame::new()
                    .fill(Color32::from_black_alpha(190))
                    .corner_radius(18.0_f32)
                    .inner_margin(egui::Margin::symmetric(18, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(seats_area.width() * 0.6);
                        mana::label(ui, &message, |text| {
                            RichText::new(text).size(17.0).strong().color(theme::TEXT)
                        });
                    });
            });
    }

    /// A new turn's banner slides in across the middle of the table and fades; it takes no
    /// clicks. Not over a game looked back on or one that has ended.
    fn draw_turn_banner(
        &mut self,
        ui: &egui::Ui,
        seats_area: egui::Rect,
        reveal_right: Option<f32>,
    ) {
        if self.ended || self.rewind.is_some() {
            return;
        }
        let Some(banner) = &self.turn_banner else {
            return;
        };
        let age = banner.since.elapsed().as_secs_f32();
        let length = crate::effects::seconds_f32(TURN_BANNER_SECONDS);
        if age < length && crate::effects::fades() {
            let opacity = (age / 0.15).min(1.0) * ((length - age) / 0.4).min(1.0);
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(opacity);
            let slide = if crate::effects::moves() {
                1.0 - (age / 0.3).min(1.0)
            } else {
                0.0
            };
            // Beside another player's spell while it shows, so neither hides the other.
            let centre = reveal_right.map_or(seats_area.center().x, |right| {
                (right + seats_area.right()) / 2.0
            });
            turn_banner(&painter, seats_area, banner, centre - slide * slide * 48.0);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        } else {
            self.turn_banner = None;
        }
    }

    /// The result's banner holds for a few seconds and fades, leaving the final board.
    fn draw_result_banner(&mut self, ui: &egui::Ui, now: f64, seats_area: egui::Rect) {
        if !self.ended || self.rewind.is_some() {
            return;
        }
        let Some(result) = &self.result else {
            return;
        };
        let since = *self.banner_since.get_or_insert(now);
        let opacity = if crate::effects::fades() {
            (1.0 - (now - since - BANNER_SECONDS) as f32).clamp(0.0, 1.0)
        } else if now - since < BANNER_SECONDS {
            1.0
        } else {
            0.0
        };
        if opacity > 0.0 {
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(opacity);
            result_banner(&painter, seats_area, result);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
    }

    /// Keeps drawing while anything moves; a still board doesn't repaint.
    fn keep_drawing(&self, ui: &egui::Ui, frame: &TableFrame, youngest_arrow: f64, aiming: bool) {
        let flashing = self.rewind.is_none()
            && self
                .life
                .values()
                .any(|mark| frame.now - mark.at < crate::effects::seconds(LIFE_FLASH_SECONDS));
        // A question's glow breathes and new arrows flow for a few seconds, then hold still,
        // so a game waiting for you doesn't redraw: under software rendering (as in WSLg) each
        // frame costs tens of milliseconds of CPU.
        let breathing = frame.enabled
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.since.elapsed().as_secs_f32() < GLOW_SECONDS)
            && crate::effects::fades();
        let flowing =
            (youngest_arrow < f64::from(GLOW_SECONDS) && crate::effects::fades()) || aiming;
        // Movement and flowing arrows run at up to 60 frames a second; the glow of choices,
        // slower, at 30.
        if self.motion.animating() || flashing || flowing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        } else if breathing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
    }

    /// F1 for the list of keys, and the game's keys: the stock function keys and MTG Arena's,
    /// unless you're typing or a menu or a window of choices has the keyboard.
    fn keys(
        &mut self,
        ui: &egui::Ui,
        frame: &TableFrame,
        action: &mut Option<MatchAction>,
        answer: &mut Option<Answer>,
    ) {
        // Under a dialog on screen no key acts on the table, save that letting go of Alt+1 still
        // ends its hold: Space passed priority beneath a game message
        // (seen on archvillain, 2026-12-28).
        let covered = theme::modal_open(ui.ctx());
        // F1 lists the keys, as a help key does, whenever you aren't typing, and closes them.
        if self.typing.is_none()
            && (!covered || theme::modal_on_top(ui.ctx(), egui::Id::new(SHORTCUTS)))
            && !ui.ctx().wants_keyboard_input()
            && ui.input(|input| input.key_pressed(Key::F1))
        {
            self.shortcuts_open = !self.shortcuts_open;
        }
        let (command, chord) = ui.input(|input| {
            (
                self.keymap.pressed(input),
                self.keymap.chord_released(&mut self.chord, input),
            )
        });
        // A modifier chord bound to the chat works while typing too, as the chat key does.
        if chord == Some(Command::Chat) {
            self.toggle_chat(ui.ctx());
        }
        let free = frame.enabled
            && action.is_none()
            && self.typing.is_none()
            && !self.menu_open
            && !ui.ctx().wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && !covered
            && !self.prompt.as_ref().is_some_and(Prompt::opens_window);
        let amount_question = self.prompt.as_ref().is_some_and(Prompt::asks_amount);
        // Holding Alt+1 uses lands' and other sources' first mana ability without asking, and
        // letting go goes back to how it was, as the stock client's Alt+1.
        let (alt_one, alt_one_down) = ui.input(|input| {
            (
                input.modifiers.alt && input.key_pressed(Key::Num1),
                input.modifiers.alt && input.key_down(Key::Num1),
            )
        });
        let may_press = free && !self.watching() && !self.replay;
        let mode = self.modes.unwrap_or_default().first_ability;
        if let Some((held, sent)) = first_ability_hold(
            self.first_ability_held,
            (alt_one && may_press, alt_one_down, action.is_none()),
            mode,
        ) {
            self.first_ability_held = held;
            if let Some(sent) = sent {
                *action = Some(MatchAction::Player(sent));
            }
            return;
        }
        // Ctrl+Enter or Ctrl+Space (Cmd on a Mac) holds priority, as the stock client's do, so
        // you keep it after what you cast next; a key you bound yourself goes first.
        if command.is_none() && may_press && ui.input(|input| hold_priority_key(&input.events)) {
            if !self.holding {
                *action = Some(MatchAction::Player(PlayerAction::HoldPriority));
            }
            return;
        }
        match command.or(chord).filter(|_| free) {
            // Enter answers a question of numbers, as Space does, instead of passing the turn.
            Some(_) if amount_question && ui.input(|input| input.key_pressed(Key::Enter)) => {
                *answer = self.prompt.as_ref().and_then(Prompt::confirm_key);
            }
            Some(Command::Confirm) => {
                *answer = self.prompt.as_ref().and_then(Prompt::confirm_key);
                // On a payment, Space is Auto-pay when the lands can pay it all.
                if answer.is_none()
                    && let (Some(prompt), Some(player_id)) = (&self.prompt, frame.player)
                    && let Some(land) = prompt.auto_pay(player_id)
                {
                    *answer = Some(Answer::Choose(land));
                    self.auto_paying = true;
                    self.auto_paid = Some(prompt.id);
                    self.auto_paid_message = Some(prompt.message().to_owned());
                }
            }
            Some(Command::CancelSkip) => {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
            }
            Some(Command::Undo) if self.can_undo(frame.view, frame.local) => {
                *action = Some(MatchAction::Player(PlayerAction::Undo));
            }
            Some(Command::FullControl) => {
                *action = Some(MatchAction::FullControl(!self.full_control));
            }
            Some(command) => {
                if amount_question {
                    // The passes wait until the numbers are answered.
                } else if let Some((skip, _)) = SKIPS.iter().find(|(_, key)| *key == command) {
                    *action = Some(MatchAction::Player(*skip));
                }
            }
            None => {}
        }
    }

    /// Auto-pay carries on: each new payment prompt gets the plan's next land, once, and any
    /// other prompt ends it. With tapping for you on, every payment starts it.
    fn auto_pay_step(
        &mut self,
        frame: &TableFrame,
        action: &Option<MatchAction>,
        answer: &mut Option<Answer>,
    ) {
        let player = frame.player;
        // A prompt besides a payment ends the payment, so the next cost may start afresh.
        if let Some(prompt) = &self.prompt
            && !matches!(prompt.kind, GamePrompt::Mana { .. })
        {
            self.auto_paid_message = None;
        }
        if self.auto_tap
            && !self.pay_yourself
            && !self.auto_paying
            && let Some(prompt) = &self.prompt
            && let Some(player_id) = player
            && self.auto_paid != Some(prompt.id)
            && self.auto_paid_message.as_deref() != Some(prompt.message())
            && prompt.auto_pay(player_id).is_some()
        {
            self.auto_paying = true;
        }
        if self.auto_paying && answer.is_none() && action.is_none() && frame.enabled {
            match (&self.prompt, player) {
                (Some(prompt), Some(player_id))
                    if matches!(prompt.kind, GamePrompt::Mana { .. }) =>
                {
                    if self.auto_paid_message.as_deref() == Some(prompt.message())
                        && self.auto_paid != Some(prompt.id)
                    {
                        // Asked the same again: the last land didn't pay, so leave it to you.
                        self.auto_paying = false;
                    } else if self.auto_paid != Some(prompt.id) {
                        match prompt.auto_pay(player_id) {
                            Some(land) => {
                                *answer = Some(Answer::Choose(land));
                                self.auto_paid = Some(prompt.id);
                                self.auto_paid_message = Some(prompt.message().to_owned());
                            }
                            None => self.auto_paying = false,
                        }
                    }
                }
                (Some(_), _) => self.auto_paying = false,
                (None, _) => {}
            }
        }
    }

    /// Sends this frame's answer to the prompt, when no other action goes and the prompt takes
    /// it.
    fn send_answer(
        &mut self,
        ui: &egui::Ui,
        frame: &TableFrame<'_>,
        answer: Option<Answer>,
        action: &mut Option<MatchAction>,
    ) {
        let (Some(prompt), Some(player_id)) = (&mut self.prompt, frame.player) else {
            return;
        };
        if action.is_some() {
            return;
        }
        let proposed = prompt.pending_activation;
        let Some((answer, modifiers)) =
            prompt.check_activation(ui, self.start.game, frame.view, player_id, answer)
        else {
            if prompt.pending_activation.is_some() {
                // Even if only a creature land is playable, Cancel must not pass priority.
                self.smart_passed = Some(prompt.id);
            }
            return;
        };
        if prompt.kind.accepts(&answer, &prompt.view, player_id) {
            if matches!(prompt.kind, GamePrompt::Select { combat: None, .. }) {
                self.confirmed_blocker = proposed.map(|(id, _)| id);
            }
            // Shift while casting or activating (an answer at priority) pays that cost
            // yourself, with tapping for you on.
            if matches!(prompt.kind, GamePrompt::Select { .. }) {
                self.pay_yourself = modifiers.shift;
            }
            // Ctrl+click (Cmd+click on macOS) also holds priority, so you keep it after casting
            // or activating, as in the stock client. It's sent before the answer.
            let hold = click_holds_priority(self.holding, modifiers.command);
            *action = Some(if hold {
                MatchAction::ActionThenAnswer {
                    action: PlayerAction::HoldPriority,
                    message_id: prompt.id,
                    answer,
                }
            } else {
                MatchAction::Answer {
                    message_id: prompt.id,
                    answer,
                }
            });
        }
    }

    /// Smart stops, as XMage Nexus and MTG Arena have them: the priority prompt to pass by
    /// yourself, when the setting is on and the server offers nothing to play but tapping
    /// lands for mana (no spell, no land drop, no other ability). Each prompt once, never with
    /// full control or while holding priority.
    pub(super) fn smart_pass(&self) -> Option<i64> {
        if !self.smart_stops
            || self.full_control
            || self.holding
            || self.ended
            || self.rewind.is_some()
            || self.watching()
        {
            return None;
        }
        let prompt = self.prompt.as_ref()?;
        if self.smart_passed == Some(prompt.id) {
            return None;
        }
        let GamePrompt::Select {
            combat: None,
            special: None,
            ..
        } = &prompt.kind
        else {
            return None;
        };
        let me = self.start.player?;
        // A mana tap may leave nothing playable. Keep the chance to undo before blocks.
        if prompt.undo_requested_at.is_some()
            || prompt
                .before_blocks(me)
                .is_some_and(|seat| self.can_undo(&prompt.view, Some(seat)))
        {
            return None;
        }
        let lands: HashSet<Uuid> = prompt
            .view
            .players
            .iter()
            .filter(|player| player.id == me)
            .flat_map(|player| player.battlefield.iter())
            // A land with another ability, as Wasteland's, is something to play.
            .filter(|card| card.is_land() && !crate::autopay::has_other_ability(&card.rules))
            .map(|card| card.id)
            .collect();
        prompt
            .view
            .playable
            .iter()
            .all(|id| lands.contains(id))
            .then_some(prompt.id)
    }

    /// Draws the cards on their way out, dropping those done or with nowhere to go.
    pub(super) fn draw_departures(
        &mut self,
        ui: &egui::Ui,
        positions: &Positions,
        images: &mut CardImages,
    ) {
        let length = crate::effects::seconds_f32(DEPART_SECONDS);
        let now = std::time::Instant::now();
        let mut draw = CardDraw {
            images,
            positions: &mut self.fresh_positions(),
            motion: &mut self.motion,
        };
        let mut keep = Vec::new();
        for departure in std::mem::take(&mut self.departures) {
            let Some(age) = now.checked_duration_since(departure.start) else {
                if departure.held
                    && let Some(from) = departure.from
                {
                    draw.floating(ui.ctx(), &departure.card, from, Look::default());
                }
                keep.push(departure);
                continue;
            };
            let age = age.as_secs_f32();
            if age > length {
                continue;
            }
            let Some(from) = departure.from else {
                continue;
            };
            let t = egui::emath::easing::cubic_in_out(age / length);
            match departure.kind {
                DepartureKind::Zone(seat, zone) => {
                    let Some(to) = positions.zones.get(&(seat, zone)) else {
                        continue;
                    };
                    // The card shrinks into the zone's button as it flies there.
                    let size = from.size() * (1.0 - 0.75 * t);
                    let center = from.center().lerp(to.center(), t);
                    let rect = egui::Rect::from_center_size(center, size);
                    draw.floating(ui.ctx(), &departure.card, rect, Look::default());
                }
            }
            keep.push(departure);
        }
        self.departures = keep;
        if !self.departures.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// The mechanics in play, each with who has it and what it does.
    pub(super) fn show_mechanics(&self, ui: &mut egui::Ui) {
        let Some(view) = &self.view else {
            return;
        };
        let found = mechanics(view);
        if found.is_empty() {
            ui.weak(
                "Nothing beyond the cards yet. The monarch, the initiative, designations, \
                 poison and other counters, emblems, dungeons and the Ring show here when \
                 they come into play.",
            );
            return;
        }
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("mechanics")
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| {
                for (index, mechanic) in found.iter().enumerate() {
                    // Room between mechanics only: after the last it is an empty foot that
                    // scrolled the list over nothing (the owner, 2026-12-13).
                    if index > 0 {
                        ui.add_space(6.0);
                    }
                    // One label wrapping in the column: a second label starting part way along
                    // a row reaches back past the column's edge as it wraps.
                    let mut job = egui::text::LayoutJob::default();
                    for text in [
                        RichText::new(format!("{} ", mechanic.name)).strong(),
                        RichText::new(mechanic.holders.join(", ")).color(theme::ACCENT),
                    ] {
                        text.append_to(
                            &mut job,
                            ui.style(),
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                    }
                    ui.add(egui::Label::new(job).wrap());
                    if !mechanic.meaning.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&mechanic.meaning).small().color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    }
                }
            });
    }

    pub(super) fn show_library(&mut self, ui: &mut egui::Ui, store: &Store) {
        let (Some(deck), Some(view), Some(me)) = (&self.deck, &self.view, self.start.player) else {
            return;
        };
        let Some(mine) = view.players.iter().find(|player| player.id == me) else {
            return;
        };
        if self.ended {
            ui.weak("The game is over.");
            return;
        }
        let types = self.library_types.get_or_insert_with(|| {
            deck.section(Zone::Main)
                .entries
                .iter()
                .filter_map(|entry| {
                    let (_, faces) =
                        store.deck_printing(&entry.set_code, &entry.number, &entry.name);
                    let kind = faces.into_iter().next()?.type_line;
                    (!kind.is_empty()).then(|| (entry.name.to_lowercase(), kind))
                })
                .collect()
        });
        // With only part of the catalogue, learn printed types as cards
        // reach the hand. Battlefield effects can change a permanent's types.
        for card in &view.hand {
            if !card.type_line.is_empty() && !card.face_down {
                types
                    .entry(card.name.to_lowercase())
                    .or_insert_with(|| card.type_line.clone());
            }
        }
        let (counted, gone) = library_cards(deck, view, mine);
        let left: Vec<(String, u64, String)> = counted
            .into_iter()
            .map(|(name, count)| {
                let kind = types.get(&name.to_lowercase()).cloned().unwrap_or_default();
                (name, count, kind)
            })
            .collect();
        let library = mine.library_count.max(0) as u64;
        let lands: u64 = left
            .iter()
            .filter(|(_, _, kind)| kind.contains("Land"))
            .map(|(_, count, _)| count)
            .sum();
        let mut summary = format!(
            "{} in your library",
            theme::counted(library, "card", "cards")
        );
        if left.iter().all(|(_, _, kind)| !kind.is_empty()) {
            summary.push_str(&format!(
                " · about {}",
                theme::counted(lands, "land", "lands")
            ));
        }
        ui.label(RichText::new(summary).strong());
        let odds = |count: u64| {
            if library == 0 {
                String::new()
            } else {
                format!(
                    "{:.0}%",
                    (count.min(library) as f64 / library as f64) * 100.0
                )
            }
        };
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt(("library", self.start.game))
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| {
                for (heading, wanted) in [
                    ("Creatures", "Creature"),
                    ("Lands", "Land"),
                    ("Other spells", "Other"),
                    ("Unknown type", ""),
                ] {
                    let rows: Vec<&(String, u64, String)> = left
                        .iter()
                        .filter(|(_, _, kind)| match wanted {
                            "" => kind.is_empty(),
                            "Other" => {
                                !kind.is_empty()
                                    && !kind.contains("Creature")
                                    && !kind.contains("Land")
                            }
                            "Land" => kind.contains("Land") && !kind.contains("Creature"),
                            _ => kind.contains(wanted),
                        })
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    let count: u64 = rows.iter().map(|(_, count, _)| count).sum();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("{} · {count}", heading.to_uppercase()))
                            .small()
                            .strong()
                            .color(theme::MUTED),
                    );
                    egui::Grid::new(("library-rows", heading))
                        .num_columns(3)
                        .spacing([10.0, 2.0])
                        .show(ui, |ui| {
                            for (name, count, _) in rows {
                                ui.label(format!("{count} ×"));
                                ui.label(name);
                                ui.label(RichText::new(odds(*count)).color(theme::MUTED))
                                    .on_hover_text("The chance it is your next draw");
                                ui.end_row();
                            }
                        });
                }
                if !gone.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Drawn or played: {}", gone.join(", ")))
                            .small()
                            .color(theme::MUTED),
                    );
                }
            });
    }

    /// What happened since your last turn, over the top of the table for a while when your
    /// turn starts, as XMage Nexus shows it; × closes it, and the new permanents stop glowing.
    pub(super) fn show_recap(&mut self, context: &egui::Context, table: egui::Rect) {
        if self.rewind.is_some() {
            return;
        }
        let Some(recap) = self.shown_recap() else {
            return;
        };
        let lines = recap.lines.clone();
        let mut close = false;
        egui::Area::new(egui::Id::new(("turn-recap", self.start.game)))
            // Top right of the table, clear of the opponent's seat and the cards that glow,
            // which fill rows from the left.
            .fixed_pos(egui::pos2(table.right() - 10.0, table.top() + 10.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(context, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::RAISED.gamma_multiply(0.96))
                    .show(ui, |ui| {
                        ui.set_max_width((table.width() * 0.45).max(260.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("SINCE YOUR LAST TURN")
                                    .small()
                                    .strong()
                                    .color(theme::WARNING),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    close = ui
                                        .small_button("×")
                                        .on_hover_text("Close the recap")
                                        .clicked();
                                },
                            );
                        });
                        for line in &lines {
                            ui.label(RichText::new(line).color(theme::TEXT));
                        }
                    });
            });
        if close {
            self.recap = None;
        }
    }

    /// How wide the priority actions are on one line, from their labels as they show now.
    pub(super) fn action_bar_width(&self, ui: &egui::Ui) -> f32 {
        let hold = if self.holding {
            PlayerAction::ReleasePriority
        } else {
            PlayerAction::HoldPriority
        };
        let mut labels = vec![
            "Game actions",
            "Full control",
            hold.label(),
            PlayerAction::CancelSkip.label(),
        ];
        if !self.auto_pass_buttons {
            labels.push("Auto-pass");
        }
        buttons_width(ui, labels)
    }

    /// Your priority actions, laid out right to left: at the end of the status line, or at
    /// the right of a line of their own.
    pub(super) fn action_bar(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        view: &GameView,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let priority = self.has_priority_prompt();
        let out = local.is_some_and(|seat| seat.left);
        let watching = out && !self.ended && self.rewind.is_none();
        ui.add_enabled_ui(enabled || watching, |ui| {
            crate::theme::menu_button(ui, "Game actions", |ui| {
                self.game_menu(ui, view, local, action);
            });
            if out {
                return;
            }
            if ui
                .add(egui::Button::new("Full control").selected(self.full_control))
                .on_hover_text(format!(
                    "Stop at every step of every turn, as MTG Arena's full control does ({}).",
                    self.keymap.hint(Command::FullControl)
                ))
                .clicked()
            {
                *action = Some(MatchAction::FullControl(!self.full_control));
            }
            let hold = if self.holding {
                PlayerAction::ReleasePriority
            } else {
                PlayerAction::HoldPriority
            };
            if ui
                .add_enabled(
                    priority,
                    egui::Button::new(hold.label()).selected(self.holding),
                )
                .on_hover_text(
                    "Keep priority after you cast or activate, to respond to your own spell. \
                     Ctrl+click, Ctrl+Enter or Ctrl+Space (Cmd on macOS) hold it too.",
                )
                .clicked()
            {
                *action = Some(MatchAction::Player(hold));
            }
            if ui
                .button(PlayerAction::CancelSkip.label())
                .on_hover_text(self.keymap.hint(Command::CancelSkip))
                .clicked()
            {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
            }
            // With the auto-passes on buttons of their own over this row, no menu for them.
            if !self.auto_pass_buttons {
                let skip = local.and_then(|entry| entry.skip);
                let label = match skip {
                    Some(_) => RichText::new("Auto-pass").color(theme::INFO).strong(),
                    None => RichText::new("Auto-pass"),
                };
                let menu = crate::theme::menu_button(ui, label, |ui| {
                    self.skip_menu(ui, local, action);
                });
                if let Some(skip) = skip {
                    menu.response
                        .on_hover_text(format!("Auto-passing: {}", skip.label()));
                }
            }
        });
    }

    /// Whether XMage is asking you to play or pass, including priority between combat choices.
    pub(super) fn has_priority_prompt(&self) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|prompt| matches!(prompt.kind, GamePrompt::Select { combat: None, .. }))
    }

    /// Offer a single Undo request for XMage's saved state, with priority and an empty stack.
    pub(super) fn can_undo(&self, view: &GameView, local: Option<&GamePlayer>) -> bool {
        self.has_priority_prompt()
            && !self
                .prompt
                .as_ref()
                .is_some_and(|p| p.undo_requested_at.is_some())
            && view.stack.is_empty()
            && local.is_some_and(|entry| entry.undo_available)
    }

    /// The skips with their keys, the active one marked.
    pub(super) fn skip_menu(
        &self,
        ui: &mut egui::Ui,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let active = local.and_then(|entry| entry.skip);
        for (skip, command) in SKIPS {
            let button = egui::Button::selectable(active == Some(skip), skip.label())
                .shortcut_text(self.keymap.hint(command));
            if ui.add(button).on_hover_text(command.label()).clicked() {
                *action = Some(MatchAction::Player(skip));
                ui.close();
            }
        }
    }

    /// The auto-passes as buttons of their own, the active one marked, in the stock client's
    /// order from left to right: laid right to left, they're added from the last.
    pub(super) fn skip_buttons(
        &self,
        ui: &mut egui::Ui,
        active: Option<PlayerAction>,
        right_to_left: bool,
        action: &mut Option<MatchAction>,
    ) {
        let mut skips = SKIPS.to_vec();
        if right_to_left {
            skips.reverse();
        }
        for (skip, command) in skips {
            let hint = self.keymap.hint(command);
            let tip = if hint.is_empty() {
                format!("Auto-pass: {}", command.label())
            } else {
                format!("Auto-pass: {} ({hint})", command.label())
            };
            if ui
                .add(egui::Button::new(skip.label()).selected(active == Some(skip)))
                .on_hover_text(tip)
                .clicked()
            {
                *action = Some(MatchAction::Player(skip));
            }
        }
    }

    /// Undo, rollback and concede: always the same items in the same order, each turned off
    /// with the reason on hover when it can't be used now, as the stock client's menu stays.
    pub(super) fn game_menu(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        if ui
            .button("Card hints helper")
            .on_hover_text(
                "Open a window of the hints on the cards in sight, by hint or by card, for one \
                 player or all.",
            )
            .clicked()
        {
            self.open_hints();
            ui.close();
        }
        if local.is_some_and(|seat| seat.left) {
            self.match_options(ui, action);
            return;
        }
        // As the stock cheat button, only on a server in test mode and only for a player.
        if self.test_mode
            && !self.watching()
            && !self.replay
            && ui
                .button("Cheat (test mode)")
                .on_hover_text(
                    "Put cards from the server's config/init.txt into the game: XMage asks \
                     which group at your next priority.",
                )
                .clicked()
        {
            *action = Some(MatchAction::Cheat);
            ui.close();
        }
        ui.separator();
        let undo = egui::Button::new(PlayerAction::Undo.label())
            .shortcut_text(self.keymap.hint(Command::Undo));
        if ui
            .add_enabled(self.can_undo(view, local), undo)
            .on_disabled_hover_text(
                if self
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.undo_requested_at.is_some())
                {
                    "Undo already requested. Check the battlefield before passing."
                } else {
                    "Undo needs priority, an empty stack and a saved state from XMage."
                },
            )
            .clicked()
        {
            *action = Some(MatchAction::Player(PlayerAction::Undo));
            ui.close();
        }
        // XMage takes a rollback request only from the player with priority (GameController).
        let rollback_off = if !view.rollback_allowed {
            Some("This table doesn't allow rollbacks: its creator chose that.")
        } else if !local.is_some_and(|entry| entry.priority) {
            Some("XMage takes a rollback request only while you have priority.")
        } else {
            None
        };
        for (turns, label) in [
            "Current turn",
            "Previous turn",
            "Two turns back",
            "Three turns back",
        ]
        .into_iter()
        .enumerate()
        {
            let button = ui
                .add_enabled(
                    rollback_off.is_none(),
                    egui::Button::new(format!("Rollback · {label}")),
                )
                .on_hover_text("Back to the start of that turn, when every other player agrees.");
            let button = match rollback_off {
                Some(reason) => button.on_disabled_hover_text(reason),
                None => button,
            };
            if button.clicked() {
                self.confirmation = Some(PlayerAction::Rollback(turns as i32));
                ui.close();
            }
        }
        if ui.button(PlayerAction::Concede.label()).clicked() {
            self.confirmation = Some(PlayerAction::Concede);
            ui.close();
        }
        self.match_options(ui, action);
    }

    fn match_options(&mut self, ui: &mut egui::Ui, action: &mut Option<MatchAction>) {
        if ui
            .button("Leave match…")
            .on_hover_text("Leave the match; XMage can record it as a loss.")
            .clicked()
        {
            *action = Some(MatchAction::Leave);
            ui.close();
        }
        ui.separator();
        if ui
            .checkbox(&mut self.muted, "Mute opponents")
            .on_hover_text("Hide what the other players say in this match's chat.")
            .changed()
        {
            ui.close();
        }
        if ui
            .add(egui::Button::new("Keyboard shortcuts").shortcut_text("F1"))
            .clicked()
        {
            self.shortcuts_open = true;
            ui.close();
        }
    }

    /// The menu of a right-click on the table, as the stock client's battlefield menu: answer
    /// the request, auto-pass, priority, mana payment, auto-answers, decks, and the game.
    pub(super) fn table_menu(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        local: Option<&GamePlayer>,
        menus: bool,
        answering: bool,
        action: &mut Option<MatchAction>,
    ) {
        let Some(local) = local else {
            return;
        };
        if local.left && !self.ended && self.rewind.is_none() {
            self.game_menu(ui, view, Some(local), action);
            return;
        }
        ui.add_enabled_ui(menus, |ui| {
            let confirm = self
                .prompt
                .as_ref()
                .and_then(|prompt| prompt.confirm_key().map(|answer| (prompt.id, answer)));
            let pass = egui::Button::new("Pass priority, or confirm")
                .shortcut_text(self.keymap.hint(Command::Confirm));
            if ui
                .add_enabled(answering && confirm.is_some(), pass)
                .on_disabled_hover_text("Nothing to pass or confirm right now.")
                .clicked()
                && let Some((message_id, answer)) = confirm
            {
                *action = Some(MatchAction::Answer { message_id, answer });
                ui.close();
            }
            let cancel = egui::Button::new(PlayerAction::CancelSkip.label())
                .shortcut_text(self.keymap.hint(Command::CancelSkip));
            if ui.add(cancel).clicked() {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
                ui.close();
            }
            crate::theme::menu_button(ui, "Auto-pass", |ui| {
                self.skip_menu(ui, Some(local), action)
            });
            ui.separator();
            let mut holding = self.holding;
            if ui
                .add_enabled(
                    self.has_priority_prompt(),
                    egui::Checkbox::new(&mut holding, "Hold priority"),
                )
                .changed()
            {
                *action = Some(MatchAction::Player(if holding {
                    PlayerAction::HoldPriority
                } else {
                    PlayerAction::ReleasePriority
                }));
                ui.close();
            }
            let mut full = self.full_control;
            if ui
                .checkbox(&mut full, "Full control")
                .on_hover_text(self.keymap.hint(Command::FullControl))
                .changed()
            {
                *action = Some(MatchAction::FullControl(full));
                ui.close();
            }
            if ui.button("Phase stops and priority…").clicked() {
                self.settings = Some(self.preferences);
                ui.close();
            }
            ui.separator();
            let modes = self.modes.unwrap_or_default();
            crate::theme::menu_button(ui, "Mana payment", |ui| {
                let toggles: [(bool, Toggle); 3] = [
                    (modes.auto_payment, PlayerAction::AutoPayment),
                    (modes.restricted, PlayerAction::AutoPaymentRestricted),
                    (modes.first_ability, PlayerAction::FirstManaAbility),
                ];
                for (state, toggle) in toggles {
                    let mut checked = state;
                    if ui.checkbox(&mut checked, toggle(true).label()).changed() {
                        *action = Some(MatchAction::Player(toggle(checked)));
                        ui.close();
                    }
                }
            });
            crate::theme::menu_button(ui, "Auto-answers", |ui| {
                for reset in [
                    PlayerAction::ResetReplacementChoices,
                    PlayerAction::ResetTriggerOrder,
                    PlayerAction::ResetAutoAnswers,
                ] {
                    if ui.button(reset.label()).clicked() {
                        *action = Some(MatchAction::Player(reset));
                        ui.close();
                    }
                }
            });
            crate::theme::menu_button(ui, "Your deck", |ui| {
                for view_action in [
                    PlayerAction::ViewDeck(local.id),
                    PlayerAction::ViewSideboard(local.id),
                ] {
                    if ui.button(view_action.label()).clicked() {
                        *action = Some(MatchAction::Player(view_action));
                        ui.close();
                    }
                }
            });
            ui.separator();
            self.game_menu(ui, view, Some(local), action);
        });
    }
}

/// The chat card's least height: its tabs on two lines, the message box, Send and the hint,
/// and about four lines of chat.
const CHAT_LEAST: f32 = 260.0;
/// The least height the stack card keeps under the chat.
const STACK_LEAST: f32 = 150.0;

/// How wide a card is in the window of cards to choose from.
const CHOICE_CARD_WIDTH: f32 = 130.0;

/// The width of a card a choice shows, with the other zones' size applied.
fn choice_card_width() -> f32 {
    CHOICE_CARD_WIDTH * crate::sizes::factor(crate::sizes::Area::OtherZones)
}

/// The size of the window of cards to choose from, within the table: as wide as the table
/// allows up to ten cards a row, and as tall as its rows need up to most of the table's
/// height, past which it scrolls. A scry or surveil (`split`) has two halves of up to two
/// cards a row each, every card able to go to either.
pub(super) fn card_window_size(
    table: egui::Rect,
    cards: usize,
    stacked: bool,
    split: bool,
) -> (f32, f32) {
    // Card, the gap between cards, the line for an ability's Order button, the message.
    const GAP: f32 = 8.0;
    const EXTRA: f32 = 30.0;
    const HEADER: f32 = 40.0;
    // The room left around the cards for their rings.
    const RINGS: f32 = 2.0 * board::RING_REACH;
    let most = (table.width() - 40.0).max(200.0);
    let tallest = (table.height() * 0.85).max(200.0);
    if stacked {
        // Columns of titles, the last card of each whole, scrolling past the table.
        let height = choice_card_width() * board::CARD_ASPECT;
        let step = (height * prompt::NAME_STRIP).round();
        let columns = cards.div_ceil(prompt::COLUMN_CARDS);
        let rows = cards.min(prompt::COLUMN_CARDS);
        let width = (columns as f32 * (choice_card_width() + prompt::COLUMN_GAP) + 24.0 + RINGS)
            .max(280.0)
            .min(most);
        let height = (HEADER + 20.0 + RINGS + height + (rows - 1) as f32 * step).min(tallest);
        return (width, height);
    }
    if split {
        // Each half: its cards, their gaps (12 each), its heading line; the halves' gap.
        let per_half = cards.clamp(1, 2);
        let half = per_half as f32 * (choice_card_width() + 12.0);
        let width = (2.0 * half + 8.0 + 24.0 + RINGS).max(280.0).min(most);
        let rows = cards.max(1).div_ceil(per_half);
        let row = choice_card_width() * board::CARD_ASPECT + GAP;
        // The headings' line, a message wrapping to a third line, the slack the others get.
        let height = (HEADER + 20.0 + 20.0 + RINGS + rows as f32 * row + EXTRA).min(tallest);
        return (width, height);
    }
    let per_row = (((most - 24.0 - RINGS + GAP) / (choice_card_width() + GAP)).floor() as usize)
        .clamp(1, 10)
        .min(cards.max(1));
    // At least wide enough for the message, never wider than the table.
    let width = (per_row as f32 * (choice_card_width() + GAP) + 24.0 + RINGS)
        .max(280.0)
        .min(most);
    let rows = cards.max(1).div_ceil(per_row);
    let row = choice_card_width() * board::CARD_ASPECT + GAP + EXTRA;
    let height = (HEADER + RINGS + rows as f32 * row).min(tallest);
    (width, height)
}

/// The keys held with this frame's click, as the click itself carries them: a Shift or Ctrl let
/// go within the same frame as the click still counts. Without a click this frame, the keys
/// held now.
pub(super) fn click_modifiers(input: &egui::InputState) -> egui::Modifiers {
    input
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            egui::Event::PointerButton {
                pressed: false,
                modifiers,
                ..
            } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or(input.modifiers)
}

/// The dock's question in a column that scrolls. A long question can push its answers below
/// the fold, as trample damage does in the smallest window: the bar then stays in view, as
/// every list's does. Each new question starts from its top. `question` is its kind and text, not its message id: XMage asks a question
/// again after each pick of several (targets one at a time), which keeps its place. `game`
/// keeps each game's column apart. Returns what `add` returned, how far the content still runs
/// below, and where the column shows.
pub(super) fn choice_scroll<R>(
    ui: &mut egui::Ui,
    game: egui::Id,
    question: Option<egui::Id>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, f32, egui::Rect) {
    let shown_for = game.with("game-choice-question");
    let before: Option<Option<egui::Id>> = ui.data(|data| data.get_temp(shown_for));
    let fresh = before.is_some_and(|before| before != question);
    ui.data_mut(|data| data.insert_temp(shown_for, question));
    let mut choice = egui::ScrollArea::vertical()
        .scroll_source(crate::theme::SCROLL)
        .id_salt(game.with("game-choice"))
        .auto_shrink([false, false]);
    if fresh {
        choice = choice.vertical_scroll_offset(0.0);
    }
    let scrolled = choice.show_scroll(ui, add);
    let below = hidden_below(
        scrolled.content_size.y,
        scrolled.inner_rect.height(),
        scrolled.state.offset.y,
    );
    (scrolled.inner, below, scrolled.inner_rect)
}

/// How far a scrolled column's content runs past its foot, in points; 0 when its end shows.
pub(super) fn hidden_below(content: f32, shown: f32, offset: f32) -> f32 {
    // Less than a few points is the spacing after the last line, not more to read.
    let below = content - shown - offset;
    if below > 4.0 { below } else { 0.0 }
}

/// Whether a click sent with Ctrl (Cmd on a Mac) held also holds priority: any click, a card,
/// a button such as Yes while casting, or Pass, as the stock `GamePanel.handleEvent` sends
/// `HOLD_PRIORITY` on every Ctrl+press in the game. XMage keeps the hold into its next priority
/// check and drops it there (`HumanPlayer.priority`), so one sent with a pass does nothing,
/// and the client's own mark goes at the next priority prompt.
pub(super) fn click_holds_priority(holding: bool, command: bool) -> bool {
    command && !holding
}

/// Whether Ctrl+Enter or Ctrl+Space (Cmd on a Mac) was just pressed: the stock client's keys to
/// hold priority, with any other modifiers as well.
pub(super) fn hold_priority_key(events: &[egui::Event]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            egui::Event::Key {
                key: Key::Enter | Key::Space,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if modifiers.command
        )
    })
}

/// Alt+1 held, as the stock client's: from `held` (the mode before it, while held) and the keys
/// (pressed now and may be, still down, and whether an action may go this frame), the new
/// `held` and the action to send; none when Alt+1 has nothing to do, so the other keys are
/// read. Pressed, the first mana ability mode goes on, unless it was on; let go, it goes back.
pub(super) fn first_ability_hold(
    held: Option<bool>,
    (pressed, down, may_send): (bool, bool, bool),
    mode: bool,
) -> Option<(Option<bool>, Option<PlayerAction>)> {
    match held {
        Some(before) if !down && may_send => Some((
            None,
            (!before).then_some(PlayerAction::FirstManaAbility(false)),
        )),
        Some(before) => Some((Some(before), None)),
        None if pressed => Some((
            Some(mode),
            (!mode).then_some(PlayerAction::FirstManaAbility(true)),
        )),
        None => None,
    }
}
