//! Windows over the table: list choices, ability menus, the inspector, chat and the game's
//! dialogs.
use super::*;

impl MatchPanel {
    /// A choice from a list opens in a window over the table, as the stock choice dialog does.
    /// A click selects an item and a double-click or **Choose** confirms it; Up and Down move
    /// the selection, Enter chooses, and Escape cancels when the choice allows it. The search
    /// field filters as you type. Hovering an item shows its hint: a card or dungeon by name, an
    /// object in the game, or text.
    pub(super) fn choice_window(
        &mut self,
        context: &egui::Context,
        table: egui::Rect,
        store: &Store,
        images: &mut CardImages,
        enabled: bool,
        answer: &mut Option<Answer>,
    ) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let Prompt {
            id,
            kind,
            view,
            search,
            selected,
            special,
            order,
            ..
        } = prompt;
        let GamePrompt::Choice(choice) = &*kind else {
            return;
        };
        let order = order.get_or_insert_with(|| {
            choice_order(choice, self.deck_terms.as_ref(), &seen_terms(view))
        });
        // Headings only help when the list has more than one group.
        let grouped =
            order.first().map(|(group, _)| *group) != order.last().map(|(group, _)| *group);
        let query = search.to_lowercase();
        let (groups, shown): (Vec<Group>, Vec<&ChoiceItem>) = order
            .iter()
            .map(|(group, index)| (*group, &choice.items[*index]))
            .filter(|(_, item)| query.is_empty() || item.label.to_lowercase().contains(&query))
            .unzip();
        // The selection follows the search to the first match, so Enter takes it.
        if !shown
            .iter()
            .any(|item| Some(&item.key) == selected.as_ref())
        {
            *selected = shown.first().map(|item| item.key.clone());
        }
        let can_cancel = !choice.required;
        let empty_special = choice
            .special
            .as_ref()
            .is_some_and(|special| special.can_be_empty);
        let reply = |key: Option<&str>, special: bool| {
            Answer::Text(key.map(|key| {
                if special {
                    format!("#{key}")
                } else {
                    key.to_owned()
                }
            }))
        };

        let search_id = egui::Id::new(("choice-search", *id));
        let mut moved = false;
        let typing_elsewhere =
            context.wants_keyboard_input() && !context.memory(|memory| memory.has_focus(search_id));
        if enabled && !typing_elsewhere {
            let (up, down, enter, escape) = context.input(|input| {
                (
                    input.key_pressed(Key::ArrowUp),
                    input.key_pressed(Key::ArrowDown),
                    input.key_pressed(Key::Enter),
                    input.key_pressed(Key::Escape),
                )
            });
            let index = shown
                .iter()
                .position(|item| Some(&item.key) == selected.as_ref());
            let next = match (index, up, down) {
                (Some(index), true, _) => Some(index.saturating_sub(1)),
                (Some(index), _, true) => Some((index + 1).min(shown.len().saturating_sub(1))),
                (None, _, true) => Some(0),
                _ => None,
            };
            if let Some(item) = next.and_then(|index| shown.get(index)) {
                *selected = Some(item.key.clone());
                moved = true;
            }
            if enter && let Some(key) = selected.as_deref() {
                *answer = Some(reply(Some(key), *special));
            }
            if escape && can_cancel {
                *answer = Some(Answer::Text(None));
            }
        }

        let width = (table.width() * 0.5).clamp(320.0, 560.0);
        let mut chosen: Option<Answer> = None;
        let fresh = context.memory(|memory| memory.data.get_temp::<i64>(search_id) != Some(*id));
        egui::Window::new("Choose")
            .id(egui::Id::new("prompt-choice"))
            .default_pos(table.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .default_width(width)
            .max_width(width)
            .collapsible(false)
            .resizable(false)
            .constrain_to(table)
            .show(context, |ui| {
                ui.set_max_width(width);
                ui.add_enabled_ui(enabled, |ui| {
                    mana::label(ui, &choice.message, |text| RichText::new(text).strong());
                    if !choice.sub_message.is_empty() {
                        mana::label(ui, &choice.sub_message, |text| {
                            RichText::new(text).color(theme::MUTED)
                        });
                    }
                    if choice.search {
                        let field = ui.add(
                            egui::TextEdit::singleline(search)
                                .id(search_id)
                                .hint_text("Search")
                                .desired_width(f32::INFINITY),
                        );
                        // Ready to type into as it opens, unless you are typing elsewhere,
                        // such as in the chat.
                        if fresh && !typing_elsewhere {
                            field.request_focus();
                        }
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .max_height(table.height() * 0.55)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let mut heading = None;
                            for (item, group) in shown.iter().zip(&groups) {
                                if grouped && heading != Some(*group) {
                                    heading = Some(*group);
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(group.heading().to_uppercase())
                                            .small()
                                            .strong()
                                            .color(theme::MUTED),
                                    );
                                }
                                let is_selected = selected.as_deref() == Some(item.key.as_str());
                                let row = mana::list_item(ui, &item.label, is_selected);
                                if is_selected && moved {
                                    row.scroll_to_me(None);
                                }
                                let row = match &item.hint {
                                    Some(ChoiceHint::Text(text)) if text != &item.label => row
                                        .on_hover_ui(|ui| {
                                            ui.set_max_width(320.0);
                                            mana::label(ui, text.as_str(), |line| {
                                                RichText::new(line)
                                            });
                                        }),
                                    Some(ChoiceHint::Card(name) | ChoiceHint::Dungeon(name))
                                        if row.hovered() =>
                                    {
                                        let dungeon =
                                            matches!(item.hint, Some(ChoiceHint::Dungeon(_)));
                                        // The printing this game plays, when it has shown
                                        // the card; else the catalogue's.
                                        let card = match self.seen.named(name) {
                                            Some(card) if !dungeon => Some(card.clone()),
                                            _ => self
                                                .named
                                                .entry(name.clone())
                                                .or_insert_with(|| {
                                                    store
                                                        .card_named(name, dungeon)
                                                        .ok()
                                                        .flatten()
                                                        .map(|(printing, faces)| {
                                                            catalogue_card(&printing, &faces)
                                                        })
                                                })
                                                .clone(),
                                        };
                                        match card {
                                            Some(card) => row.on_hover_ui(|ui| {
                                                card_preview(ui, &card, images);
                                            }),
                                            None => row,
                                        }
                                    }
                                    Some(ChoiceHint::Object(object)) if row.hovered() => {
                                        match find_card(view, None, &self.hands, *object)
                                            .or_else(|| self.seen.object(*object))
                                        {
                                            Some(card) => row.on_hover_ui(|ui| {
                                                card_preview(ui, card, images);
                                            }),
                                            None => row,
                                        }
                                    }
                                    _ => row,
                                };
                                if row.double_clicked() {
                                    chosen = Some(reply(Some(&item.key), *special));
                                } else if row.clicked() {
                                    *selected = Some(item.key.clone());
                                }
                            }
                            if shown.is_empty() {
                                ui.weak("Nothing matches.");
                            }
                        });
                    if let Some(box_) = &choice.special {
                        let tick = ui.checkbox(special, &box_.text);
                        if !box_.hint.is_empty() {
                            tick.on_hover_text(&box_.hint);
                        }
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let ready = selected.is_some() || (*special && empty_special);
                        if ui.add_enabled(ready, theme::primary("Choose")).clicked() {
                            chosen = Some(reply(selected.as_deref(), *special));
                        }
                        if ui
                            .add_enabled(can_cancel, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            chosen = Some(Answer::Text(None));
                        }
                    });
                });
            });
        context.memory_mut(|memory| memory.data.insert_temp(search_id, *id));
        if chosen.is_some() {
            *answer = chosen;
        }
    }

    /// A card with several spells or abilities offers them in a menu at the pointer, which is
    /// on the card that was clicked, as the stock client's ability picker does. One click
    /// chooses; so do the number keys, and Escape cancels.
    pub(super) fn ability_menu(
        &mut self,
        context: &egui::Context,
        table: egui::Rect,
        answer: &mut Option<Answer>,
    ) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        let GamePrompt::Ability { message, choices } = &prompt.kind else {
            return;
        };
        let anchor = match self.ability_anchor {
            Some((id, at)) if id == prompt.id => at,
            _ => {
                let at = context
                    .input(|input| input.pointer.latest_pos())
                    .filter(|at| table.contains(*at))
                    .unwrap_or_else(|| table.center());
                self.ability_anchor = Some((prompt.id, at));
                at
            }
        };
        let done = choices.iter().find(|(id, _)| *id == ABILITY_DONE);
        // Keys go to a text field that has focus, such as the chat.
        if !context.wants_keyboard_input() {
            const NUMBERS: [Key; 9] = [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ];
            // As in the stock picker, a number picks the entry whose label starts with it.
            let typed = context.input(|input| {
                NUMBERS
                    .iter()
                    .position(|key| input.key_pressed(*key))
                    .map(|index| format!("{}.", index + 1))
            });
            if let Some((id, _)) = typed.and_then(|prefix| {
                choices
                    .iter()
                    .find(|(_, label)| label.trim_start().starts_with(&prefix))
            }) {
                *answer = Some(Answer::Choose(*id));
            }
            if let Some((id, _)) = done
                && context
                    .input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space))
            {
                *answer = Some(Answer::Choose(*id));
            }
            if context.input(|input| input.key_pressed(Key::Escape)) {
                *answer = Some(ability_cancel(choices));
            }
        }
        egui::Area::new(egui::Id::new(("ability-menu", prompt.id)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor + egui::vec2(6.0, 6.0))
            .constrain_to(table)
            .show(context, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(200.0);
                    ui.set_max_width(340.0);
                    mana::label(ui, &crate::announce::without_object_tags(message), |text| {
                        RichText::new(text).small().color(theme::MUTED)
                    });
                    ui.add_space(4.0);
                    // The server's own Done and Cancel, for the modes of a modal spell, come
                    // last under a line.
                    let (own, closing): (Vec<_>, Vec<_>) = choices
                        .iter()
                        .partition(|(id, _)| *id != ABILITY_DONE && *id != ABILITY_CANCEL);
                    for (id, label) in own {
                        if mana::menu_item(ui, label).clicked() {
                            *answer = Some(Answer::Choose(*id));
                        }
                    }
                    ui.separator();
                    for (id, label) in &closing {
                        if mana::menu_item(ui, label).clicked() {
                            *answer = Some(Answer::Choose(*id));
                        }
                    }
                    if closing.iter().all(|(id, _)| *id != ABILITY_CANCEL)
                        && mana::menu_item(ui, "Cancel").clicked()
                    {
                        *answer = Some(Answer::Boolean(false));
                    }
                });
            });
    }

    /// The card inspector: the card's picture beside its text, abilities explained.
    pub(super) fn show_inspector(
        &mut self,
        context: &egui::Context,
        images: &mut CardImages,
        area: egui::Rect,
    ) {
        let Some(card) = &self.inspected else {
            return;
        };
        // Sized to fit the table; a click beside it, its X or Escape closes it.
        let size = |pictures: f32| {
            ((area.height() - 110.0) / board::CARD_ASPECT)
                .min((area.width() - 360.0) / pictures - 10.0)
                .clamp(150.0, 320.0)
        };
        let pixels = context.pixels_per_point();
        // A double-faced card shows both faces side by side, the one in play first.
        let other = card.other_face.as_deref();
        let other_texture = other.and_then(|face| images.texture_fixed(face, size(2.0) * pixels));
        let pictures = 1.0 + f32::from(u8::from(other_texture.is_some()));
        let picture = size(pictures);
        let texture = images.texture_fixed(card, picture * pixels);
        let shown = crate::theme::modal(context, egui::Id::new("card-inspector"), |ui| {
            crate::theme::dialog_heading(ui, &card.name);
            ui.horizontal_top(|ui| {
                for texture in [&texture, &other_texture].into_iter().flatten() {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(picture, (picture * board::CARD_ASPECT).round()),
                        egui::Sense::hover(),
                    );
                    board::paint_picture(ui.painter(), rect, texture);
                }
                ui.vertical(|ui| {
                    ui.set_width(300.0);
                    board::card_text_with(ui, card, false);
                    if let Some(face) = other {
                        ui.separator();
                        ui.label(
                            RichText::new(if card.transformed {
                                "Front face"
                            } else {
                                "Other face"
                            })
                            .small()
                            .color(theme::MUTED),
                        );
                        board::card_text_with(ui, face, false);
                    }
                });
            });
        });
        if shown.should_close() {
            self.inspected = None;
        }
    }

    pub(super) fn show_chat(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        let chat = self.chat_enabled;
        let tracker = self.deck.is_some() && !self.watching();
        // The tabs, then Emotes, wrapping onto a second line when the column is narrow; a
        // button moves whole rather than squeezing its words.
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let other = self.library_open || self.mechanics_open;
            if ui
                .selectable_label(!self.log_selected && !other, "Chat")
                .clicked()
            {
                self.log_selected = false;
                self.library_open = false;
                self.mechanics_open = false;
            }
            if ui
                .selectable_label(self.log_selected && !other, "Game log")
                .clicked()
            {
                self.log_selected = true;
                self.library_open = false;
                self.mechanics_open = false;
            }
            // XMage Nexus's deck tracker: what is left in your library, and the odds of drawing it.
            if tracker
                && ui
                    .selectable_label(self.library_open, "Library")
                    .on_hover_text("The cards left in your library and your odds of drawing each")
                    .clicked()
            {
                self.library_open = true;
                self.mechanics_open = false;
            }
            // XMage Nexus's mechanics panel: what is in play beyond the cards, and who has it.
            let in_play = self.view.as_ref().map_or(0, |view| mechanics(view).len());
            let label = if in_play > 0 {
                format!("Mechanics · {in_play}")
            } else {
                "Mechanics".to_owned()
            };
            if ui
                .selectable_label(self.mechanics_open, label)
                .on_hover_text(
                    "What is in play beyond the cards: the monarch, the initiative, \
                     designations, poison and other player counters, emblems, dungeons and the \
                     Ring, with who has each and what it does",
                )
                .clicked()
            {
                self.mechanics_open = true;
                self.library_open = false;
            }
            // MTG Arena's emotes, sent as ordinary chat so every client shows them, and its
            // mute for this match.
        });
        if self.library_open && tracker {
            self.show_library(ui, store);
            return;
        }
        if self.mechanics_open {
            self.show_mechanics(ui);
            return;
        }
        // Without the match chat the game log still shows, as in a replay.
        if !self.chat_enabled && !self.log_selected {
            ui.weak("Match chat unavailable.");
            return;
        }
        if self.log_selected && self.log.is_empty() {
            ui.weak("Nothing in the game log yet.");
        }
        if !self.log_selected {
            // Never turned off and always under the same id, so whatever happens in the game
            // the keyboard stays in the box while you type.
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.chat_input)
                    .id(egui::Id::new("match-chat-input"))
                    .char_limit(500)
                    .hint_text("Message"),
            );
            if ui.input(|state| state.key_pressed(Key::F12)) {
                input.request_focus();
            }
            // Send, and MTG Arena's emotes (sent as ordinary chat so every client shows them)
            // with its mute for this match, beside it.
            let send = ui
                .horizontal(|ui| {
                    let send = ui
                        .add_enabled(
                            !self.chat_input.trim().is_empty(),
                            egui::Button::new("Send"),
                        )
                        .clicked();
                    if chat {
                        ui.menu_button("Emotes", |ui| {
                            for phrase in EMOTES {
                                if ui.button(phrase).clicked() {
                                    self.chat_queued = Some(phrase.to_owned());
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.checkbox(&mut self.muted, "Mute opponents")
                                .on_hover_text("Hide what the other players say in this match.");
                        });
                    }
                    send
                })
                .inner;
            let enter = input.lost_focus() && ui.input(|state| state.key_pressed(Key::Enter));
            if (send || enter) && !self.chat_input.trim().is_empty() {
                // Sent at the end of this frame, or once the server has answered a request
                // still out.
                self.chat_queued = Some(self.chat_input.clone());
                input.request_focus();
            }
        }
        let entries = if self.log_selected {
            &self.log
        } else {
            &self.chat
        };
        let me = self.view.as_ref().and_then(|view| {
            view.players
                .iter()
                .find(|player| Some(player.id) == view.player)
                .map(|player| player.name.clone())
        });
        let muted = self.muted && !self.log_selected;
        if muted {
            ui.weak("Opponents are muted.");
        } else if !self.log_selected && !self.muted_players.is_empty() {
            let mut names: Vec<&str> = self.muted_players.iter().map(String::as_str).collect();
            names.sort_unstable();
            ui.weak(format!("Muted: {}", names.join(", ")));
        }
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt(("match-activity-scroll", self.log_selected))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for entry in entries {
                    if muted && muted_line(entry, me.as_deref())
                        || !self.log_selected && muted_player(entry, &self.muted_players)
                    {
                        continue;
                    }
                    if self.log_selected
                        && let Some(pieces) = self.log_links.get(&entry.message_id)
                        && let Some(view) = &self.view
                    {
                        log_line(
                            ui,
                            pieces,
                            (view, self.prompt.as_ref(), &self.hands, &self.seen),
                            store,
                            images,
                        );
                        continue;
                    }
                    if entry.sender.is_empty() || self.log_selected {
                        mana::label(ui, &entry.message, |text| RichText::new(text));
                    } else {
                        crate::profanity::show_line(ui, entry, |ui, text| {
                            mana::label(ui, &text, |text| RichText::new(text));
                        });
                    }
                }
            });
    }

    /// The dialog of the message shown now: never the last message's, so it opens at its top,
    /// even with the same words. Two take turns, so what egui keeps of a dialog doesn't grow
    /// with every message (Codex, 2026-12-07); the one two back wasn't shown in between, which
    /// is enough for it to open afresh.
    pub(super) fn message_dialog(&self) -> egui::Id {
        egui::Id::new(("game-message", self.messages_dismissed % 2))
    }

    pub(super) fn show_dialogs(
        &mut self,
        context: &egui::Context,
        action: &mut Option<MatchAction>,
    ) {
        if self.shortcuts_open {
            let modal = crate::theme::modal(context, egui::Id::new("game-shortcuts"), |ui| {
                crate::theme::dialog_heading(ui, "Keyboard shortcuts");
                ui.label(
                    RichText::new("Change them on the Preferences screen's Keys tab.")
                        .small()
                        .color(theme::MUTED),
                );
                ui.add_space(6.0);
                egui::Grid::new("game-shortcuts-grid")
                    .num_columns(2)
                    .spacing([24.0, 6.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for command in Command::ALL {
                            ui.label(command.label());
                            let keys = self.keymap.hint(command);
                            ui.label(
                                RichText::new(if keys.is_empty() { "—".into() } else { keys })
                                    .strong(),
                            );
                            ui.end_row();
                        }
                        for (what, keys) in [
                            (
                                "Keep priority after casting",
                                "Ctrl+click (Cmd+click on a Mac)",
                            ),
                            (
                                "Pay a cost yourself while lands are tapped for you",
                                "Shift+click",
                            ),
                            ("Inspect a card, or the table's menu", "Right-click"),
                            ("Write in the chat", "F12"),
                            ("Interface size", "Ctrl and + or −, Ctrl+0"),
                            ("This list", "F1"),
                        ] {
                            ui.label(what);
                            ui.label(RichText::new(keys).strong());
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                ui.button("Close").clicked()
            });
            if modal.inner || modal.should_close() {
                self.shortcuts_open = false;
            }
        }
        if let Some(settings) = &mut self.settings {
            let response = crate::theme::modal(context, egui::Id::new("phase-stops"), |ui| {
                crate::theme::dialog_heading(ui, "Phase stops and priority");
                crate::theme::dialog_scroll_area(ui, "phase-stops")
                    .max_height(520.0)
                    .show(ui, |ui| {
                        game_preferences_form(ui, settings);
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
                crate::theme::modal(context, egui::Id::new("confirm-game-action"), |ui| {
                    crate::theme::dialog_heading(ui, command.label());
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
            let response = crate::theme::modal(context, egui::Id::new("game-error"), |ui| {
                crate::theme::dialog_heading(ui, "XMage reported a game error");
                ui.label(
                    "The server hit an error while running this game. \
                     Copy the report to send it to the server's operators.",
                );
                crate::theme::dialog_scroll_area(ui, "game-error")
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
            let response = crate::theme::modal(context, self.message_dialog(), |ui| {
                crate::theme::dialog_heading(ui, "Game message");
                ui.label(message);
                ui.button("OK").clicked()
            });
            if response.inner || response.should_close() {
                self.messages.pop_front();
                self.messages_dismissed += 1;
            }
        } else {
            self.show_result(context, true);
        }
    }

    /// The game's result, until it is closed. Between the games of a match it shows over the
    /// sideboard screen too, as the stock client's GameEndDialog does; there the table and its
    /// banner are hidden, so `after_banner` is false.
    pub fn show_result(&mut self, context: &egui::Context, after_banner: bool) {
        if let Some(result) = self.result.as_ref().filter(|_| {
            // At the end of a game the Victory or Defeat banner shows first, as in MTG Arena.
            let now = context.input(|input| input.time);
            self.result_open
                && !(after_banner
                    && self.ended
                    && self
                        .banner_since
                        .is_none_or(|since| now - since < BANNER_SECONDS + 1.0))
        }) {
            let response = crate::theme::modal(context, egui::Id::new("game-result"), |ui| {
                let heading = RichText::new(if result.game_info.is_empty() {
                    "Game over"
                } else {
                    &result.game_info
                });
                crate::theme::dialog_heading(
                    ui,
                    if result.won {
                        heading.color(Color32::from_rgb(126, 204, 148))
                    } else {
                        heading
                    },
                );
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
                // The game in numbers, as XMage Nexus ends a game.
                if let Some(stats) = &self.stats {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("THIS GAME")
                            .small()
                            .strong()
                            .color(theme::MUTED),
                    );
                    egui::Grid::new("game-result-stats")
                        .num_columns(2)
                        .spacing([14.0, 2.0])
                        .show(ui, |ui| {
                            let mut row = |label: &str, value: String| {
                                ui.label(RichText::new(label).color(theme::MUTED));
                                ui.label(value);
                                ui.end_row();
                            };
                            row("Turns", stats.turns.to_string());
                            row("Damage dealt", stats.damage_dealt.to_string());
                            row(
                                "Life lost",
                                if stats.life_gained > 0 {
                                    format!("{} (gained {})", stats.life_lost, stats.life_gained)
                                } else {
                                    stats.life_lost.to_string()
                                },
                            );
                            row("Spells cast", stats.spells_cast.to_string());
                            row(
                                "Creatures died",
                                format!(
                                    "{} of yours, {} of theirs",
                                    stats.creatures_died.0, stats.creatures_died.1
                                ),
                            );
                            if let Some((name, times)) = &stats.star {
                                row(
                                    "Your star",
                                    format!(
                                        "{name}, attacked {times} time{}",
                                        if *times == 1 { "" } else { "s" }
                                    ),
                                );
                            }
                        });
                    ui.add_space(4.0);
                }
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
                                name.push_str(" · out");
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

    pub(super) fn show_card_list(&mut self, context: &egui::Context) {
        let Some(list) = &self.card_list else {
            return;
        };
        let shown = crate::theme::modal(context, egui::Id::new("match-card-list"), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 320.0));
            crate::theme::dialog_heading(ui, &list.title);
            crate::theme::dialog_scroll_area(ui, "match-card-list")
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
        if shown.should_close() {
            self.card_list = None;
        }
    }
}
