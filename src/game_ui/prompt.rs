//! XMage's prompt to you and the controls that answer it.
use super::*;

/// Room under a trigger in the choice window for its Order button.
const ORDER_LINE: f32 = 28.0;

/// From this many cards to choose from, they stack in columns (stock `CardArea`: under ten in a
/// row, else stacked); triggers to order keep their row and Order buttons.
const STACK_FROM: usize = 10;
/// Cards in one stacked column, as the stock dialog's.
pub(super) const COLUMN_CARDS: usize = 21;
/// How much of a stacked card shows above the next: its title.
pub(super) const NAME_STRIP: f32 = 0.12;
pub(super) const COLUMN_GAP: f32 = 10.0;

/// Whether cards to choose from stack in columns.
/// Cards to choose from in the order the stock `CardArea` shows them: by name, the server's
/// order kept between equal names.
pub(super) fn by_name(cards: &[GameCard]) -> Vec<&GameCard> {
    let mut sorted: Vec<&GameCard> = cards.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    sorted
}

pub(super) fn stacked(cards: &[GameCard]) -> bool {
    cards.len() >= STACK_FROM && !cards.iter().any(|card| card.ability)
}

fn possible_blocker(seat: &GamePlayer, id: Uuid) -> Option<&GameCard> {
    seat.battlefield
        .iter()
        .find(|card| card.id == id && card.is_creature() && !card.tapped)
}

impl Prompt {
    /// The next land to tap for this payment, when lands that make one kind of mana can pay
    /// all of it (`autopay`); none for anything else.
    pub(super) fn auto_pay(&self, player: Uuid) -> Option<Uuid> {
        let GamePrompt::Mana {
            message,
            confirm: false,
        } = &self.kind
        else {
            return None;
        };
        let cost = crate::autopay::remaining_cost(message)?;
        let seat = self.view.players.iter().find(|seat| seat.id == player)?;
        let yours: Vec<&str> = seat
            .battlefield
            .iter()
            .map(|card| card.type_line.as_str())
            .collect();
        let sources: Vec<crate::autopay::Source> = seat
            .battlefield
            .iter()
            .filter(|card| card.is_land() && !card.tapped && self.view.pays_mana(card.id, player))
            .filter_map(|card| {
                crate::autopay::land_mana(&card.type_line, &card.rules).map(|(makes, also)| {
                    crate::autopay::Source {
                        id: card.id,
                        makes,
                        also,
                        amount: crate::autopay::land_amount(&card.rules, &yours),
                        utility: crate::autopay::has_other_ability(&card.rules),
                    }
                })
            })
            .collect();
        // The colours of instants and flash cards still in hand stay open where they can.
        let keep: Vec<char> = self
            .view
            .hand
            .iter()
            .filter(|card| {
                card.types.split_whitespace().any(|kind| kind == "INSTANT")
                    || crate::keywords::in_rules(&card.rules, &card.name)
                        .iter()
                        .any(|(keyword, _)| keyword.name == "flash")
            })
            .flat_map(|card| crate::autopay::colours_in(&card.mana))
            .collect();
        crate::autopay::plan(&cost, &sources, &keep)?
            .first()
            .copied()
    }

    pub(super) fn new(id: i64, kind: GamePrompt, view: Arc<GameView>) -> Self {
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
            selected: None,
            special: false,
            order: None,
            auto_pay_clicked: false,
            pending_activation: None,
            undo_requested: false,
            cancel_attack_clicked: false,
            kept_attacking: Vec::new(),
            since: std::time::Instant::now(),
            links: Vec::new(),
        }
    }

    /// During priority before blocks, a click activates a permanent. XMage doesn't
    /// say which ability it will use, or whether the activation can be undone.
    pub(super) fn before_blocks(&self, player: Uuid) -> Option<&GamePlayer> {
        if !matches!(self.kind, GamePrompt::Select { combat: None, .. })
            || !matches!(
                self.view.step.as_str(),
                "BEGIN_COMBAT" | "DECLARE_ATTACKERS"
            )
        {
            return None;
        }
        self.view
            .players
            .iter()
            .find(|seat| seat.id == player && !seat.active)
    }

    /// Cancel locally, before sending either the click or a request to hold priority.
    /// No other answer can pass through the dialog, even from the keyboard.
    pub(super) fn check_activation(
        &mut self,
        ui: &egui::Ui,
        game: Uuid,
        view: &GameView,
        player: Uuid,
        answer: Option<Answer>,
    ) -> Option<(Answer, egui::Modifiers)> {
        if let Some((id, modifiers)) = self.pending_activation.take() {
            if view.step != self.view.step || view.turn != self.view.turn {
                return None;
            }
            let seat = view
                .players
                .iter()
                .find(|seat| seat.id == player && !seat.active)?;
            let card = possible_blocker(seat, id)?;
            let dialog = theme::modal(
                ui.ctx(),
                egui::Id::new(("before-blocks", game, self.id)),
                |ui| {
                    theme::dialog_heading(ui, "Use an ability before blocking?");
                    ui.strong(&card.name);
                    ui.label("If this taps the creature, it can’t block. XMage may not be able to undo the tap.");
                    ui.label("To block, cancel and pass priority until XMage asks for blockers.");
                    ui.horizontal(|ui| {
                        (
                            ui.button("Cancel").clicked(),
                            ui.button("Use ability").clicked(),
                        )
                    })
                    .inner
                },
            );
            if dialog.should_close() || dialog.inner.0 {
                return None;
            }
            if !dialog.inner.1 {
                self.pending_activation = Some((id, modifiers));
                return None;
            }
            return Some((Answer::Choose(id), modifiers));
        }
        let answer = answer?;
        let modifiers = ui.input(table::click_modifiers);
        if let Answer::Choose(id) = &answer
            && self.view.playable.contains(id)
            && let Some(seat) = self.before_blocks(player)
            && possible_blocker(seat, *id).is_some()
        {
            self.pending_activation = Some((*id, modifiers));
            ui.ctx().request_repaint();
            return None;
        }
        Some((answer, modifiers))
    }

    pub(super) fn message(&self) -> &str {
        match &self.kind {
            GamePrompt::StartingPlayer(_) => "Choose who plays first",
            GamePrompt::MultiAmount { title, .. } if !title.is_empty() => title,
            GamePrompt::MultiAmount { .. } => "Assign amounts",
            GamePrompt::Mulligan(message)
            | GamePrompt::Other(message)
            | GamePrompt::Question { message, .. }
            | GamePrompt::Target { message, .. }
            | GamePrompt::Select { message, .. }
            | GamePrompt::Mana { message, .. }
            | GamePrompt::Ability { message, .. }
            | GamePrompt::Pile { message, .. }
            | GamePrompt::Amount { message, .. } => message,
            GamePrompt::Choice(choice) => &choice.message,
        }
    }

    /// The question as shown: without XMage's object tags ("Consider [de0]").
    pub(super) fn shown_message(&self) -> String {
        crate::announce::without_object_tags(self.message())
    }

    pub(super) fn confirm_key(&self) -> Option<Answer> {
        if self.all_attack().is_some() {
            return Some(Answer::Text(Some("special".into())));
        }
        match &self.kind {
            GamePrompt::Select { .. } => Some(Answer::Boolean(false)),
            GamePrompt::Mulligan(_) => Some(Answer::Boolean(false)),
            // Space never cancels a target choice; it finishes one with targets already picked,
            // and a scry or surveil, where finishing with none keeps every card on top.
            GamePrompt::Target {
                required: false,
                chosen,
                message,
                ..
            } if !chosen.is_empty() || library_split(message).is_some() => {
                Some(Answer::Boolean(false))
            }
            GamePrompt::Question { yes, .. } if yes == "Yes" || yes == "OK" => {
                Some(Answer::Boolean(true))
            }
            GamePrompt::Mana { confirm: true, .. } => Some(Answer::Boolean(true)),
            GamePrompt::Amount { .. } => self.amounts.first().copied().map(Answer::Integer),
            GamePrompt::MultiAmount { range, .. } => amounts_answer(range, &self.amounts),
            _ => None,
        }
    }

    /// A question of numbers, answered with its Confirm, Space or Enter as the stock client's
    /// number dialogs hold the keyboard; the keys that pass the turn wait until it is answered.
    pub(super) fn asks_amount(&self) -> bool {
        matches!(
            self.kind,
            GamePrompt::Amount { .. } | GamePrompt::MultiAmount { .. }
        )
    }

    /// XMage's All attack (its special button when you declare attackers), the main button while
    /// no attacker is chosen yet: attacking with everything is the usual choice, and No attacks
    /// sits beside it.
    pub(super) fn all_attack(&self) -> Option<&str> {
        match &self.kind {
            GamePrompt::Select {
                special: Some(label),
                combat: Some(_),
                ..
            } if self.view.step == "DECLARE_ATTACKERS"
                && !self
                    .view
                    .combat
                    .iter()
                    .any(|group| !group.attackers.is_empty()) =>
            {
                Some(label)
            }
            _ => None,
        }
    }

    /// Whether the prompt opens its own menu or window, which then takes the keys.
    pub(super) fn opens_window(&self) -> bool {
        matches!(
            self.kind,
            GamePrompt::Ability { .. } | GamePrompt::Choice(_)
        ) || self.has_card_choices()
    }

    /// Whether the prompt offers cards that aren't on the table, which open in a window.
    pub(super) fn has_card_choices(&self) -> bool {
        match &self.kind {
            GamePrompt::Target { cards, .. } => !cards.is_empty(),
            GamePrompt::Pile { .. } => true,
            _ => false,
        }
    }

    /// The cards this prompt shows, for the inspector.
    pub(super) fn cards(&self) -> Vec<&GameCard> {
        match &self.kind {
            GamePrompt::Target { cards, .. } => cards.iter().collect(),
            GamePrompt::Pile { piles, .. } => piles.iter().flatten().collect(),
            _ => Vec::new(),
        }
    }

    /// Cards to choose from, or piles to choose between, for the choice window.
    pub(super) fn card_choices(
        &self,
        ui: &mut egui::Ui,
        enabled: bool,
        answer: &mut Option<Answer>,
        orders: &mut Option<MatchAction>,
        draw: &mut CardDraw<'_>,
        width: f32,
    ) {
        ui.add_enabled_ui(enabled, |ui| match &self.kind {
            // Scry and surveil, as MTG Arena lays them out: what stays on top of your library
            // and what goes to the bottom or your graveyard, a click moving a card across.
            GamePrompt::Target {
                message,
                targets,
                chosen,
                cards,
                ..
            } if library_split(message).is_some() => {
                let (kept, moved) = library_split(message).unwrap_or_default();
                // Up to two cards side by side in each half, as [`card_window_size`] sizes it.
                let per_half = cards.len().clamp(1, 2);
                ui.columns(2, |columns| {
                    for ((label, picked), ui) in [(kept, false), (moved, true)]
                        .into_iter()
                        .zip(columns.iter_mut())
                    {
                        let row: Vec<&GameCard> = by_name(cards)
                            .into_iter()
                            .filter(|card| chosen.contains(&card.id) == picked)
                            .collect();
                        // Words left-aligned: a column justifies its text, which spread a
                        // heading's words across a narrow half (seen on archvillain, 2026-12-13).
                        let plain = egui::Layout::top_down(egui::Align::Min);
                        ui.with_layout(plain, |ui| {
                            ui.label(
                                RichText::new(format!("{} · {}", label.to_uppercase(), row.len()))
                                    .small()
                                    .strong()
                                    .color(theme::MUTED),
                            );
                        });
                        // Smaller when the half is narrow.
                        let gaps = 12.0 * per_half as f32;
                        let width = width
                            .min((ui.available_width() - gaps) / per_half as f32)
                            .max(60.0);
                        if row.is_empty() {
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), width * board::CARD_ASPECT),
                                plain,
                                |ui| {
                                    ui.set_min_height(width * board::CARD_ASPECT);
                                    ui.weak("Click a card to move it here");
                                },
                            );
                        }
                        ui.horizontal_wrapped(|ui| {
                            for card in row {
                                let look = Look {
                                    selectable: targets.contains(&card.id) || picked,
                                    chosen: picked,
                                    ..Look::default()
                                };
                                if draw.card(ui, card, width, look) {
                                    *answer = Some(Answer::Choose(card.id));
                                }
                            }
                        });
                    }
                });
            }
            // Ten cards or more, as a library search: by name, stacked in columns showing each
            // card's title, as the stock CardArea lays them out.
            GamePrompt::Target { targets, cards, .. } if stacked(cards) => {
                let sorted = by_name(cards);
                let height = width * board::CARD_ASPECT;
                let step = (height * NAME_STRIP).round();
                let columns = sorted.len().div_ceil(COLUMN_CARDS);
                let tallest = sorted.len().min(COLUMN_CARDS);
                let (_, area) = ui.allocate_space(egui::vec2(
                    columns as f32 * (width + COLUMN_GAP) - COLUMN_GAP,
                    height + (tallest - 1) as f32 * step,
                ));
                // Back to front, so a card's title stays on top of the one before it and a
                // click goes to the card it shows.
                for (index, card) in sorted.into_iter().enumerate() {
                    let (column, row) = (index / COLUMN_CARDS, index % COLUMN_CARDS);
                    let rect = egui::Rect::from_min_size(
                        area.min
                            + egui::vec2(column as f32 * (width + COLUMN_GAP), row as f32 * step),
                        egui::vec2(width, height),
                    );
                    let selectable = targets.contains(&card.id);
                    let look = Look {
                        selectable,
                        ..Look::default()
                    };
                    if draw.card_at(ui, rect, card, look) && selectable {
                        *answer = Some(Answer::Choose(card.id));
                    }
                }
            }
            // Fewer cards: one row, by name, as the stock CardArea's.
            GamePrompt::Target { targets, cards, .. } => {
                let sorted = by_name(cards);
                ui.horizontal_wrapped(|ui| {
                    for card in sorted {
                        let selectable = targets.contains(&card.id);
                        // A cell of known size, so the row wraps: egui wraps a row only for
                        // space asked for up front, never for a nested column.
                        let order_line = if card.ability && selectable {
                            ORDER_LINE
                        } else {
                            0.0
                        };
                        let cell = egui::vec2(width, width * board::CARD_ASPECT + order_line);
                        ui.allocate_ui_with_layout(
                            cell,
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                let look = Look {
                                    selectable,
                                    ..Look::default()
                                };
                                // A card that can't be chosen is only shown, as in the stock
                                // dialog; XMage would ask again.
                                if draw.card(ui, card, width, look) && selectable {
                                    *answer = Some(Answer::Choose(card.id));
                                }
                                // Triggers waiting to be ordered can be ordered the same way from
                                // now on, as in the stock client.
                                if card.ability && selectable {
                                    self.trigger_order(ui, card, orders);
                                }
                            },
                        );
                    }
                });
            }
            GamePrompt::Pile { piles, .. } => {
                for (index, cards) in piles.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        respond(
                            ui,
                            format!(
                                "Pile {} · {}",
                                index + 1,
                                crate::theme::counted(cards.len() as u64, "card", "cards")
                            ),
                            Answer::Boolean(index == 0),
                            answer,
                        );
                        // By name, as the stock piles' CardArea shows them.
                        ui.horizontal_wrapped(|ui| {
                            for card in by_name(cards) {
                                draw.card(ui, card, width, Look::default());
                            }
                        });
                    });
                }
            }
            _ => {}
        });
    }

    /// "Always first" and "always last" for a trigger, by this ability or by its rules text.
    pub(super) fn trigger_order(
        &self,
        ui: &mut egui::Ui,
        card: &GameCard,
        orders: &mut Option<MatchAction>,
    ) {
        crate::theme::menu_button(ui, "Order", |ui| {
            let mut choose = |ui: &mut egui::Ui, label: &str, order: MatchAction| {
                if ui.button(label).clicked() {
                    *orders = Some(order);
                    ui.close();
                }
            };
            choose(
                ui,
                PlayerAction::TriggerFirst(card.id).label(),
                MatchAction::ActionThenAnswer {
                    action: PlayerAction::TriggerFirst(card.id),
                    message_id: self.id,
                    answer: Answer::Choose(card.id),
                },
            );
            choose(
                ui,
                PlayerAction::TriggerLast(card.id).label(),
                // Then no answer, as the stock client sends, so XMage asks again without it.
                MatchAction::ActionThenAnswer {
                    action: PlayerAction::TriggerLast(card.id),
                    message_id: self.id,
                    answer: Answer::Refresh,
                },
            );
            if !card.first_rule.is_empty() {
                choose(
                    ui,
                    "Always put abilities with this text first",
                    MatchAction::Text {
                        action: TextAction::TriggerName { first: true },
                        text: card.first_rule.clone(),
                        answer: Some((self.id, Answer::Choose(card.id))),
                    },
                );
                choose(
                    ui,
                    "Always put abilities with this text last",
                    MatchAction::Text {
                        action: TextAction::TriggerName { first: false },
                        text: card.first_rule.clone(),
                        answer: Some((self.id, Answer::Refresh)),
                    },
                );
            }
            choose(
                ui,
                PlayerAction::ResetTriggerOrder.label(),
                MatchAction::Player(PlayerAction::ResetTriggerOrder),
            );
        });
    }

    /// The prompt's answers. `pass_detail` says where passing priority leads, under the
    /// main button.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        player: Uuid,
        enabled: bool,
        hint: &str,
        pass_detail: Option<&str>,
        can_undo: bool,
        answer: &mut Option<Answer>,
        orders: &mut Option<MatchAction>,
    ) {
        let id = self.id;
        let main = |ui: &mut egui::Ui, label: &str, value: Answer, answer: &mut Option<Answer>| {
            primary_answer(ui, label, None, hint, value, answer);
        };
        ui.add_enabled_ui(enabled, |ui| match &self.kind {
            GamePrompt::StartingPlayer(targets) => {
                // Your own seat's button first, so "Play first" keeps its place from game to
                // game whatever order the server lists the seats in.
                let mut seats: Vec<_> = self.view.players.iter().collect();
                seats.sort_by_key(|seat| seat.id != player);
                ui.horizontal_wrapped(|ui| {
                    for seat in seats {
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
                    main(ui, "Keep hand", Answer::Boolean(false), answer);
                    respond(ui, "Mulligan", Answer::Boolean(true), answer);
                });
            }
            GamePrompt::Question {
                yes,
                no,
                auto_answer,
                original_id,
                ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    if yes == "Yes" || yes == "OK" {
                        main(ui, yes, Answer::Boolean(true), answer);
                    } else {
                        respond(ui, yes, Answer::Boolean(true), answer);
                    }
                    respond(ui, no, Answer::Boolean(false), answer);
                    // XMage can answer the same question by itself for the rest of the game.
                    if let Some(text) = auto_answer {
                        // Two ways, as the stock client's: this question from this ability only,
                        // or this question from any source.
                        crate::theme::menu_button(ui, "Always", |ui| {
                            for (label, value) in [(yes, true), (no, false)] {
                                let ability = ui
                                    .add_enabled(
                                        original_id.is_some(),
                                        egui::Button::new(format!(
                                            "Always {label} for this question from this ability"
                                        )),
                                    )
                                    .on_hover_text(format!(
                                        "When this ability asks the same again, it is answered \
                                         {label} by itself. Forget it with the table's menu."
                                    ));
                                if let Some(original) = original_id
                                    && ability.clicked()
                                {
                                    *orders = Some(MatchAction::Text {
                                        action: TextAction::AutoAnswerAbility { yes: value },
                                        text: format!("{original}#{text}"),
                                        answer: Some((id, Answer::Boolean(value))),
                                    });
                                    ui.close();
                                }
                                if ui
                                    .button(format!("Always {label} for this question"))
                                    .on_hover_text(format!(
                                        "When the same is asked again, from any source, it is \
                                         answered {label} by itself. Forget it with the table's \
                                         menu."
                                    ))
                                    .clicked()
                                {
                                    *orders = Some(MatchAction::Text {
                                        action: TextAction::AutoAnswer { yes: value },
                                        text: text.clone(),
                                        answer: Some((id, Answer::Boolean(value))),
                                    });
                                    ui.close();
                                }
                            }
                            if ui.button(PlayerAction::ResetAutoAnswers.label()).clicked() {
                                *orders = Some(MatchAction::Player(PlayerAction::ResetAutoAnswers));
                                ui.close();
                            }
                        });
                    }
                });
            }
            GamePrompt::Target {
                targets,
                required,
                cards,
                chosen,
                ..
            } => {
                // Targets are chosen where they are: players by their seats, permanents and
                // spells on the table, and other cards in the window over the table.
                let seats = self
                    .view
                    .players
                    .iter()
                    .any(|seat| targets.contains(&seat.id));
                // XMage can ask with nothing to choose, as for the attacker a blocker should
                // block when it can block none of them; say why instead of leaving only Cancel.
                if targets.is_empty() && chosen.is_empty() {
                    let message = self.shown_message();
                    let text = if message.starts_with("Select attacker to block") {
                        let blocker = message
                            .lines()
                            .nth(1)
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .unwrap_or("This creature");
                        format!(
                            "{blocker} can't block any of the attackers: one with flying, \
                             menace or protection, say.{}",
                            if *required {
                                ""
                            } else {
                                " Cancel and choose another blocker."
                            }
                        )
                    } else {
                        "Nothing can be chosen for this now.".to_owned()
                    };
                    ui.colored_label(theme::WARNING, text);
                } else if seats || cards.len() < targets.len() {
                    ui.weak(if seats {
                        "Click a highlighted player or card."
                    } else {
                        "Click a highlighted card."
                    });
                }
                // As the stock client labels it: with nothing chosen the answer cancels, which
                // stops a spell being cast, so it isn't on Space; once targets are picked in a
                // choice of several, Done finishes with them.
                if !required {
                    if library_split(self.message()).is_some() {
                        // Scry and surveil: Done with nothing chosen keeps every card on top.
                        main(ui, "Done", Answer::Boolean(false), answer);
                    } else if chosen.is_empty() {
                        respond(ui, "Cancel", Answer::Boolean(false), answer);
                    } else {
                        main(ui, "Done", Answer::Boolean(false), answer);
                    }
                }
            }
            GamePrompt::Select { .. } if self.all_attack().is_some() => {
                let label = self.all_attack().unwrap_or("All attack").to_owned();
                ui.horizontal_wrapped(|ui| {
                    primary_answer(
                        ui,
                        &label,
                        None,
                        hint,
                        Answer::Text(Some("special".into())),
                        answer,
                    );
                    respond(ui, "No attacks", Answer::Boolean(false), answer);
                });
            }
            GamePrompt::Select {
                special, combat, ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    primary_answer(
                        ui,
                        pass_label(&self.view, combat.is_some()),
                        pass_detail.filter(|_| combat.is_none()),
                        hint,
                        Answer::Boolean(false),
                        answer,
                    );
                    if can_undo
                        && ui
                            .button("Undo")
                            .on_hover_text(
                                "Ask XMage to undo. Check the battlefield before passing.",
                            )
                            .clicked()
                    {
                        *orders = Some(MatchAction::Player(PlayerAction::Undo));
                    }
                    // Ctrl+click (Cmd+click on a Mac) sends the number 0, as the stock
                    // client's Done does; XMage takes either as Done.
                    if matches!(answer, Some(Answer::Boolean(false)))
                        && ui.input(|input| input.modifiers.command)
                    {
                        *answer = Some(Answer::Integer(0));
                    }
                    if let Some(label) = special {
                        respond(ui, label, Answer::Text(Some("special".into())), answer);
                    }
                    // MTG Arena's way back before the attack is confirmed: each attacker is
                    // taken back in turn, the first now ([`Prompt::cancel_attack_clicked`]).
                    if self.kind.declares_attackers() {
                        let back = self.kind.taken_back(&self.view, player);
                        let kept = &self.kept_attacking;
                        if let Some(first) = back.iter().find(|id| !kept.contains(id)) {
                            let before = answer.is_some();
                            respond(ui, "Cancel attack", Answer::Choose(*first), answer);
                            if !before && answer.is_some() {
                                self.cancel_attack_clicked = true;
                            }
                        }
                    }
                });
                if self.undo_requested {
                    ui.colored_label(
                        theme::WARNING,
                        "Undo requested. Check the battlefield before passing.",
                    );
                }
            }
            GamePrompt::Mana { confirm, .. } => {
                let plan = self.auto_pay(player);
                let mut clicked = false;
                ui.horizontal_wrapped(|ui| {
                    if *confirm {
                        main(ui, "Confirm", Answer::Boolean(true), answer);
                    }
                    // MTG Arena taps your lands for you; here the client picks them as clicks
                    // would, when lands that make one kind of mana can pay all of it.
                    if let Some(land) = plan {
                        let before = answer.is_some();
                        main(ui, "Auto-pay", Answer::Choose(land), answer);
                        clicked = !before && answer.is_some();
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
                if clicked {
                    self.auto_pay_clicked = true;
                }
            }
            GamePrompt::Ability { choices, .. } => {
                ui.weak("Choose from the menu by the card, or press its number.");
                respond(ui, "Cancel", ability_cancel(choices), answer);
            }
            GamePrompt::Choice(choice) => {
                if !choice.sub_message.is_empty() {
                    mana::label(ui, &choice.sub_message, |text| {
                        RichText::new(text).color(theme::MUTED)
                    });
                }
                ui.weak("Choose in the window over the table.");
                if !choice.required {
                    respond(ui, "Cancel", Answer::Text(None), answer);
                }
            }
            GamePrompt::Pile { .. } => {}
            GamePrompt::Amount { range, .. } => {
                // The question shows above already; XMage repeats it as the field's label, so a
                // label that only repeats it becomes a short one, and the field sits beside it.
                let mut shown = range.clone();
                shown.label = crate::announce::without_object_tags(&range.label);
                // Compared without spacing, case or a closing colon.
                let plain = |text: &str| {
                    text.split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .trim_end_matches(':')
                        .to_lowercase()
                };
                if plain(&shown.label) == plain(&self.shown_message()) {
                    shown.label = "Value".to_owned();
                }
                if amount_field(ui, &shown, &mut self.amounts[0]) {
                    *answer = Some(Answer::Integer(self.amounts[0]));
                }
                ui.label(
                    RichText::new(amount_limits(range))
                        .small()
                        .color(theme::MUTED),
                );
                // No Cancel: XMage 1.4.63 asks a number again until it gets one
                // (`HumanPlayer.getAmount`, `announceX`), and the stock dialog hides its button.
                // A spell with X is taken back at its targets or its payment.
                main(ui, "Confirm", Answer::Integer(self.amounts[0]), answer);
            }
            GamePrompt::MultiAmount {
                range,
                amounts,
                header,
                can_cancel,
                ..
            } => {
                if !header.is_empty() {
                    mana::label(ui, header, |text| RichText::new(text).color(theme::MUTED));
                }
                // Short labels, as the five colours of "Add mana", sit side by side, so the total
                // and Confirm stay in the prompt panel without scrolling.
                let short = amounts
                    .iter()
                    .all(|amount| amount.label.chars().count() <= 8);
                let mut entered = false;
                if short {
                    // As many to a row as the panel's width takes: three of the shortest, two
                    // of the colours with their names.
                    let widest = amounts
                        .iter()
                        .map(|amount| amount_row_width(ui, amount))
                        .fold(0.0_f32, f32::max);
                    let per_row =
                        (((ui.available_width() + 6.0) / (widest + 6.0)).floor() as usize).max(1);
                    let mut fields = amounts.iter().zip(&mut self.amounts).peekable();
                    while fields.peek().is_some() {
                        ui.horizontal(|ui| {
                            for (amount, value) in fields.by_ref().take(per_row) {
                                entered |= amount_field(ui, amount, value);
                                ui.add_space(6.0);
                            }
                        });
                    }
                } else {
                    for (amount, value) in amounts.iter().zip(&mut self.amounts) {
                        entered |= amount_field(ui, amount, value);
                    }
                }
                // The running total, as the stock dialog counts it: so many out of the most.
                let total: i64 = self.amounts.iter().map(|value| i64::from(*value)).sum();
                let valid = (i64::from(range.min)..=i64::from(range.max)).contains(&total);
                ui.label(
                    RichText::new(if range.min == range.max {
                        format!("{total} out of {}", range.max)
                    } else {
                        format!("{total} out of {} (at least {})", range.max, range.min)
                    })
                    .color(if valid { theme::ACCENT } else { theme::WARNING }),
                );
                // Enter in a field answers once the total fits, as Confirm does.
                if ui
                    .add_enabled(valid, egui::Button::new("Confirm"))
                    .clicked()
                    || (entered && valid)
                {
                    *answer = amounts_answer(range, &self.amounts);
                }
                if *can_cancel {
                    respond(ui, "Cancel", Answer::Boolean(false), answer);
                }
            }
            GamePrompt::Other(_) => {
                ui.weak("This XMage prompt is unavailable in the Rust client.");
            }
        });
    }
}

/// The answer to a question of several numbers, when their total is in its range: the numbers
/// in order, separated by spaces, as the stock dialog sends them.
fn amounts_answer(range: &Amount, amounts: &[i32]) -> Option<Answer> {
    let total: i64 = amounts.iter().map(|value| i64::from(*value)).sum();
    (i64::from(range.min)..=i64::from(range.max))
        .contains(&total)
        .then(|| {
            Answer::Text(Some(
                amounts
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            ))
        })
}
