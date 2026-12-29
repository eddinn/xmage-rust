//! Windows over the table: list choices, ability menus, the inspector, chat and the game's
//! dialogs.
use super::*;
use crate::theme::CardPopup;
use crate::theme::ShowScroll;

/// The inspector's pictures shown at most: the card and three that go with it.
const INSPECTOR_PICTURES: usize = 4;

impl MatchPanel {
    /// A choice from a list opens in a window over the table, as the stock choice dialog does.
    /// A click selects an item and a double-click or **Choose** confirms it; Up and Down move
    /// the selection, Enter chooses, and Escape cancels when the choice allows it. The search
    /// field filters as you type. Hovering an item shows its hint: a card or dungeon by name, an
    /// object in the game, or text. It opens in the middle of the table and is kept within the
    /// table and your dock below it, which it covers when the table alone is too small.
    pub(super) fn choice_window(
        &mut self,
        context: &egui::Context,
        (table, room): (egui::Rect, egui::Rect),
        store: &Store,
        images: &mut CardImages,
        enabled: bool,
        answer: &mut Option<Answer>,
    ) {
        let search_id = self
            .prompt
            .as_ref()
            .map(|prompt| egui::Id::new(("choice-search", prompt.id)));
        let keys_taken = self.keys_taken(context, search_id);
        let typing_elsewhere = self.typing_beside(context, search_id);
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
        if enabled && !keys_taken {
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
        // The whole window fits its room: the list takes what the window's other parts
        // (measured the frame before) leave of it, and at most 55 % of the table's height; a
        // long message scrolls in a fifth of it.
        let rest_id = egui::Id::new("prompt-choice-rest");
        let rest = context
            .data(|data| data.get_temp::<f32>(rest_id))
            .unwrap_or(160.0);
        let list_height = (room.height() - rest - 4.0)
            .min(table.height() * 0.55)
            .max(40.0);
        let (mut list_shown, mut list_lacking) = (0.0, 0.0);
        let mut chosen: Option<Answer> = None;
        let fresh = context.memory(|memory| memory.data.get_temp::<i64>(search_id) != Some(*id));
        let window = egui::Window::new("Choose")
            .id(egui::Id::new("prompt-choice"))
            .default_pos(table.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .default_width(width)
            .max_width(width)
            .collapsible(false)
            .resizable(false)
            .constrain_to(room)
            .show(context, |ui| {
                ui.set_max_width(width);
                ui.add_enabled_ui(enabled, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("message")
                        .scroll_source(crate::theme::SCROLL)
                        .max_height((table.height() * 0.2).max(40.0))
                        .auto_shrink([false, true])
                        .show_scroll(ui, |ui| {
                            linked_text(
                                ui,
                                (&choice.message, &choice.message_links),
                                (view, None, &self.hands, &self.seen),
                                (store, images),
                                |text| RichText::new(text).strong(),
                            );
                            if !choice.sub_message.is_empty() {
                                mana::label(ui, &choice.sub_message, |text| {
                                    RichText::new(text).color(theme::MUTED)
                                });
                            }
                        });
                    if choice.search {
                        let field = ui.add(
                            crate::theme::singleline(ui, search)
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
                    let list = egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .max_height(list_height)
                        .auto_shrink([false, true])
                        .show_scroll(ui, |ui| {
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
                                            Some(card) => row.card_popup(|ui| {
                                                card_preview(ui, &card, images);
                                            }),
                                            None => row,
                                        }
                                    }
                                    Some(ChoiceHint::Object(object)) if row.hovered() => {
                                        match find_card(view, None, &self.hands, *object)
                                            .or_else(|| self.seen.object(*object))
                                        {
                                            Some(card) => row.card_popup(|ui| {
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
                    list_shown = list.inner_rect.height();
                    // egui keeps a window within the size it had the frame before, so a list
                    // with more room now (a larger window, a shorter message) grows a step a
                    // frame; the room it lacks, taken now, sizes the window whole next frame.
                    let lacking = list.content_size.y.min(list_height) - list_shown;
                    if lacking > 0.5 {
                        ui.allocate_space(egui::vec2(0.0, lacking));
                        ui.ctx().request_repaint();
                        list_lacking = lacking;
                    }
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
        if let Some(window) = window {
            let measured = window.response.rect.height() - list_shown - list_lacking;
            if (measured - rest).abs() > 0.5 {
                context.data_mut(|data| data.insert_temp(rest_id, measured));
                context.request_repaint();
            }
        }
        context.memory_mut(|memory| memory.data.insert_temp(search_id, *id));
        if chosen.is_some() {
            *answer = chosen;
        }
    }

    /// A card with several spells or abilities offers them in a menu at the pointer, which is
    /// on the card that was clicked, as the stock client's ability picker does. One click
    /// chooses; so do the number keys; Escape or Backspace cancels; the mouse wheel and the
    /// arrow keys move the lit entry, and Enter takes it (with none lit, Enter and Space are
    /// the server's Done).
    pub(super) fn ability_menu(
        &mut self,
        context: &egui::Context,
        table: egui::Rect,
        answer: &mut Option<Answer>,
    ) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        let GamePrompt::Ability {
            message,
            choices,
            object,
        } = &prompt.kind
        else {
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
        // The card the menu is for, to tell its entries apart and show what was chosen for it.
        let card = object.and_then(|id| {
            self.view
                .as_ref()
                .and_then(|view| find_card(view, None, &self.hands, id))
                .or_else(|| self.seen.object(id))
        });
        let labels = ability_labels(card, choices);
        let notes = card.map(|card| card.notes.clone()).unwrap_or_default();
        let done = choices.iter().find(|(id, _)| *id == ABILITY_DONE);
        // The entries in the order shown: the card's own, then under a line the server's Done
        // and Cancel, or a Cancel of the client's own.
        let (own, closing): (Vec<_>, Vec<_>) = choices
            .iter()
            .zip(&labels)
            .map(|((id, _), label)| (Answer::Choose(*id), label.as_str()))
            .partition(|(answer, _)| {
                !matches!(answer, Answer::Choose(id) if *id == ABILITY_DONE || *id == ABILITY_CANCEL)
            });
        let own_count = own.len();
        let mut entries = own;
        let own_cancel = closing
            .iter()
            .all(|(answer, _)| !matches!(answer, Answer::Choose(id) if *id == ABILITY_CANCEL));
        entries.extend(closing);
        if own_cancel {
            entries.push((Answer::Boolean(false), "Cancel"));
        }
        let area_id = egui::Id::new(("ability-menu", prompt.id));
        let last_rect = context.memory(|memory| memory.area_rect(area_id));
        let mut lit = self
            .ability_highlight
            .filter(|(shown, _)| *shown == prompt.id)
            .map(|(_, index)| index.min(entries.len().saturating_sub(1)));
        let lit_before = lit;
        // Keys go to the field you type in, such as the chat, or to a dialog or menu above.
        if !self.keys_taken(context, None) {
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
            let (up, down, enter, space, cancel) = context.input(|input| {
                (
                    input.key_pressed(Key::ArrowUp),
                    input.key_pressed(Key::ArrowDown),
                    input.key_pressed(Key::Enter),
                    input.key_pressed(Key::Space),
                    input.key_pressed(Key::Escape) || input.key_pressed(Key::Backspace),
                )
            });
            if up || down {
                lit = Some(step_lit(lit, if up { -1 } else { 1 }, entries.len()));
            }
            if enter && let Some(index) = lit {
                *answer = entries.get(index).map(|(answer, _)| answer.clone());
            } else if let Some((id, _)) = done
                && (enter || space)
            {
                *answer = Some(Answer::Choose(*id));
            }
            if cancel {
                *answer = Some(ability_cancel(choices));
            }
        }
        // The mouse wheel over the menu moves the lit entry, as the stock picker's.
        let covered = crate::theme::modal_open(context);
        let wheel = context.input(|input| {
            input
                .pointer
                .hover_pos()
                .filter(|at| !covered && last_rect.is_some_and(|rect| rect.contains(*at)))
                .map_or(0.0, |_| input.raw_scroll_delta.y)
        });
        if wheel != 0.0 {
            lit = Some(step_lit(
                lit,
                if wheel > 0.0 { -1 } else { 1 },
                entries.len(),
            ));
        }
        // An entry lit by a key or the wheel scrolls into view in a menu taller than the table.
        let moved = lit != lit_before;
        self.ability_highlight = lit.map(|index| (prompt.id, index));
        // Beside the pointer, moved back inside the table by the size the menu took last
        // frame: egui doesn't move an area placed at a fixed spot (one ran off the table's
        // right edge at the table's centre).
        let mut at = anchor + egui::vec2(6.0, 6.0);
        if let Some(last) = last_rect {
            at.x = at.x.min(table.right() - last.width()).max(table.left());
            at.y = at.y.min(table.bottom() - last.height()).max(table.top());
        }
        egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .constrain_to(table)
            .show(context, |ui| {
                let frame = egui::Frame::popup(ui.style());
                // A menu taller than the table scrolls by its bar; the wheel moves the lit
                // entry, as above.
                let room = (table.height() - frame.total_margin().sum().y - 2.0).max(60.0);
                frame.show(ui, |ui| {
                    ui.set_min_width(200.0);
                    ui.set_max_width(340.0);
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR)
                        .max_height(room)
                        .show_scroll(ui, |ui| {
                            mana::label(
                                ui,
                                &crate::announce::without_object_tags(message),
                                |text| RichText::new(text).small().color(theme::MUTED),
                            );
                            // What was chosen for the card, as its text shows it.
                            for note in &notes {
                                mana::label(ui, note, |text| {
                                    RichText::new(text).small().color(theme::INFO)
                                });
                            }
                            ui.add_space(4.0);
                            // The server's own Done and Cancel, for the modes of a modal spell,
                            // come last under a line.
                            for (index, (entry, label)) in entries.iter().enumerate() {
                                if index == own_count {
                                    ui.separator();
                                }
                                let row = mana::list_item(ui, label, lit == Some(index));
                                if moved && lit == Some(index) {
                                    row.scroll_to_me(None);
                                }
                                if row.clicked() {
                                    *answer = Some(entry.clone());
                                }
                            }
                        });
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
        // The card with what goes with it side by side, the one in play first: a double-faced
        // card's other face, a face-down card's real card, the card a copy is, the cards a
        // mutated creature is merged with. Up to four pictures; the text names them all.
        let related = card.related();
        let pictures = (1 + related.len()).min(INSPECTOR_PICTURES);
        let picture = size(pictures as f32);
        let textures: Vec<_> = std::iter::once(card)
            .chain(related.iter().map(|(_, other)| *other))
            .take(pictures)
            .filter_map(|shown| images.texture_fixed(shown, picture * pixels))
            .collect();
        // Which of the cards shown has no picture to be had, as the stock tooltip's "Missing
        // image" line.
        let missing: Vec<bool> = std::iter::once(card)
            .chain(related.iter().map(|(_, other)| *other))
            .map(|shown| images.missing(shown, picture * pixels))
            .collect();
        let shown = crate::theme::modal(context, egui::Id::new("card-inspector"), |ui| {
            crate::theme::dialog_heading(ui, &card.name);
            ui.horizontal_top(|ui| {
                for texture in &textures {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(picture, (picture * board::CARD_ASPECT).round()),
                        egui::Sense::hover(),
                    );
                    board::paint_picture(ui.painter(), rect, texture);
                }
                ui.vertical(|ui| {
                    ui.set_width(300.0);
                    board::card_text_with(ui, card, false, &mut images.icons);
                    board::missing_image(ui, card, missing[0]);
                    for (index, (what, other)) in related.iter().enumerate() {
                        ui.separator();
                        ui.label(RichText::new(*what).small().color(theme::MUTED));
                        board::card_text_with(ui, other, false, &mut images.icons);
                        board::missing_image(
                            ui,
                            other,
                            missing.get(index + 1).copied().unwrap_or(false),
                        );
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
            self.outbox.show_failure(ui);
            let input = ui.add(
                crate::theme::singleline(ui, &mut self.outbox.draft)
                    .id(egui::Id::new(CHAT_INPUT))
                    .char_limit(500)
                    .hint_text("Message"),
            );
            // Send, and MTG Arena's emotes (sent as ordinary chat so every client shows them)
            // with its mute for this match, beside it.
            let send = ui
                .horizontal(|ui| {
                    let send = ui
                        .add_enabled(
                            !self.outbox.draft.trim().is_empty(),
                            egui::Button::new("Send"),
                        )
                        .clicked();
                    if chat {
                        crate::theme::menu_button(ui, "Emotes", |ui| {
                            for phrase in EMOTES {
                                if ui.button(phrase).clicked() {
                                    self.outbox.emote(phrase);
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
            // The mute and retry notices take the hint's place in the smallest dock.
            if !self.muted && self.muted_players.is_empty() && self.outbox.unconfirmed().is_none() {
                ui.label(
                    RichText::new(crate::chat_text::HINT)
                        .small()
                        .color(theme::MUTED),
                );
            }
            let enter = input.lost_focus() && ui.input(|state| state.key_pressed(Key::Enter));
            if (send || enter) && !self.outbox.draft.trim().is_empty() {
                // Sent at the end of this frame, or once the server has answered a request
                // still out.
                self.outbox.submit();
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
            let label = format!("Muted: {}", names.join(", "));
            ui.add(egui::Label::new(RichText::new(&label).weak()).truncate())
                .on_hover_text(label);
        }
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt(("match-activity-scroll", self.log_selected))
            // The default minimum can place the last line outside the card's clip.
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_scroll(ui, |ui| {
                crate::sizes::use_chat_font(ui);
                for entry in entries {
                    if muted && muted_line(entry, me.as_deref())
                        || !self.log_selected && muted_player(entry, &self.muted_players)
                    {
                        continue;
                    }
                    if self.log_selected {
                        // Stamped with its time and turn ("14:05, T3: ") as the stock log, and
                        // orange where XMage asks for it.
                        let lead = crate::chat_text::lead(ui, entry, false);
                        let colour = crate::chat_text::words_colour(ui, entry);
                        match (self.log_links.get(&entry.message_id), &self.view) {
                            (Some(pieces), Some(view)) => log_line(
                                ui,
                                &lead,
                                pieces,
                                colour,
                                (view, self.prompt.as_ref(), &self.hands, &self.seen),
                                store,
                                images,
                            ),
                            _ => {
                                crate::chat_text::plain_log_line(ui, &lead, &entry.message, colour)
                            }
                        }
                        continue;
                    }
                    // A player's line may name cards in double brackets and hold links; it
                    // starts with its time, turn and speaker in the stock chat's colours.
                    let lead = crate::chat_text::lead(
                        ui,
                        entry,
                        me.as_deref().is_some_and(|me| me == entry.sender),
                    );
                    let colour = crate::chat_text::words_colour(ui, entry);
                    let style = |text: &str| {
                        let text = RichText::new(text);
                        match colour {
                            Some(colour) => text.color(colour),
                            None => text,
                        }
                    };
                    if entry.sender.is_empty() {
                        crate::chat_text::line(ui, &lead, &entry.message, style, store, images);
                    } else {
                        crate::profanity::show_line(ui, entry, &lead, |ui, text| {
                            crate::chat_text::line(ui, &lead, text, style, store, images);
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
            let modal = crate::theme::modal(context, egui::Id::new(SHORTCUTS), |ui| {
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
                        for (what, keys) in shortcut_rows(&self.keymap) {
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
                    .show_scroll(ui, |ui| {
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
                            "Ask the table to return to the start of the turn {} ago?",
                            crate::theme::counted(u64::from(turns.unsigned_abs()), "turn", "turns")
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
                crate::theme::dialog_heading(ui, GAME_ERROR_TYPE);
                // Stock's note: a game error is the server's, so XMage's own issues take it.
                ui.label(
                    "The server hit an error while running this game. You can report bugs and \
                     create new feature requests at github: https://github.com/magefree/mage/issues",
                );
                crate::theme::dialog_scroll_area(ui, "game-error")
                    .max_height(320.0)
                    .show_scroll(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(error).monospace()).selectable(true));
                    });
                ui.horizontal(|ui| {
                    let copy = ui.button("Copy error to clipboard").clicked();
                    ui.hyperlink_to(
                        "Open github and create bug report",
                        bug_report_link(GAME_ERROR_TYPE, error),
                    );
                    (copy, ui.button("Close").clicked())
                })
                .inner
            });
            if response.inner.0 {
                context.copy_text(error.clone());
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
                    // The stock game and match lengths, their times on hover.
                    let times = |(start, end): (i64, i64)| {
                        format!(
                            "{} - {}",
                            crate::clock::local_date_time(start).unwrap_or_default(),
                            crate::clock::local_date_time(end).unwrap_or_default()
                        )
                    };
                    if let Some(duration) = result.duration {
                        let label = ui.label(format!(
                            "Game length · {}",
                            crate::clock::duration(duration.as_secs())
                        ));
                        if let Some(game) = result.game_times {
                            label.on_hover_text(times(game));
                        }
                    }
                    if let Some(span) = result.match_times {
                        ui.label(format!(
                            "Match length · {}",
                            crate::clock::duration(((span.1 - span.0).max(0) / 1000) as u64)
                        ))
                        .on_hover_text(times(span));
                    }
                });
                // The stock match score, as the server words it.
                if !result.score.is_empty() {
                    ui.label(format!("Score · {}", result.score));
                }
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
                            row(
                                "Life lost by opponents",
                                stats.opponents_life_lost.to_string(),
                            );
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

    pub(super) fn show_card_list(&mut self, context: &egui::Context, store: &Store) {
        let Some(list) = &mut self.card_list else {
            return;
        };
        let shown = crate::theme::modal(context, egui::Id::new("match-card-list"), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 320.0));
            crate::theme::dialog_heading(ui, &list.title);
            crate::theme::dialog_scroll_area(ui, "match-card-list")
                .max_height(440.0)
                .show_scroll(ui, |ui| {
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
            // A viewed deck saves to your decks, as stock's view mode has SAVE.
            if let Some(name) = list.deck_name.clone() {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Save deck")
                        .on_hover_text("Saves this deck to your decks, to open in the deck editor.")
                        .clicked()
                    {
                        list.saved = Some(
                            match list
                                .deck(&name)
                                .and_then(|deck| store.save_deck(&deck, None))
                            {
                                Ok(_) => format!("Saved to your decks as \"{name}\"."),
                                Err(error) => format!("Not saved: {error:#}"),
                            },
                        );
                    }
                    if let Some(saved) = &list.saved {
                        ui.weak(saved);
                    }
                });
            }
        });
        if shown.should_close() {
            self.card_list = None;
        }
    }
}

/// The game's keys and mouse moves, as the shortcuts list (F1) shows them: the commands with
/// their keys from your keymap ("—" for none), then the fixed ones.
pub(super) fn shortcut_rows(keymap: &Keymap) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Command::ALL
        .into_iter()
        .map(|command| {
            let keys = keymap.hint(command);
            let keys = if keys.is_empty() { "—".into() } else { keys };
            (command.label().to_owned(), keys)
        })
        .collect();
    rows.extend(
        [
            (
                "Keep priority after casting",
                "Ctrl+click, Ctrl+Enter or Ctrl+Space (Cmd on a Mac)",
            ),
            (
                "Pay a cost yourself while lands are tapped for you",
                "Shift+click",
            ),
            (
                "Use the first mana ability of what you tap, while held",
                "Alt+1 (Option+1 on a Mac)",
            ),
            ("See a card enlarged", "Rest the pointer on it"),
            (
                "See the card under the pointer enlarged at once",
                "Hold Alt+E (Option+E on a Mac)",
            ),
            (
                "See its other face, or the card it really is (face down or a copy), at once",
                "Hold Alt+S (Option+S on a Mac)",
            ),
            (
                "A permanent's other face, or the cards with it",
                "Mouse wheel down over it (up goes back)",
            ),
            ("Inspect a card, or the table's menu", "Right-click"),
            ("Interface size", "Ctrl and + or −, Ctrl+0"),
            ("This list", "F1"),
        ]
        .map(|(what, keys)| (what.to_owned(), keys.to_owned())),
    );
    rows
}

/// Stock's link for a bug report on XMage's issues: labelled a bug, titled with the error and
/// holding the whole report.
pub(super) fn bug_report_link(title: &str, report: &str) -> String {
    format!(
        "https://github.com/magefree/mage/issues/new?labels=bug&title={}&body={}",
        form_encoded(title),
        form_encoded(report)
    )
}

/// Text encoded as Java's `URLEncoder` encodes it: letters, digits and `.-*_` stay, a space
/// becomes `+`, and every other byte of its UTF-8 is `%XX`.
fn form_encoded(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => {
                encoded.push(byte as char);
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}
