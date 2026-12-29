//! Each player's seat on the table: sidebar, life, mana pool, battlefield, zones and the
//! stack column, with what clicking them does.
use super::*;
use crate::theme::ShowScroll;

pub(super) struct BoardInteraction<'a> {
    /// Cards not to draw this frame, as a spell rising to the middle of the table.
    pub(super) hidden: HashSet<Uuid>,
    /// Combat damage each commander dealt each player: the player, the commander, the amount.
    pub(super) commander_damage: Vec<(Uuid, String, i64)>,
    pub(super) player: Option<Uuid>,
    pub(super) answer: &'a mut Option<Answer>,
    pub(super) prompt: Option<&'a Prompt>,
    pub(super) draw: CardDraw<'a>,
    pub(super) width: f32,
    pub(super) attackers: &'a HashSet<Uuid>,
    pub(super) blockers: &'a HashSet<Uuid>,
    pub(super) now: f64,
    pub(super) life: &'a HashMap<Uuid, LifeMark>,
    /// Seconds since the view arrived, for the clock of the player with priority; none where
    /// the clocks stand still.
    pub(super) clock_elapsed: Option<f64>,
    pub(super) menus: SeatMenus,
    /// A player action chosen from a seat's menu this frame.
    pub(super) request: Option<PlayerAction>,
    /// A mute or ignore chosen from another player's seat menu this frame.
    pub(super) talk: Option<SeatTalk>,
    /// Permanents new since your last turn, glowing while the turn recap shows.
    pub(super) fresh: HashSet<Uuid>,
    /// Seconds since each permanent landed, for its burst of light.
    pub(super) landed: HashMap<Uuid, f32>,
}

/// The cards of your deck's main section still to draw, by name with how many, and the names
/// all drawn or played: the deck less what is in your hand, on your battlefield, in your
/// graveyard, exile and command zone (tokens aside).
pub(super) fn library_cards(
    deck: &Deck,
    view: &GameView,
    mine: &GamePlayer,
) -> (Vec<(String, u64)>, Vec<String>) {
    // By card, whatever the printing, in the deck's order.
    let mut cards: Vec<(String, u64)> = Vec::new();
    for entry in &deck.section(Zone::Main).entries {
        match cards
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(&entry.name))
        {
            Some((_, count)) => *count += u64::from(entry.quantity),
            None => cards.push((entry.name.clone(), u64::from(entry.quantity))),
        }
    }
    let in_deck = |name: &str| {
        cards
            .iter()
            .any(|(card, _)| card.eq_ignore_ascii_case(name))
    };
    let mut seen: HashMap<String, u64> = HashMap::new();
    for card in view
        .hand
        .iter()
        .chain(mine.permanents())
        .chain(&mine.graveyard)
        .chain(&mine.exile)
        .chain(&mine.command)
        .filter(|card| !card.token)
    {
        // A card showing its other face, as a transformed Delver of Secrets (Insectile
        // Aberration) or a modal card played as its back, counts as the deck names it.
        let name = match &card.other_face {
            Some(other) if !in_deck(&card.name) && in_deck(&other.name) => &other.name,
            _ => &card.name,
        };
        *seen.entry(name.to_lowercase()).or_default() += 1;
    }
    let mut left = Vec::new();
    let mut gone = Vec::new();
    for (name, quantity) in cards {
        let used = seen.get(&name.to_lowercase()).copied().unwrap_or(0);
        match quantity.saturating_sub(used) {
            0 => gone.push(name),
            remaining => left.push((name, remaining)),
        }
    }
    (left, gone)
}

/// What the seat menus offer.
#[derive(Default)]
pub(super) struct SeatMenus {
    /// The local player may act: deck views and their own settings.
    pub(super) player_actions: bool,
    /// Players and spectators may ask another player to show their hand.
    pub(super) hand_requests: bool,
    pub(super) modes: PlayModes,
    /// Players whose hands you already see.
    pub(super) shown: Vec<String>,
    /// Players muted in this match.
    pub(super) muted: HashSet<String>,
    /// Players on your ignore list for this server.
    pub(super) ignored: Vec<String>,
}

/// One game's mana payment and hand request settings, which XMage keeps per game.
#[derive(Clone, Copy)]
pub(super) struct PlayModes {
    pub(super) auto_payment: bool,
    pub(super) restricted: bool,
    pub(super) first_ability: bool,
    pub(super) hand_requests: bool,
}

impl Default for PlayModes {
    fn default() -> Self {
        Self::from_preferences(&GamePreferences::default())
    }
}

impl PlayModes {
    pub(super) fn from_preferences(preferences: &GamePreferences) -> Self {
        Self {
            auto_payment: preferences.automatic_mana,
            restricted: preferences.restricted_mana,
            first_ability: preferences.first_mana_ability,
            hand_requests: preferences.allow_hand_requests,
        }
    }
}

impl BoardInteraction<'_> {
    /// Draws every seat in its fixed region: the player's sidebar on the left and the
    /// battlefield beside it, its cards fitted so nothing scrolls.
    pub(super) fn seats(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        local: Option<&GamePlayer>,
        area: egui::Rect,
    ) {
        let mut seats: Vec<_> = view
            .players
            .iter()
            .filter(|entry| Some(entry.id) != self.player)
            .collect();
        seats.extend(local);
        // The local player, or the last seat for a spectator, sits at the bottom; seats above
        // are mirrored so every player's lands face their own edge.
        let bottom = seats.len().saturating_sub(1);
        let regions = board::seat_regions(area, seats.len(), LAYOUT_GAP);
        let mut smallest = f32::INFINITY;
        for (index, (seat, region)) in seats.iter().zip(&regions).enumerate() {
            let top = index != bottom;
            glass(ui.painter(), *region, seat.active);
            let inner = region.shrink(board::SEAT_MARGIN);
            let panel = crate::sizes::factor(crate::sizes::Area::PlayerPanel);
            let sidebar = egui::Rect::from_min_size(
                inner.min,
                egui::vec2(
                    (SIDEBAR_WIDTH * panel).min(inner.width() * 0.45),
                    inner.height(),
                ),
            );
            let field = egui::Rect::from_min_max(
                egui::pos2(sidebar.right() + board::SEAT_MARGIN + 1.0, inner.top()),
                inner.max,
            );
            ui.painter().vline(
                sidebar.right() + board::SEAT_MARGIN / 2.0,
                inner.y_range(),
                egui::Stroke::new(1.0_f32, Color32::from_white_alpha(14)),
            );
            let mut side_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(sidebar)
                    .id_salt(("seat-side", seat.id)),
            );
            side_ui.set_clip_rect(sidebar.expand(4.0).intersect(ui.clip_rect()));
            // Labels in the seat don't take clicks for text selection, so a click on a name or
            // a status line still chooses the player.
            side_ui.style_mut().interaction.selectable_labels = false;
            // The player panel size scales its text and avatar, as stock's panel scale does.
            side_ui.style_mut().text_styles =
                crate::sizes::text_styles(crate::sizes::factor(crate::sizes::Area::Text) * panel);
            // A player you may choose, as a target or otherwise, is chosen by a click on their
            // seat, as on the avatar in the stock client. The seat's own buttons sit above this
            // and keep their clicks.
            let picked = self.chosen(seat.id);
            let choice = self.legal(seat.id).then(|| {
                ui.interact(
                    sidebar.expand(2.0),
                    egui::Id::new(("seat-choice", seat.id)),
                    egui::Sense::click(),
                )
            });
            // A crowded seat in a small window holds more than the sidebar's height: it
            // scrolls, its bar in view (the layout sweep found the mana pool
            // and Options cut off at 1280 × 900, 2026-12-12).
            egui::ScrollArea::vertical()
                .scroll_source(crate::theme::SCROLL)
                .id_salt(("seat-side-scroll", seat.id))
                .auto_shrink([false, false])
                .show_scroll(&mut side_ui, |ui| {
                    self.seat_sidebar(ui, seat, Some(seat.id) == self.player, sidebar.height());
                });
            if let Some(choice) = choice {
                let breath = breath(ui, 4.0);
                let outline = sidebar.expand(3.0);
                let painter = ui.painter();
                if choice.hovered() {
                    painter.rect_filled(outline, 10.0, theme::ACCENT.gamma_multiply(0.1));
                }
                // A player picked already keeps a steady ring; one you may pick breathes.
                let strength = if picked { 1.0 } else { 0.45 + 0.4 * breath };
                painter.rect_stroke(
                    outline,
                    10.0,
                    egui::Stroke::new(
                        if picked { 3.0_f32 } else { 2.0 },
                        theme::ACCENT.gamma_multiply(strength),
                    ),
                    egui::StrokeKind::Outside,
                );
                let name = if Some(seat.id) == self.player {
                    "yourself".to_owned()
                } else {
                    seat.name.clone()
                };
                if choice
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if picked {
                        format!("{name} is chosen; click to unchoose")
                    } else {
                        format!("Choose {name}")
                    })
                    .clicked()
                {
                    *self.answer = Some(Answer::Choose(seat.id));
                }
            }

            let open: Vec<usize> = self
                .open_zones(ui.ctx(), seat)
                .iter()
                .map(|(_, cards)| cards.len())
                .collect();
            let width = board::fit_width_within(
                field.size(),
                board::battlefield_widths(),
                |width, inner| {
                    board::seat_height(width, inner, seat, top, &open, &|id| self.pile_role(id))
                },
            );
            smallest = smallest.min(width);
            self.width = width;
            // Lands sit at each player's own edge of the table.
            let layout = if top {
                egui::Layout::top_down(egui::Align::Min)
            } else {
                egui::Layout::bottom_up(egui::Align::Min)
            };
            let mut seat_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(field)
                    .layout(layout)
                    .id_salt(("seat", seat.id)),
            );
            seat_ui.set_clip_rect(region.intersect(ui.clip_rect()));
            // Even the smallest cards may not fit a crowded seat in a small window (the
            // layout sweep found the rewind view's rows cut at the seat's foot, 2026-12-12):
            // a field whose cards ran past it last frame scrolls, its bar in view, the bottom
            // seat kept at its lands. Measured as drawn, since the rows pack tighter than the
            // fit's estimate.
            let overflow_id = egui::Id::new(("seat-overflow", seat.id));
            let overflow: Option<f32> = ui.ctx().data(|data| data.get_temp(overflow_id));
            let drawn = if let Some(height) = overflow {
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("seat-field-scroll", seat.id))
                    .auto_shrink([false, false])
                    .stick_to_bottom(!top)
                    .show_scroll(&mut seat_ui, |ui| {
                        let width = ui.available_width();
                        // Measured without the height it had, so a field that fits again
                        // stops scrolling.
                        ui.allocate_ui_with_layout(egui::vec2(width, height), layout, |ui| {
                            // Kept to the field only while it has something to scroll to: a
                            // field a point or two over draws its cards' edges past it.
                            let kept = height > field.height() + theme::HIDDEN_LEAST;
                            self.battlefield(ui, seat, top, kept);
                            ui.min_rect().height()
                        })
                        .inner
                    })
                    .inner
            } else {
                self.battlefield(&mut seat_ui, seat, top, false);
                seat_ui.min_rect().height()
            };
            // It stops scrolling only once it fits with room to spare, so a field right at
            // its edge doesn't switch every frame.
            // It starts only past the least that counts as hidden: a point or two over is
            // the cards' edges, drawn past the field, and no reason to scroll it.
            let over = if overflow.is_some() {
                field.height() - 4.0
            } else {
                field.height() + theme::HIDDEN_LEAST
            };
            let now = (drawn > over).then_some(drawn);
            if now.map(f32::round) != overflow.map(f32::round) {
                ui.ctx().data_mut(|data| match now {
                    Some(height) => data.insert_temp(overflow_id, height),
                    None => data.remove::<f32>(overflow_id),
                });
                ui.ctx().request_discard("a seat's field outgrew its room");
            }
        }
        if smallest.is_finite() {
            self.width = smallest;
        }
    }

    /// The right column under the chat: the stack, newest first, then revealed and looked-at
    /// cards. Each section folds; cards shrink to fit the open sections down to a readable
    /// size, and the column scrolls past that.
    pub(super) fn stack_column(&mut self, ui: &mut egui::Ui, view: &GameView, hands: &[CardZone]) {
        let mut sections: Vec<(String, Vec<&GameCard>)> = vec![(
            format!("STACK · {}", view.stack.len()),
            view.stack.iter().collect(),
        )];
        // Hands other players let you see.
        for hand in hands {
            sections.push((
                format!(
                    "{}'S HAND · {}",
                    hand.label.to_uppercase(),
                    hand.cards.len()
                ),
                hand.cards.iter().collect(),
            ));
        }
        for zone in &view.zones {
            let label = if zone.label.is_empty() {
                "Visible cards"
            } else {
                &zone.label
            };
            sections.push((
                format!("{} · {}", label.to_uppercase(), zone.cards.len()),
                zone.cards.iter().collect(),
            ));
        }
        let context = ui.ctx().clone();
        let states: Vec<_> = (0..sections.len())
            .map(|index| {
                let id = ui.make_persistent_id(("stack-section", index));
                egui::collapsing_header::CollapsingState::load_with_default_open(&context, id, true)
            })
            .collect();
        let counts: Vec<usize> = sections
            .iter()
            .zip(&states)
            .map(|((_, cards), state)| if state.is_open() { cards.len() } else { 0 })
            .collect();
        // The stack is a pile, the newest object large; the other sections share what is left.
        let others_open = counts.iter().skip(1).any(|count| *count > 0);
        // The sections sit inside a margin for the rings of their outer cards.
        let rings = 2.0 * board::RING_REACH;
        // What the pile came out over the column last time, its headings guessed at 34 points:
        // taken off, so a few points over don't scroll the column for nothing
        // (seen on archvillain, 2026-12-13: 4 points under "Permanent · exile · 0").
        let trim_id = ui.make_persistent_id("stack-pile-trim");
        let trim = ui.data(|data| data.get_temp::<f32>(trim_id)).unwrap_or(0.0);
        let pile_area = egui::vec2(
            ui.available_width() - 6.0 - rings,
            (if others_open {
                ui.available_height() * 0.6
            } else {
                ui.available_height()
            } - 34.0 * counts.len() as f32
                - 8.0
                - rings
                - trim)
                .max(120.0),
        );
        let mut grid_counts = counts.clone();
        grid_counts[0] = 0;
        let width = board::fit_sections(
            ui.available_size()
                - egui::vec2(
                    rings,
                    8.0 + rings + if counts[0] > 0 { pile_area.y } else { 0.0 },
                ),
            &grid_counts,
            34.0,
            // Revealed, looked-at and shown hands' cards; the stack is the pile above.
            150.0 * crate::sizes::factor(crate::sizes::Area::OtherZones),
        )
        .max(STACK_MIN_WIDTH);
        let shown = egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("stack-scroll")
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(board::RING_REACH)
                    .show(ui, |ui| {
                        self.stack_sections(ui, sections, states, pile_area, width)
                    });
            });
        let over = shown.content_size.y - shown.inner_rect.height();
        let next = if counts[0] == 0 {
            0.0
        } else if over > 0.5 || over < -4.0 {
            (trim + over).clamp(0.0, 80.0)
        } else {
            trim
        };
        if (next - trim).abs() > 0.25 {
            ui.data_mut(|data| data.insert_temp(trim_id, next));
            ui.ctx().request_repaint();
        }
    }

    /// The stack panel's folding sections: the stack as a pile, then the other cards in rows.
    fn stack_sections(
        &mut self,
        ui: &mut egui::Ui,
        sections: Vec<(String, Vec<&GameCard>)>,
        states: Vec<egui::collapsing_header::CollapsingState>,
        pile_area: egui::Vec2,
        width: f32,
    ) {
        for (index, ((title, cards), mut state)) in sections.into_iter().zip(states).enumerate() {
            // The whole title folds the section, not only its triangle.
            let label = egui::Label::new(RichText::new(title).small().strong().color(theme::MUTED))
                .sense(egui::Sense::click());
            let clicked = ui
                .horizontal(|ui| {
                    state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                    ui.add(label).clicked()
                })
                .inner;
            if clicked {
                state.toggle(ui);
            }
            state.show_body_unindented(ui, |ui| {
                if index == 0 {
                    self.stack_pile(ui, &cards, pile_area);
                } else {
                    self.cards(ui, cards, false, width);
                }
            });
            state.store(ui.ctx());
        }
    }

    /// The stack as a pile, as MTG Arena shows it: the newest object large enough to read at
    /// the bottom, each older one above it showing its name strip. Every card answers clicks
    /// and shows its picture and text on hover as anywhere else.
    pub(super) fn stack_pile(
        &mut self,
        ui: &mut egui::Ui,
        newest_first: &[&GameCard],
        area: egui::Vec2,
    ) {
        if newest_first.is_empty() {
            ui.weak("Nothing on the stack");
            return;
        }
        let (width, peek) = board::pile_layout(area, newest_first.len());
        let height = width * board::CARD_ASPECT + peek * (newest_first.len() - 1) as f32;
        let (_, space) = ui.allocate_space(egui::vec2(ui.available_width(), height));
        let left = space.center().x - width / 2.0;
        // The oldest first, so each newer object lies over the one before it.
        for (index, card) in newest_first.iter().rev().enumerate() {
            if self.hidden.contains(&card.id) {
                continue;
            }
            let rect = egui::Rect::from_min_size(
                egui::pos2(left, space.top() + peek * index as f32),
                egui::vec2(width, width * board::CARD_ASPECT),
            );
            let look = self.look(card, false);
            if self.draw.card_at(ui, rect, card, look) {
                *self.answer = Some(Answer::Choose(card.id));
            }
        }
    }

    /// Picked already in a choice of several targets.
    pub(super) fn chosen(&self, id: Uuid) -> bool {
        self.prompt.is_some_and(|prompt| {
            matches!(&prompt.kind, GamePrompt::Target { chosen, .. } if chosen.contains(&id))
        })
    }

    pub(super) fn legal(&self, id: Uuid) -> bool {
        match (self.prompt, self.player) {
            (Some(prompt), Some(player)) => {
                prompt
                    .kind
                    .accepts(&Answer::Choose(id), &prompt.view, player)
            }
            _ => false,
        }
    }

    /// What a click on a card the prompt accepts does: in XMage's priority prompt or a payment,
    /// play it (a spell, an ability, a mana source);
    /// while attackers or blockers are chosen, attack or block with it; else choose it.
    pub(super) fn mark(&self) -> board::Mark {
        match self.prompt.map(|prompt| &prompt.kind) {
            Some(GamePrompt::Select {
                combat: Some(_),
                message,
                ..
            }) => {
                if message.starts_with("Select attackers") {
                    board::Mark::Attack
                } else {
                    board::Mark::Block
                }
            }
            // Paying mana, the sources to tap are what XMage lets you play, as in stock, or your
            // mana sources when it lists none (`GameView::pays_mana`).
            Some(GamePrompt::Select { combat: None, .. } | GamePrompt::Mana { .. }) => {
                board::Mark::Play
            }
            _ => board::Mark::Choose,
        }
    }

    pub(super) fn look(&self, card: &GameCard, battlefield: bool) -> Look {
        Look {
            selectable: self.legal(card.id),
            mark: self.mark(),
            chosen: self.chosen(card.id),
            attacking: self.attackers.contains(&card.id),
            blocking: self.blockers.contains(&card.id),
            battlefield,
            fresh: battlefield && self.fresh.contains(&card.id),
            landed: self.landed.get(&card.id).copied().filter(|_| battlefield),
            pop: 0.0,
            table: false,
            kept: false,
            ghost: false,
            own_place: None,
        }
    }

    /// Your hand, in the order you arranged it, sized to the dock's height. Cards sit side by
    /// side while they fit and overlap evenly as the hand grows, each still showing its name
    /// strip; past that the hand scrolls sideways (the mouse wheel over it, or the bar under
    /// it). The card under the pointer pops out: it grows and rises above its neighbours, over
    /// the table. Click a card to play it, or drag it onto the table as in MTG Arena; drop it
    /// elsewhere in the hand to move it there, as the stock client allows. New cards join at the
    /// right.
    pub(super) fn hand(&mut self, ui: &mut egui::Ui, cards: &[GameCard], order: &mut Vec<Uuid>) {
        if cards.is_empty() {
            ui.weak("No cards in hand");
            return;
        }
        order.retain(|id| cards.iter().any(|card| card.id == *id));
        for card in cards {
            if !order.contains(&card.id) {
                order.push(card.id);
            }
        }
        let shown: Vec<&GameCard> = order
            .iter()
            .filter_map(|id| cards.iter().find(|card| card.id == *id))
            .collect();
        let room = ui.available_size();
        let (_, area) = ui.allocate_space(room);
        // The cards keep clear of the hand's edges by the reach of their glow, so the rings of
        // the first and last cards aren't cut off where the hand is clipped.
        let row_width = (room.x - 2.0 * HAND_INSET).max(0.0);
        let layout = hand_layout(egui::vec2(row_width, room.y), shown.len());
        let size = board::slot_size(layout.width, false);
        let memory = ui.id().with("hand-scroll");
        let mut scroll: f32 = ui.data(|data| data.get_temp(memory)).unwrap_or(0.0);
        let most = (layout.content - row_width).max(0.0);
        let before = scroll;
        let pointer = ui.input(|input| input.pointer.latest_pos());
        // Not through a window or menu over the hand, which has the pointer: the cards under the
        // card details rose over them, hiding their title (seen on macOS, 2026-12-15).
        let hover = ui.input(|input| input.pointer.hover_pos()).filter(|at| {
            ui.ctx()
                .layer_id_at(*at)
                .is_none_or(|top| top == ui.layer_id() || top.order == egui::Order::Background)
        });
        // The wheel over the hand scrolls it, either way the wheel turns.
        if most > 0.0 && hover.is_some_and(|at| area.contains(at)) {
            let delta = ui.input(|input| input.smooth_scroll_delta);
            if delta != egui::Vec2::ZERO {
                scroll -= delta.x + delta.y;
                ui.ctx()
                    .input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
            }
        }
        // The bar under the hand: its thumb shows the part in view; drag it or click the track.
        if most > 0.0 {
            let track = egui::Rect::from_min_max(
                egui::pos2(area.left(), area.bottom() - HAND_BAR),
                area.right_bottom(),
            )
            .shrink2(egui::vec2(0.0, 1.5));
            let bar = ui.interact(
                track,
                ui.id().with("hand-bar"),
                egui::Sense::click_and_drag(),
            );
            let thumb_width = (track.width() * row_width / layout.content).max(30.0);
            let travel = (track.width() - thumb_width).max(1.0);
            if bar.dragged() {
                scroll += bar.drag_delta().x * most / travel;
            } else if bar.clicked()
                && let Some(at) = bar.interact_pointer_pos()
            {
                scroll = (at.x - track.left() - thumb_width / 2.0) / travel * most;
            }
            scroll = scroll.clamp(0.0, most);
            let thumb = egui::Rect::from_min_size(
                egui::pos2(track.left() + scroll / most * travel, track.top()),
                egui::vec2(thumb_width, track.height()),
            );
            let painter = ui.painter();
            painter.rect_filled(track, 3.0_f32, theme::palette().border.gamma_multiply(0.5));
            let thumb_colour = if bar.hovered() || bar.dragged() {
                theme::palette().text
            } else {
                theme::palette().muted
            };
            painter.rect_filled(thumb, 3.0_f32, thumb_colour.gamma_multiply(0.7));
        }
        scroll = scroll.clamp(0.0, most);
        ui.data_mut(|data| data.insert_temp(memory, scroll));
        // A card dragged along the hand: the others slide apart to open the place it would drop
        // into, and it waits there faintly while it follows the pointer (the owner, 2026-11-30).
        let held_memory = ui.id().with("hand-held");
        let held: Option<Uuid> = if ui.ctx().dragged_id().is_some() {
            ui.data(|data| data.get_temp(held_memory))
        } else {
            None
        };
        let from = held.and_then(|id| shown.iter().position(|card| card.id == id));
        let base = area.left() + HAND_INSET - scroll;
        let spot = match (from, pointer) {
            (Some(from), Some(at)) if area.expand(12.0).contains(at) => {
                Some((from, hand_spot(at.x - base, layout, shown.len())))
            }
            _ => None,
        };
        let places = hand_places(shown.len(), spot);
        // The layout leaves 10 points of height beside the card: half below it, half above.
        let bottom = area.bottom() - 5.0 - if most > 0.0 { HAND_BAR + 2.0 } else { 0.0 };
        let rects: Vec<egui::Rect> = places
            .iter()
            .map(|place| {
                egui::Rect::from_min_size(
                    egui::pos2(base + layout.step * *place as f32, bottom - size.y),
                    size,
                )
            })
            .collect();
        // Each card's own part of its place: up to the next card, which lies over the rest.
        let own_places: Vec<egui::Rect> = rects
            .iter()
            .zip(&places)
            .map(|(rect, place)| {
                if place + 1 < shown.len() {
                    egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2((rect.left() + layout.step).min(rect.right()), rect.bottom()),
                    )
                } else {
                    *rect
                }
            })
            .collect();
        if scroll != before {
            for (card, rect) in shown.iter().zip(&rects) {
                self.draw.motion.snap(card.id, *rect);
            }
        }
        // The popped card stays popped while the pointer is on any part of it or on its own
        // part of the place it rose from (the next card lies on the rest), or while a card is
        // dragged; otherwise it is the topmost card under the pointer, in view.
        let raised_memory = ui.id().with("hand-raised");
        let kept: Option<(Uuid, egui::Rect)> = ui.data(|data| data.get_temp(raised_memory));
        let dragging = ui.ctx().dragged_id().is_some();
        let raised = kept
            .and_then(|(id, rect)| Some((shown.iter().position(|card| card.id == id)?, rect)))
            .filter(|(index, rect)| {
                dragging
                    || hover.is_some_and(|at| rect.contains(at) || own_places[*index].contains(at))
            })
            .map(|(index, _)| index)
            .or_else(|| {
                hover
                    .filter(|at| area.contains(*at))
                    .and_then(|at| rects.iter().rposition(|rect| rect.contains(at)))
            })
            .filter(|_| !dragging || kept.is_some())
            // A card moved along the hand doesn't pop; it shows where it would drop.
            .filter(|_| from.is_none());
        match raised {
            Some(index) => ui.data_mut(|data| {
                data.insert_temp(
                    raised_memory,
                    (shown[index].id, board::popped(rects[index], 1.0)),
                );
            }),
            None => ui.data_mut(|data| data.remove::<(Uuid, egui::Rect)>(raised_memory)),
        }
        // Cards draw inside the hand; the popped one on a layer above, free to rise over the
        // table. Both share an ID, so a card keeps its drag as it pops in and out.
        let mut row = ui.new_child(egui::UiBuilder::new().id_salt("hand-cards").max_rect(area));
        // Up and down the rings may reach past the hand into its edge; sideways the hand stops
        // at its edge, where a scrolled row is cut off.
        row.set_clip_rect(
            area.expand2(egui::vec2(0.0, board::RING_REACH))
                .intersect(ui.clip_rect()),
        );
        let mut above = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("hand-cards")
                .max_rect(area)
                .layer_id(egui::LayerId::new(
                    egui::Order::Foreground,
                    ui.id().with("hand-popped"),
                )),
        );
        above.set_clip_rect(ui.ctx().content_rect());
        // From left to right as the cards lie, so each overlaps the one before it.
        let mut by_place: Vec<usize> = (0..shown.len()).collect();
        by_place.sort_by_key(|index| places[*index]);
        let draw_order = by_place
            .into_iter()
            .filter(|index| Some(*index) != raised)
            .chain(raised);
        let mut dropped = None;
        let pressed_memory = ui.id().with("hand-pressed");
        let (primary_down, released, pressed_now, press_origin, escape) = ui.input(|input| {
            (
                input.pointer.button_down(egui::PointerButton::Primary),
                input.pointer.primary_released(),
                input.pointer.primary_pressed(),
                input.pointer.press_origin(),
                input.key_pressed(egui::Key::Escape) || input.pointer.any_pressed(),
            )
        });
        // A kept press is forgotten by a new press of any button, Escape, the pointer leaving
        // (a cancelled touch) or the left button no longer held, so it never clicks a card
        // later; egui's own click on the release is held back by `board::press_cancelled`.
        if escape || pointer.is_none() || (!primary_down && !released) {
            ui.data_mut(|data| data.remove::<(Uuid, egui::Pos2)>(pressed_memory));
        }
        for index in draw_order {
            let card = shown[index];
            if Some(index) != raised && !rects[index].intersects(area) {
                continue;
            }
            let mut look = self.look(card, false);
            look.table = true;
            look.ghost = from == Some(index);
            look.own_place = Some(own_places[index]);
            let pop = ui.ctx().animate_bool_with_time(
                ui.id().with(("hand-pop", card.id)),
                Some(index) == raised,
                crate::effects::seconds_f32(0.12),
            );
            look.pop = if crate::effects::moves() {
                pop
            } else {
                f32::from(u8::from(Some(index) == raised))
            };
            // A card settling back stays on the layer above until it is down, so its top isn't
            // cut off by the hand's edge as it shrinks.
            let target = if Some(index) == raised || look.pop > 0.0 {
                &mut above
            } else {
                &mut row
            };
            let (chosen, response) = self
                .draw
                .draggable_card_at(target, rects[index], card, look);
            if chosen {
                *self.answer = Some(Answer::Choose(card.id));
            }
            // As in stock (`MageActionCallback.HAND_CARDS_MIN_DISTANCE_TO_START_DRAGGING`), a
            // card lifts only once the pointer has gone 20 pixels across or down from where it
            // was pressed with the left button; short of that, letting go of the button is a
            // click, as a hand shakes. The press is kept here, as egui reports neither a click
            // nor a drag when the move and the release come in one frame.
            // The press point is kept too, as egui forgets it on the release. Only a left press
            // that starts on this card, in this frame, is kept.
            if pressed_now
                && primary_down
                && response.is_pointer_button_down_on()
                && let Some(origin) = press_origin
                && rects[index].contains(origin)
            {
                ui.data_mut(|data| data.insert_temp(pressed_memory, (card.id, origin)));
            }
            let press = ui
                .data(|data| data.get_temp::<(Uuid, egui::Pos2)>(pressed_memory))
                .filter(|(id, _)| *id == card.id)
                .map(|(_, origin)| origin);
            if response.dragged_by(egui::PointerButton::Primary)
                && !held.is_some_and(|id| id == card.id)
                && let (Some(pointer), Some(origin)) = (pointer, press)
                && lifts(pointer - origin, ui.ctx().zoom_factor())
            {
                ui.data_mut(|data| data.insert_temp(held_memory, card.id));
            }
            let lifted = held.is_some_and(|id| id == card.id)
                || ui.data(|data| data.get_temp::<Uuid>(held_memory)) == Some(card.id);
            // Let go short of the distance: a click, whether or not egui saw one.
            if released
                && let Some(origin) = press
                && !lifted
                && !chosen
                && look.selectable
                && pointer.is_some_and(|pointer| !lifts(pointer - origin, ui.ctx().zoom_factor()))
            {
                *self.answer = Some(Answer::Choose(card.id));
            }
            if response.dragged_by(egui::PointerButton::Primary)
                && lifted
                && let Some(pointer) = pointer
            {
                let lifted = egui::Rect::from_center_size(pointer, rects[index].size() * 1.06);
                self.draw.floating(
                    ui.ctx(),
                    card,
                    lifted,
                    Look {
                        ghost: false,
                        ..look
                    },
                );
            }
            // Dropped only when the button is let go: a drag egui ends otherwise (Escape)
            // puts the card back, and its press is forgotten, so letting go is no click.
            if response.drag_stopped()
                && released
                && lifted
                && let Some(pointer) = pointer
            {
                dropped = Some((index, pointer, look.selectable));
            }
            if response.drag_stopped() {
                ui.data_mut(|data| data.remove::<Uuid>(held_memory));
                if !released {
                    ui.data_mut(|data| data.remove::<(Uuid, egui::Pos2)>(pressed_memory));
                }
            }
        }
        if released {
            ui.data_mut(|data| data.remove::<(Uuid, egui::Pos2)>(pressed_memory));
        }
        if let Some((index, pointer, playable)) = dropped {
            if pointer.y < area.top() - 12.0 {
                // Dropped on the table: play it, when XMage lets you.
                if playable {
                    *self.answer = Some(Answer::Choose(shown[index].id));
                }
            } else if area.expand(12.0).contains(pointer) {
                // It glides from under the pointer into the place opened for it.
                let target = hand_spot(pointer.x - base, layout, shown.len());
                let lifted = egui::Rect::from_center_size(pointer, size * 1.06);
                self.draw.motion.seed(shown[index].id, lifted);
                let moved = order.remove(index);
                order.insert(target.min(order.len()), moved);
            }
        }
    }

    /// Cards in wrapped rows, bottom-aligned so tapped cards keep their bottom edge.
    pub(super) fn cards<'card>(
        &mut self,
        ui: &mut egui::Ui,
        cards: impl IntoIterator<Item = &'card GameCard>,
        battlefield: bool,
        width: f32,
    ) {
        let cards: Vec<_> = cards.into_iter().collect();
        let sizes: Vec<_> = cards
            .iter()
            .map(|card| {
                if battlefield {
                    board::permanent_size(width, card.tapped)
                } else {
                    board::slot_size(width, false)
                }
            })
            .collect();
        let rects = board::flow(ui, &sizes, egui::vec2(8.0, 10.0));
        for (card, rect) in cards.into_iter().zip(rects) {
            let look = self.look(card, battlefield);
            if self.draw.card_at(ui, rect, card, look) {
                *self.answer = Some(Answer::Choose(card.id));
            }
        }
    }

    /// One seat's battlefield: any opened zones at the player's edge, then the permanents. A top
    /// seat reads down and the bottom seat reads up, so creatures meet in the middle.
    /// `scrolls`: the field scrolls, its cards at rest kept to it.
    pub(super) fn battlefield(
        &mut self,
        ui: &mut egui::Ui,
        seat: &GamePlayer,
        top: bool,
        scrolls: bool,
    ) {
        for (label, cards) in self.open_zones(ui.ctx(), seat) {
            let label = if cards.is_empty() {
                format!("{label} · no cards")
            } else {
                label.to_owned()
            };
            ui.label(
                RichText::new(label.to_uppercase())
                    .small()
                    .strong()
                    .color(theme::MUTED),
            );
            let width = self.width * board::zone_scale();
            self.cards(ui, cards, false, width);
        }
        self.permanents(ui, seat, top, scrolls);
    }

    /// The player's sidebar: who they are, life, library and hand, graveyard and exile, the mana
    /// pool, counters and designations.
    pub(super) fn seat_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        seat: &GamePlayer,
        local: bool,
        height: f32,
    ) {
        // A short seat (`height`), as with three or more players in a small window, packs the
        // same details tighter: life beside the name, counts and zones in one block.
        let compact = height < 250.0;
        ui.spacing_mut().item_spacing = if compact {
            egui::vec2(4.0, 4.0)
        } else {
            egui::vec2(6.0, 6.0)
        };
        let avatar = if compact { 30.0 } else { 38.0 }
            * crate::sizes::factor(crate::sizes::Area::PlayerPanel);
        let ring = if self.legal(seat.id) {
            theme::ACCENT
        } else if seat.priority {
            theme::WARNING
        } else if seat.active {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        let identity = ui
            .horizontal(|ui| {
                // The player's avatar in a disc, as MTG Arena shows portraits, ringed for the
                // turn or priority; their initial when the picture can't be drawn.
                let (disc, disc_response) =
                    ui.allocate_exact_size(egui::vec2(avatar, avatar), egui::Sense::hover());
                let look = board::seat_look();
                // As stock's: the name always, or only while the pointer is on the avatar.
                let show_name = look.names_always || disc_response.hovered();
                let radius = avatar * 0.45;
                if seat.active || seat.priority {
                    ui.painter().circle_filled(
                        disc.center(),
                        avatar / 2.0 + 1.0,
                        ring.gamma_multiply(0.16),
                    );
                }
                let portrait =
                    egui::Rect::from_center_size(disc.center(), egui::Vec2::splat(radius * 2.0));
                if !crate::avatars::paint(ui, portrait, seat.avatar, radius) {
                    let painter = ui.painter();
                    painter.circle_filled(disc.center(), radius, theme::RAISED);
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
                        egui::FontId::proportional(avatar * 0.42),
                        theme::TEXT,
                    );
                }
                ui.painter()
                    .circle_stroke(disc.center(), radius, egui::Stroke::new(2.0_f32, ring));
                if look.life_on_avatar {
                    self.life_on_avatar(ui, seat, disc, disc_response.hovered());
                }
                if compact {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let panel = panel_text_factor();
                        self.life_total(ui, seat, egui::vec2(46.0, 30.0) * panel, 24.0 * panel);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            identity_text(ui, seat, local, self.clock_elapsed, show_name);
                        });
                    });
                    return;
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    identity_text(ui, seat, local, self.clock_elapsed, show_name);
                });
            })
            .response
            .rect;

        // The life total, with other players' hands as face-down backs beside it.
        let life_row = if compact {
            identity
        } else {
            ui.horizontal(|ui| {
                let panel = panel_text_factor();
                self.life_total(ui, seat, egui::vec2(74.0, 34.0) * panel, 30.0 * panel);
                // XMage sends only the count of another player's hand.
                if !local {
                    hand_backs(ui, self.draw.images, seat.hand_count);
                }
            })
            .response
            .rect
        };
        // Arrows that attack or target a player point at their name and life total.
        self.draw
            .positions
            .players
            .insert(seat.id, identity.union(life_row));

        // Combat damage from each commander, toward the 21 that loses the game: amber from 12,
        // red from 18, as XMage Nexus warns. Keep the total and owner ahead of the
        // long card name and above the scrollable list of zones in a four-seat game.
        for (_, commander, amount) in self
            .commander_damage
            .iter()
            .filter(|(target, _, _)| *target == seat.id)
        {
            let tone = match amount {
                18.. => theme::DANGER,
                12.. => theme::WARNING,
                _ => theme::MUTED,
            };
            let full = format!("{amount}/21 · {commander}");
            let shown = theme::pill_fitting(ui, &full, ui.available_width());
            let pill = theme::pill(ui, shown, tone).on_hover_text(full);
            self.draw
                .positions
                .commander_totals
                .entry(seat.id)
                .or_insert(pill.rect);
        }

        let library = std::cell::Cell::new(None);
        let counts = |ui: &mut egui::Ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            library.set(Some(
                theme::pill(ui, format!("Library {}", seat.library_count), theme::MUTED).rect,
            ));
            theme::pill(ui, format!("Hand {}", seat.hand_count), theme::MUTED);
        };
        if !compact {
            ui.horizontal_wrapped(counts);
            if let Some(rect) = library.get() {
                self.draw.positions.libraries.insert(seat.id, rect);
            }
            self.zone_toggles(ui, seat);
            self.mana_pool(ui, seat, local);
        }

        let mut marks: Vec<(String, Color32)> = seat
            .counters
            .iter()
            .map(|(name, count)| {
                let tone = match name.to_lowercase().as_str() {
                    "poison" => theme::DANGER,
                    "energy" => theme::WARNING,
                    "experience" => theme::INFO,
                    _ => theme::MUTED,
                };
                (format!("{} {count}", title_word(name)), tone)
            })
            .collect();
        if seat.monarch {
            marks.push(("👑 Monarch".into(), theme::WARNING));
        }
        if seat.initiative {
            marks.push(("Initiative".into(), theme::ACCENT));
        }
        marks.extend(
            seat.designations
                .iter()
                .map(|name| (name.clone(), theme::INFO)),
        );
        if seat.wins_needed > 1 {
            marks.push((
                format!("Wins {}/{}", seat.wins, seat.wins_needed),
                theme::TEXT,
            ));
        }
        if compact {
            // One block of counts, zones and marks, and the mana pool only while it holds mana.
            // Buttons and rows as tall as the pills, so a two-player game in the standard
            // window shows the whole block without scrolling (seen on archvillain,
            // 2026-12-12: Wins and the menu fell below the seat). Set before the row starts,
            // as a wrapping row takes its height then.
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding = egui::vec2(8.0, 2.0);
            ui.horizontal_wrapped(|ui| {
                counts(ui);
                self.zone_buttons(ui, seat);
                for (text, tone) in marks {
                    theme::pill(ui, text, tone);
                }
                self.seat_menu(ui, seat, local, "…");
            });
            if let Some(rect) = library.get() {
                self.draw.positions.libraries.insert(seat.id, rect);
            }
            if seat.mana.iter().any(|&count| count > 0) {
                self.mana_pool(ui, seat, local);
            }
            return;
        }
        if !marks.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for (text, tone) in marks {
                    theme::pill(ui, text, tone);
                }
            });
        }
        self.seat_menu(ui, seat, local, "Options");
    }

    /// The life total, which glows red or green when it changes and shows the change rising.
    /// The life total over the avatar, as stock's "Display life on avatar image": bold and
    /// outlined in black, yellow-green, yellow under the pointer, and for five seconds after
    /// a change fading from blue (a gain) or red (a loss), in stock's colours.
    fn life_on_avatar(&self, ui: &egui::Ui, seat: &GamePlayer, disc: egui::Rect, hovered: bool) {
        let mark = self.life.get(&seat.id).copied();
        let elapsed = mark.map_or(f64::INFINITY, |mark| self.now - mark.at);
        let shown = match mark {
            Some(mark) if elapsed < 0.0 => mark.value - mark.change,
            _ => seat.life,
        };
        let colour = avatar_life_colour(mark.map_or(0, |mark| mark.change), elapsed, hovered);
        if (0.0..AVATAR_LIFE_FADE).contains(&elapsed) {
            ui.ctx().request_repaint();
        }
        // Stock's 40 on an 80-point avatar, smaller for long totals.
        let digits = shown.unsigned_abs().to_string().len();
        let size = disc.width()
            * match digits {
                0..=2 => 0.5,
                3 => 0.425,
                4 => 0.35,
                _ => 0.3,
            };
        let font = egui::FontId::proportional(size);
        let text = shown.to_string();
        let painter = ui.painter();
        for (x, y) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            painter.text(
                disc.center() + egui::vec2(x, y),
                egui::Align2::CENTER_CENTER,
                &text,
                font.clone(),
                Color32::BLACK,
            );
        }
        painter.text(
            disc.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font,
            colour,
        );
    }

    pub(super) fn life_total(
        &self,
        ui: &mut egui::Ui,
        seat: &GamePlayer,
        size: egui::Vec2,
        font: f32,
    ) {
        let mark = self.life.get(&seat.id).copied();
        let (life, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter();
        let elapsed = mark.map_or(f64::INFINITY, |mark| self.now - mark.at);
        // Before the strike lands, the life shown is the one before it.
        let shown = match mark {
            Some(mark) if elapsed < 0.0 => mark.value - mark.change,
            _ => seat.life,
        };
        let glow = if elapsed < 0.0 {
            0.0
        } else if crate::effects::fades() {
            1.0 - theme::ease_in(elapsed, crate::effects::seconds(LIFE_FLASH_SECONDS))
        } else {
            0.0
        };
        let change = mark.map_or(0, |mark| mark.change);
        let tone = if change < 0 {
            theme::DANGER
        } else {
            theme::ACCENT
        };
        painter.text(
            life.left_center(),
            egui::Align2::LEFT_CENTER,
            shown.to_string(),
            egui::FontId::proportional(font),
            theme::mix(theme::TEXT, tone, glow),
        );
        if glow > 0.0 && change != 0 {
            let rise = if crate::effects::moves() {
                1.0 - glow
            } else {
                0.0
            };
            painter.text(
                life.right_top() + egui::vec2(-2.0, 4.0 - 14.0 * rise),
                egui::Align2::RIGHT_TOP,
                format!("{change:+}"),
                egui::FontId::proportional(font * 0.47),
                tone.gamma_multiply(glow),
            );
        }
    }

    /// A seat's options: deck views for your own seat and computers (the only ones XMage
    /// shows), asking another player to show their hand, and your own game settings.
    pub(super) fn seat_menu(
        &mut self,
        ui: &mut egui::Ui,
        seat: &GamePlayer,
        local: bool,
        label: &str,
    ) {
        // Every seat has its menu, always with the same items: your own seat one list, every
        // other seat another. What can't be used now is turned off with the reason on hover,
        // never left out, so the menu doesn't change under you.
        let acting = self.menus.player_actions;
        let mut talk_choice = None;
        let modes = self.menus.modes;
        let mut chosen = None;
        let menu = crate::theme::menu_button(ui, RichText::new(label).small(), |ui| {
            let playing = (!acting).then_some("Only while you play in this game.");
            if local {
                if menu_item(ui, PlayerAction::ViewDeck(seat.id).label(), playing) {
                    chosen = Some(PlayerAction::ViewDeck(seat.id));
                    ui.close();
                }
                if menu_item(ui, PlayerAction::ViewSideboard(seat.id).label(), playing) {
                    chosen = Some(PlayerAction::ViewSideboard(seat.id));
                    ui.close();
                }
                ui.separator();
                let toggles = [
                    (
                        "Let others ask to see your hand",
                        modes.hand_requests,
                        PlayerAction::HandRequests(!modes.hand_requests),
                    ),
                    (
                        PlayerAction::AutoPayment(true).label(),
                        modes.auto_payment,
                        PlayerAction::AutoPayment(!modes.auto_payment),
                    ),
                    (
                        PlayerAction::AutoPaymentRestricted(true).label(),
                        modes.restricted,
                        PlayerAction::AutoPaymentRestricted(!modes.restricted),
                    ),
                    (
                        PlayerAction::FirstManaAbility(true).label(),
                        modes.first_ability,
                        PlayerAction::FirstManaAbility(!modes.first_ability),
                    ),
                ];
                for (label, state, action) in toggles {
                    let mut checked = state;
                    let response = ui.add_enabled(acting, egui::Checkbox::new(&mut checked, label));
                    if response.changed() {
                        chosen = Some(action);
                        ui.close();
                    }
                }
                ui.separator();
                for action in [
                    PlayerAction::RevokeHand,
                    PlayerAction::ResetReplacementChoices,
                    PlayerAction::ResetTriggerOrder,
                    PlayerAction::ResetAutoAnswers,
                ] {
                    if menu_item(ui, action.label(), playing) {
                        chosen = Some(action);
                        ui.close();
                    }
                }
            } else {
                // XMage shows a person's deck only to them; a computer's to the players.
                let decks = if seat.human {
                    Some("XMage shows a person's deck and sideboard only to them.")
                } else {
                    playing
                };
                if menu_item(ui, PlayerAction::ViewDeck(seat.id).label(), decks) {
                    chosen = Some(PlayerAction::ViewDeck(seat.id));
                    ui.close();
                }
                if menu_item(ui, PlayerAction::ViewSideboard(seat.id).label(), decks) {
                    chosen = Some(PlayerAction::ViewSideboard(seat.id));
                    ui.close();
                }
                // Computers always agree; people answer a request XMage shows them.
                let ask = if self.menus.shown.contains(&seat.name) {
                    Some("You see this hand already.")
                } else if seat.left {
                    Some("This player is out of the game.")
                } else if !self.menus.hand_requests {
                    Some("Not once the game is over.")
                } else {
                    None
                };
                if menu_item(ui, PlayerAction::RequestHand(seat.id).label(), ask) {
                    chosen = Some(PlayerAction::RequestHand(seat.id));
                    ui.close();
                }
                // What another person says can be muted for the match or ignored on the server.
                ui.separator();
                let quiet = (!seat.human).then_some("Computers don't chat.");
                let mut muted = self.menus.muted.contains(&seat.name);
                let response = ui
                    .add_enabled(
                        seat.human,
                        egui::Checkbox::new(&mut muted, format!("Mute {}", seat.name)),
                    )
                    .on_hover_text("Hide what this player says in this match's chat.");
                let response = match quiet {
                    Some(reason) => response.on_disabled_hover_text(reason),
                    None => response,
                };
                if response.changed() {
                    talk_choice = Some(SeatTalk::Mute(seat.name.clone(), muted));
                    ui.close();
                }
                let ignored = self
                    .menus
                    .ignored
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&seat.name));
                let (label, hint) = if ignored {
                    (
                        format!("Stop ignoring {}", seat.name),
                        "Take this player off your ignore list for this server.",
                    )
                } else {
                    (
                        format!("Ignore {} on this server", seat.name),
                        "Hide what this player says everywhere on this server and keep them \
                         out of tables you create, as /ignore does.",
                    )
                };
                let response = ui
                    .add_enabled(seat.human, egui::Button::new(label))
                    .on_hover_text(hint);
                let response = match quiet {
                    Some(reason) => response.on_disabled_hover_text(reason),
                    None => response,
                };
                if response.clicked() {
                    talk_choice = Some(SeatTalk::Ignore(seat.name.clone(), !ignored));
                    ui.close();
                }
            }
        });
        if label != "Options" {
            menu.response.on_hover_text("Options");
        }
        if chosen.is_some() {
            self.request = chosen;
        }
        if talk_choice.is_some() {
            self.talk = talk_choice;
        }
    }

    /// The mana pool as six coloured discs with their amounts. While XMage asks you to pay, a
    /// colour you hold breathes and a click spends it.
    pub(super) fn mana_pool(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, local: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (index, color) in ManaColor::ALL.into_iter().enumerate() {
                let count = seat.mana[index];
                let mana = Answer::Mana(color);
                let payable = local
                    && count > 0
                    && self
                        .prompt
                        .zip(self.player)
                        .is_some_and(|(prompt, player)| {
                            prompt.kind.accepts(&mana, &prompt.view, player)
                        });
                let sense = if payable {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), sense);
                let painter = ui.painter();
                let fill = mana_fill(color);
                if payable {
                    let breath = breath(ui, 4.0);
                    painter.circle_filled(
                        rect.center(),
                        11.5,
                        theme::ACCENT.gamma_multiply(0.25 + 0.35 * breath),
                    );
                }
                painter.circle_filled(
                    rect.center(),
                    9.5,
                    if count > 0 {
                        fill
                    } else {
                        fill.gamma_multiply(0.18)
                    },
                );
                painter.circle_stroke(
                    rect.center(),
                    9.5,
                    egui::Stroke::new(1.0_f32, Color32::from_black_alpha(120)),
                );
                let (text, ink) = if count > 0 {
                    (count.to_string(), Color32::from_rgb(16, 18, 22))
                } else {
                    (color.symbol().to_owned(), Color32::from_white_alpha(90))
                };
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(11.5),
                    ink,
                );
                let hint = format!(
                    "{} mana: {count}{}",
                    title_word(color.name()),
                    if payable { " · click to pay" } else { "" }
                );
                if response.on_hover_text(hint).clicked() && payable {
                    *self.answer = Some(mana);
                }
            }
        });
    }

    /// Keep measurement and drawing in sync when a target prompt opens or closes.
    fn pile_role(&self, id: Uuid) -> board::PileRole {
        use board::PileRole;
        if matches!(
            self.prompt.map(|p| &p.kind),
            Some(GamePrompt::Target { .. })
        ) && self.legal(id)
        {
            PileRole::Target(id)
        } else if self.attackers.contains(&id) {
            PileRole::Attacker
        } else if self.blockers.contains(&id) {
            PileRole::Blocker
        } else {
            PileRole::Normal
        }
    }

    pub(super) fn permanents(
        &mut self,
        ui: &mut egui::Ui,
        seat: &GamePlayer,
        top: bool,
        scrolls: bool,
    ) {
        if seat.battlefield.is_empty() {
            ui.weak("No permanents");
            return;
        }
        let mut rows = board::rows(seat, top, |id| self.pile_role(id));
        // A bottom seat is laid out from its edge upward, so its rows come in reverse.
        if !top {
            rows.reverse();
        }
        let width = self.width;
        let count = rows.len();
        for (index, row) in rows.into_iter().enumerate() {
            let sizes: Vec<_> = row
                .iter()
                .map(|slot| board::slot_rects(slot, width).0)
                .collect();
            let sections: Vec<u8> = row.iter().map(|slot| slot.section).collect();
            let areas = board::section_flow(ui, &sizes, &sections, egui::vec2(10.0, 10.0));
            // A faint line in the room between two sections on a line marks the zones.
            for (index, pair) in areas.windows(2).enumerate() {
                let (before, after) = (pair[0], pair[1]);
                if sections[index] != sections[index + 1] && after.min.x > before.max.x {
                    let x = (before.max.x + after.min.x) / 2.0;
                    let top = before.top().min(after.top()) + 6.0;
                    let bottom = before.bottom().max(after.bottom()) - 6.0;
                    ui.painter().line_segment(
                        [egui::pos2(x, top), egui::pos2(x, bottom)],
                        egui::Stroke::new(1.0_f32, theme::palette().border.gamma_multiply(0.7)),
                    );
                }
            }
            // Room between rows only: after the last it is a field's empty foot, which would
            // scroll a field that fits (the owner, 2026-12-13: marked as scrolling where nothing is hidden).
            if index + 1 < count {
                ui.add_space(4.0);
            }
            for (slot, area) in row.iter().zip(areas) {
                let looks: Vec<_> = slot
                    .attachments
                    .iter()
                    .chain(&slot.pile)
                    // Attackers keep their place in the row (the operator, 2026-11-29: no step
                    // forward and no lunge at combat damage); their frame and arrows mark them.
                    .map(|card| {
                        let look = Look {
                            table: true,
                            kept: scrolls,
                            ..self.look(card, true)
                        };
                        (card.id, look)
                    })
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

    pub(super) fn zones<'seat>(
        context: &egui::Context,
        seat: &'seat GamePlayer,
    ) -> Vec<(&'static str, &'seat [GameCard])> {
        let mut zones: Vec<(&'static str, &[GameCard])> =
            vec![("Graveyard", &seat.graveyard), ("Exile", &seat.exile)];
        // Only once asked for from the seat's menu, as stock opens it only by that command.
        let sideboard_open = context.data(|data| {
            data.get_temp::<bool>(zone_id(seat.id, SIDEBOARD))
                .unwrap_or(false)
        });
        if sideboard_open {
            zones.push((SIDEBOARD, &seat.sideboard));
        }
        if !seat.command.is_empty() {
            zones.push(("Command", &seat.command));
        }
        // Off the battlefield while phased out, as the stock client shows the battlefield, but
        // kept in view here: they come back when they phase in.
        if !seat.phased_out.is_empty() {
            zones.push(("Phased out", &seat.phased_out));
        }
        zones
    }

    /// The zones to show open: those the player opened, and any holding a legal choice.
    pub(super) fn open_zones<'seat>(
        &self,
        context: &egui::Context,
        seat: &'seat GamePlayer,
    ) -> Vec<(&'static str, &'seat [GameCard])> {
        Self::zones(context, seat)
            .into_iter()
            .filter(|(label, cards)| {
                let opened = context.data(|data| {
                    data.get_temp::<bool>(zone_id(seat.id, label))
                        .unwrap_or(false)
                });
                // An empty sideboard opens too, saying so, as stock's empty window.
                (!cards.is_empty() || *label == SIDEBOARD)
                    && (opened || cards.iter().any(|card| self.legal(card.id)))
            })
            .collect()
    }

    pub(super) fn zone_toggles(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            self.zone_buttons(ui, seat);
        });
    }

    /// The graveyard, exile and command buttons that open those zones on the seat.
    pub(super) fn zone_buttons(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        for (label, cards) in Self::zones(ui.ctx(), seat) {
            let id = zone_id(seat.id, label);
            let opened = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(id).unwrap_or(false));
            let mut toggle = ui.add_enabled(
                !cards.is_empty() || label == SIDEBOARD,
                egui::Button::new(RichText::new(format!("{label} {}", cards.len())).small())
                    .selected(opened)
                    .corner_radius(99),
            );
            // The stock graveyard tooltip counts its card types, which delirium asks about.
            if label == "Graveyard" && !cards.is_empty() {
                toggle = toggle.on_hover_text(graveyard_types(cards));
            }
            self.draw
                .positions
                .zones
                .insert((seat.id, label), toggle.rect);
            if toggle.clicked() {
                ui.ctx().data_mut(|data| data.insert_temp(id, !opened));
            }
        }
    }
}

/// The zone a sideboard XMage lets you see opens as.
pub(super) const SIDEBOARD: &str = "Sideboard";

pub(super) fn zone_id(seat: Uuid, label: &str) -> egui::Id {
    egui::Id::new(("seat-zone", seat, label))
}

/// Where the opening hand shows during a mulligan: as large as the table allows, up to the
/// hand's full card size, centred.
pub(super) fn opening_hand_rect(table: egui::Rect, count: usize) -> egui::Rect {
    const GAP: f32 = 8.0;
    const LABEL: f32 = 30.0;
    let count = count.max(1) as f32;
    let width = ((table.width() * 0.92 - GAP * (count - 1.0)) / count)
        .min((table.height() * 0.8 - LABEL - 10.0) / board::CARD_ASPECT)
        .clamp(60.0, 200.0);
    let size = egui::vec2(
        width * count + GAP * (count - 1.0),
        LABEL + width * board::CARD_ASPECT + 10.0,
    );
    egui::Rect::from_center_size(table.center(), size)
}

/// How much of each card in a crowded hand shows under the next one: enough for its name.
pub(super) const HAND_STRIP: f32 = 0.45;

/// The height of the scroll bar under a hand too long to show at once.
const HAND_BAR: f32 = 8.0;
/// How far, in the system's pixels (stock's), a hand card is dragged before it lifts.
const HAND_DRAG_PIXELS: f32 = 20.0;

/// Whether a hand card moved so far (in points, at the interface's `zoom`) from where it was
/// pressed lifts: 20 of the system's pixels across or down, as stock's.
pub(super) fn lifts(moved: egui::Vec2, zoom: f32) -> bool {
    let reach = HAND_DRAG_PIXELS / zoom;
    moved.x.abs() >= reach || moved.y.abs() >= reach
}

/// The place in a hand of `count` cards nearest `x` points from the first card's left edge.
pub(super) fn hand_spot(x: f32, layout: HandLayout, count: usize) -> usize {
    if count <= 1 || layout.step <= 0.0 {
        return 0;
    }
    ((x - layout.width / 2.0) / layout.step)
        .round()
        .clamp(0.0, (count - 1) as f32) as usize
}

/// The place of each card in a hand of `count`, with the card at the first of `moving` moved to
/// the second and the cards between shifted over to make room.
pub(super) fn hand_places(count: usize, moving: Option<(usize, usize)>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    if let Some((from, to)) = moving.filter(|(from, _)| *from < count) {
        let card = order.remove(from);
        order.insert(to.min(count - 1), card);
    }
    let mut places = vec![0; count];
    for (place, card) in order.into_iter().enumerate() {
        places[card] = place;
    }
    places
}

/// The least card width a hand shrinks to before it scrolls sideways instead.
const HAND_LEAST: f32 = 72.0;

/// The room left at each side of the hand: as far as a card's outer glow reaches (a legal
/// choice's soft ring, 9 points past the card).
const HAND_INSET: f32 = board::RING_REACH;

/// How a hand of `count` cards lies in a dock of `room`: the card width, the step from one card
/// to the next, and the width of the whole row (wider than `room` when it scrolls).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HandLayout {
    pub(super) width: f32,
    pub(super) step: f32,
    pub(super) content: f32,
}

pub(super) fn hand_layout(room: egui::Vec2, count: usize) -> HandLayout {
    let width_for = |height: f32| {
        ((height - 10.0).max(40.0) / board::CARD_ASPECT)
            .floor()
            .min(200.0)
    };
    // Each card shows at least its name strip under the next one.
    let readable = |width: f32| (width * HAND_STRIP).max(30.0);
    let spread = |width: f32| {
        if count <= 1 {
            width
        } else {
            ((room.x - width) / (count - 1) as f32).min(width + 8.0)
        }
    };
    let width = width_for(room.y);
    let step = spread(width);
    if count <= 1 || step >= readable(width) {
        return HandLayout {
            width,
            step,
            content: width + step * count.saturating_sub(1) as f32,
        };
    }
    // Smaller cards before a row that scrolls, down to a size still read at a glance: a tall
    // window had sized a big hand from its height and cut most of it off at the side.
    let fits = |width: f32| width + readable(width) * (count - 1) as f32 <= room.x;
    let mut smaller = width;
    while smaller > HAND_LEAST && !fits(smaller) {
        smaller -= 2.0;
    }
    if fits(smaller) && smaller >= HAND_LEAST {
        let step = spread(smaller);
        return HandLayout {
            width: smaller,
            step,
            content: smaller + step * (count - 1) as f32,
        };
    }
    // Too many to show readably: the row scrolls, with room for its bar.
    let width = width_for(room.y - HAND_BAR - 2.0);
    let step = readable(width);
    HandLayout {
        width,
        step,
        content: width + step * (count - 1) as f32,
    }
}

/// A menu item that is turned off, with the reason on hover, when `off` gives one; true when
/// clicked.
fn menu_item(ui: &mut egui::Ui, label: &str, off: Option<&str>) -> bool {
    let button = ui.add_enabled(off.is_none(), egui::Button::new(label));
    match off {
        Some(reason) => button.on_disabled_hover_text(reason),
        None => button,
    }
    .clicked()
}

/// How long the life over an avatar keeps the colour of a change: stock's 100 steps of 50 ms.
const AVATAR_LIFE_FADE: f64 = 5.0;

/// The colour of the life over an avatar, as stock's `HoverButton`: (200, 210, 0, 200), yellow
/// under the pointer, and after a change, stock's fade over 100 steps from blue for a gain or
/// red for a loss.
fn avatar_life_colour(change: i64, elapsed: f64, hovered: bool) -> Color32 {
    if change != 0 && (0.0..AVATAR_LIFE_FADE).contains(&elapsed) {
        let x = (elapsed / AVATAR_LIFE_FADE * 100.0) as i32;
        let alpha = (250 - x).max(200) as u8;
        return if change > 0 {
            Color32::from_rgba_unmultiplied((2 * x) as u8, 210, 255, alpha)
        } else {
            Color32::from_rgba_unmultiplied((250 - x / 2) as u8, (130 + x) as u8, 0, alpha)
        };
    }
    if hovered {
        Color32::YELLOW
    } else {
        Color32::from_rgba_unmultiplied(200, 210, 0, 200)
    }
}

/// The player panel's text size against the client's own: the dialog font and the panel size.
fn panel_text_factor() -> f32 {
    crate::sizes::factor(crate::sizes::Area::Text)
        * crate::sizes::factor(crate::sizes::Area::PlayerPanel)
}

#[cfg(test)]
mod avatar_life_tests {
    use super::*;

    #[test]
    fn the_life_over_an_avatar_takes_stocks_colours() {
        let base = Color32::from_rgba_unmultiplied(200, 210, 0, 200);
        assert_eq!(avatar_life_colour(0, f64::INFINITY, false), base);
        assert_eq!(avatar_life_colour(0, f64::INFINITY, true), Color32::YELLOW);
        // Stock's first step: a gain is (0, 210, 255, 250), a loss (250, 130, 0, 250).
        assert_eq!(
            avatar_life_colour(3, 0.0, false),
            Color32::from_rgba_unmultiplied(0, 210, 255, 250)
        );
        assert_eq!(
            avatar_life_colour(-3, 0.0, true),
            Color32::from_rgba_unmultiplied(250, 130, 0, 250)
        );
        // Halfway (step 50): (100, 210, 255, 200) and (225, 180, 0, 200); after 5 s, back.
        assert_eq!(
            avatar_life_colour(3, 2.5, false),
            Color32::from_rgba_unmultiplied(100, 210, 255, 200)
        );
        assert_eq!(
            avatar_life_colour(-3, 2.5, false),
            Color32::from_rgba_unmultiplied(225, 180, 0, 200)
        );
        assert_eq!(avatar_life_colour(-3, 5.0, false), base);
    }
}
