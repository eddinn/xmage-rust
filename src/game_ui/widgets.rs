//! Painted pieces of the game screen (banners, the phase strip, clocks, card terms) and the
//! game preferences form.
use super::*;

/// A new turn across the middle of the table, as MTG Arena announces it: "Your turn" in the
/// accent colour or "Computer 1's turn", with the turn's number above, centred on `centre`.
pub(super) fn turn_banner(
    painter: &egui::Painter,
    table: egui::Rect,
    banner: &TurnBanner,
    centre: f32,
) {
    let (words, color) = if banner.mine {
        ("Your turn".to_owned(), theme::ACCENT)
    } else {
        (format!("{}'s turn", banner.player), theme::TEXT)
    };
    let title = painter.layout_no_wrap(words, egui::FontId::proportional(34.0), color);
    let number = painter.layout_no_wrap(
        format!("TURN {}", banner.turn),
        egui::FontId::proportional(12.0),
        theme::MUTED,
    );
    let height = title.size().y + number.size().y + 26.0;
    let band = egui::Rect::from_center_size(table.center(), egui::vec2(table.width(), height));
    painter.rect_filled(band, 0.0_f32, Color32::from_black_alpha(165));
    for edge in [band.top(), band.bottom()] {
        painter.hline(
            band.x_range(),
            edge,
            egui::Stroke::new(1.0_f32, color.gamma_multiply(0.55)),
        );
    }
    let top = band.top() + 11.0;
    let x = centre;
    let below = top + number.size().y + 4.0;
    painter.galley(
        egui::pos2(x - number.size().x / 2.0, top),
        number,
        theme::MUTED,
    );
    painter.galley(egui::pos2(x - title.size().x / 2.0, below), title, color);
}

/// MTG Arena's word at the end of a game, large over the table: Victory or Defeat, with the
/// game's line from XMage under it.
pub(super) fn result_banner(painter: &egui::Painter, table: egui::Rect, result: &GameResult) {
    let (word, color) = if result.won {
        ("Victory", theme::ACCENT)
    } else {
        ("Defeat", theme::DANGER)
    };
    let title = painter.layout_no_wrap(word.into(), egui::FontId::proportional(64.0), color);
    let line = plain_text(&result.game_info);
    let detail = painter.layout(
        line,
        egui::FontId::proportional(16.0),
        theme::TEXT,
        table.width() * 0.6,
    );
    let size = egui::vec2(
        title.size().x.max(detail.size().x) + 96.0,
        title.size().y + detail.size().y + 52.0,
    );
    let plate = egui::Rect::from_center_size(table.center(), size);
    painter.rect_filled(plate.expand(6.0), 22.0_f32, color.gamma_multiply(0.12));
    painter.rect_filled(plate, 18.0_f32, Color32::from_black_alpha(200));
    painter.rect_stroke(
        plate,
        18.0_f32,
        egui::Stroke::new(1.5_f32, color.gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
    let top = plate.top() + 20.0;
    painter.galley(
        egui::pos2(plate.center().x - title.size().x / 2.0, top),
        title.clone(),
        color,
    );
    painter.galley(
        egui::pos2(
            plate.center().x - detail.size().x / 2.0,
            top + title.size().y + 10.0,
        ),
        detail,
        theme::TEXT,
    );
}

/// The stock helper panel's tint while XMage waits for you: blue in a main phase, red in
/// combat, green in the other steps.
pub(super) fn phase_tint(step: &str) -> Color32 {
    match step {
        "PRECOMBAT_MAIN" | "POSTCOMBAT_MAIN" => theme::INFO,
        "BEGIN_COMBAT"
        | "DECLARE_ATTACKERS"
        | "DECLARE_BLOCKERS"
        | "FIRST_COMBAT_DAMAGE"
        | "COMBAT_DAMAGE"
        | "END_COMBAT" => theme::DANGER,
        _ => theme::ACCENT,
    }
}

/// The main button's words, as MTG Arena puts them: Resolve while something is on the stack,
/// Attack or No attacks and Block or No blocks in combat, and Pass otherwise.
pub(super) fn pass_label(view: &GameView, combat: bool) -> &'static str {
    let attackers = view.combat.iter().any(|group| !group.attackers.is_empty());
    let blockers = view.combat.iter().any(|group| !group.blockers.is_empty());
    match (combat, view.step.as_str()) {
        (true, "DECLARE_ATTACKERS") if attackers => "Attack",
        (true, "DECLARE_ATTACKERS") => "No attacks",
        (true, "DECLARE_BLOCKERS") if blockers => "Block",
        (true, "DECLARE_BLOCKERS") => "No blocks",
        (true, _) => "Confirm combat choices",
        (false, _) if !view.stack.is_empty() => "Resolve",
        (false, _) => "Pass",
    }
}

/// Where passing priority leads with an empty stack, as MTG Arena names it under its main
/// button ("To combat", "End turn"). Read the way XMage's `HumanPlayer` plays the turn: the next
/// step that has one of your stops for this turn; the attack on your turn while a creature of
/// yours is untapped, free of summoning sickness (haste counts, as XMage sends it) and without
/// defender; blocks and damage once creatures attack, where XMage always stops; otherwise the
/// end of your turn, or whose turn comes next. XMage has the last word: an effect can still keep
/// a creature from attacking.
pub(super) fn pass_destination(
    view: &GameView,
    me: Uuid,
    stops: &GamePreferences,
) -> Option<String> {
    let current = TURN_STEPS.iter().position(|step| *step == view.step)?;
    let seat = view.players.iter().find(|player| player.id == me)?;
    let mine = seat.active;
    let flags = if mine {
        &stops.own_turn
    } else {
        &stops.opponent_turn
    };
    let attacking = view.combat.iter().any(|group| !group.attackers.is_empty());
    let can_attack = seat.battlefield.iter().any(|card| {
        card.is_creature()
            && !card.tapped
            && !card.summoning_sickness
            && !crate::keywords::in_rules(&card.rules, &card.name)
                .iter()
                .any(|(keyword, _)| keyword.name == "defender")
    });
    for step in &TURN_STEPS[current + 1..] {
        let words = match *step {
            "UPKEEP" if flags[0] => "To upkeep",
            "DRAW" if flags[1] => "To draw",
            "PRECOMBAT_MAIN" if flags[2] => "To main 1",
            "BEGIN_COMBAT" if flags[3] => "To combat",
            "DECLARE_ATTACKERS" if mine && can_attack => "To attack",
            "DECLARE_BLOCKERS" if attacking => "To blocks",
            "COMBAT_DAMAGE" if attacking => "To damage",
            "END_COMBAT" if flags[4] => "To end of combat",
            "POSTCOMBAT_MAIN" if flags[5] => "To main 2",
            "END_TURN" if flags[6] => "To end step",
            _ => continue,
        };
        return Some(words.to_owned());
    }
    if mine {
        return Some("End turn".to_owned());
    }
    // The next player in turn order who is still in the game.
    let active = view.players.iter().position(|player| player.active)?;
    let count = view.players.len();
    let next = (1..count)
        .map(|offset| &view.players[(active + offset) % count])
        .find(|player| !player.left)?;
    Some(if next.id == me {
        "To your turn".to_owned()
    } else {
        format!("To {}'s turn", next.name)
    })
}

/// The answer most moves take, as MTG Arena's big button: filled with the accent, with its
/// key beside the words, glowing while it waits.
pub(super) fn primary_answer(
    ui: &mut egui::Ui,
    label: &str,
    detail: Option<&str>,
    hint: &str,
    value: Answer,
    answer: &mut Option<Answer>,
) {
    let glow = ui.painter().add(egui::Shape::Noop);
    // Where the answer leads, small under the word, as MTG Arena's "Next" says "To Combat".
    let text: egui::WidgetText = match detail {
        Some(detail) => {
            let mut job = egui::text::LayoutJob::default();
            for (part, small) in [(label.to_owned(), false), (format!("\n{detail}"), true)] {
                let text = if small {
                    RichText::new(part)
                        .small()
                        .color(theme::BACKGROUND.gamma_multiply(0.8))
                } else {
                    RichText::new(part).strong().color(theme::BACKGROUND)
                };
                text.append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
            }
            job.into()
        }
        None => RichText::new(label)
            .strong()
            .color(theme::BACKGROUND)
            .into(),
    };
    let mut button = egui::Button::new(text)
        .fill(theme::ACCENT)
        .min_size(egui::vec2(120.0, 34.0));
    if !hint.is_empty() {
        button = button.shortcut_text(
            RichText::new(hint)
                .small()
                .color(theme::BACKGROUND.gamma_multiply(0.75)),
        );
    }
    let response = ui.add(button);
    if ui.is_enabled() {
        let breath = breath(ui, 2.2);
        ui.painter().set(
            glow,
            egui::Shape::rect_filled(
                response.rect.expand(3.0 + 2.0 * breath),
                12.0_f32,
                theme::ACCENT.gamma_multiply(0.12 + 0.12 * breath),
            ),
        );
    }
    if response.clicked() {
        *answer = Some(value);
    }
}

pub(super) fn respond(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    value: Answer,
    answer: &mut Option<Answer>,
) {
    let label = label.into();
    let text = label.text();
    if !text.is_empty() && mana::button(ui, text).clicked() {
        *answer = Some(value);
    }
}

/// A number to choose, with its label: beside the box when short, as a player's name, and on a
/// line of its own above it when long, so the label wraps in the dock and the box stays in
/// sight (a long one pushed the box behind the hand).
///
/// Whether Enter was pressed in the field: typing a number and pressing Enter answers the
/// question, as Enter does once the field is left.
pub(super) fn amount_field(ui: &mut egui::Ui, amount: &Amount, value: &mut i32) -> bool {
    let field = |ui: &mut egui::Ui, value: &mut i32| {
        let response = crate::stepper::number(ui, value, amount.min..=amount.max, |value| {
            // A drag across a few hundred points covers the range: fine steps for a small
            // one, whole numbers quickly for a large one.
            value.speed((f64::from(amount.max - amount.min) / 200.0).clamp(0.05, 1.0))
        });
        response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
    };
    let label = crate::announce::without_object_tags(&amount.label);
    if label.chars().count() <= 24 {
        ui.horizontal(|ui| {
            mana::label(ui, &label, |text| RichText::new(text));
            field(ui, value)
        })
        .inner
    } else {
        mana::label(ui, &label, |text| RichText::new(text));
        field(ui, value)
    }
}

/// Your stops and the game settings XMage keeps for your session, as the stock Preferences
/// dialog's phases and game tabs offer them. Used in a game and on the Preferences screen.
pub fn game_preferences_form(ui: &mut egui::Ui, settings: &mut GamePreferences) {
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
    ui.checkbox(
        &mut settings.allow_hand_requests,
        "Let players and spectators ask to see your hand",
    );
    ui.horizontal(|ui| {
        ui.label("Choose targets for you when only one choice fits");
        egui::ComboBox::from_id_salt("auto-target-level")
            .selected_text(AUTO_TARGET[usize::from(settings.auto_target_level.min(2))].0)
            .show_ui(ui, |ui| {
                for (level, (label, help)) in AUTO_TARGET.iter().enumerate() {
                    ui.selectable_value(&mut settings.auto_target_level, level as u8, *label)
                        .on_hover_text(*help);
                }
            });
    });
    ui.checkbox(
        &mut settings.graveyard_order,
        "Ask for the order of cards put into a graveyard together",
    );
}

/// The stock client's auto-target levels, in the order XMage numbers them.
pub(super) const AUTO_TARGET: [(&str, &str); 3] = [
    ("None", "You choose every target yourself."),
    (
        "Most",
        "Everything except effects that hurt you, such as discarding, destroying, sacrificing \
         or exiling something of yours.",
    ),
    ("All", "Every target with only one possible choice."),
];

/// Your stops as the phase strip shows them.
#[derive(Clone, Copy)]
pub(super) struct StopMarks {
    pub(super) preferences: GamePreferences,
    /// Whether the turn under way is yours; a click on a step changes its stop for that turn.
    pub(super) own_turn: bool,
    pub(super) editable: bool,
}

/// The turn's steps as a track with the current step highlighted. With your stops, as MTG
/// Arena's phase bar shows them, an amber mark under a step stops there on your turn and a
/// blue mark over it stops there on opponents' turns. A click on a step changes its stop for
/// the turn under way and a right-click offers both, which become your saved phase stops.
pub(super) fn phase_strip(
    ui: &mut egui::Ui,
    step: &str,
    marks: Option<StopMarks>,
) -> Option<GamePreferences> {
    // Each step with its place in the stops XMage keeps for a turn, where it has one.
    const STEPS: [(&str, &str, Option<usize>); 11] = [
        ("UNTAP", "Untap", None),
        ("UPKEEP", "Upkeep", Some(0)),
        ("DRAW", "Draw", Some(1)),
        ("PRECOMBAT_MAIN", "Main 1", Some(2)),
        ("BEGIN_COMBAT", "Combat", Some(3)),
        ("DECLARE_ATTACKERS", "Attack", None),
        ("DECLARE_BLOCKERS", "Block", None),
        ("COMBAT_DAMAGE", "Damage", None),
        ("END_COMBAT", "End combat", Some(4)),
        ("POSTCOMBAT_MAIN", "Main 2", Some(5)),
        ("END_TURN", "End", Some(6)),
    ];
    let displayed = match step {
        "FIRST_COMBAT_DAMAGE" => "COMBAT_DAMAGE",
        "CLEANUP" => "END_TURN",
        other => other,
    };
    let font = egui::FontId::proportional(12.5);
    let galleys: Vec<_> = STEPS
        .iter()
        .map(|(_, label, _)| {
            // Laid out without a colour, so each label takes the colour it is painted with.
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let padding = egui::vec2(10.0, if marks.is_some() { 6.0 } else { 4.0 });
    let size = egui::vec2(
        galleys
            .iter()
            .map(|galley| galley.size().x + padding.x * 2.0)
            .sum(),
        galleys[0].size().y + padding.y * 2.0,
    );
    let (track, _) = ui.allocate_exact_size(size, egui::Sense::hover());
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

    let mut changed = None;
    let mut hovered = None;
    if let Some(marks) = marks.filter(|marks| marks.editable) {
        for (index, (slot, (_, label, stop))) in slots.iter().zip(STEPS).enumerate() {
            let Some(stop) = stop else {
                continue;
            };
            let own = marks.preferences.own_turn[stop];
            let theirs = marks.preferences.opponent_turn[stop];
            let state = |on: bool| if on { "stops" } else { "passes" };
            let response = ui
                .interact(
                    *slot,
                    ui.id().with(("phase-stop", index)),
                    egui::Sense::click(),
                )
                .on_hover_text(format!(
                    "{label}: {} on your turn, {} on opponents' turns.\n\
                     Click to change it for {}; right-click for both.",
                    state(own),
                    state(theirs),
                    if marks.own_turn {
                        "your turns"
                    } else {
                        "opponents' turns"
                    },
                ));
            if response.hovered() {
                hovered = Some(index);
            }
            let mut preferences = marks.preferences;
            if response.clicked() {
                let turn = if marks.own_turn {
                    &mut preferences.own_turn
                } else {
                    &mut preferences.opponent_turn
                };
                turn[stop] = !turn[stop];
                changed = Some(preferences);
            }
            response.context_menu(|ui| {
                let (mut own, mut theirs) = (own, theirs);
                if ui.checkbox(&mut own, "Stop here on your turn").changed() {
                    preferences.own_turn[stop] = own;
                    changed = Some(preferences);
                    ui.close();
                }
                if ui
                    .checkbox(&mut theirs, "Stop here on opponents' turns")
                    .changed()
                {
                    preferences.opponent_turn[stop] = theirs;
                    changed = Some(preferences);
                    ui.close();
                }
            });
        }
    }

    let painter = ui.painter();
    painter.rect_filled(track, 99.0_f32, theme::RAISED);
    let current = STEPS.iter().position(|(value, _, _)| *value == displayed);
    if let Some(index) = hovered.filter(|index| current != Some(*index)) {
        painter.rect_filled(slots[index], 99.0_f32, theme::HOVER);
    }
    // The highlight sits on the current step; the window stays still, so it doesn't slide.
    let highlight = current.map(|index| slots[index]);
    if let Some(pill) = highlight {
        painter.rect_filled(
            pill.expand(2.0),
            99.0_f32,
            theme::ACCENT.gamma_multiply(0.18),
        );
        painter.rect_filled(pill, 99.0_f32, theme::ACCENT);
    }
    for (index, (galley, slot)) in galleys.into_iter().zip(&slots).enumerate() {
        let covered = current == Some(index);
        let color = if covered {
            theme::BACKGROUND
        } else {
            theme::MUTED
        };
        painter.galley(slot.min + padding, galley, color);
    }
    if let Some(marks) = marks {
        let preferences = changed.unwrap_or(marks.preferences);
        for (slot, (_, _, stop)) in slots.iter().zip(STEPS) {
            let Some(stop) = stop else {
                continue;
            };
            let width = (slot.width() - padding.x * 2.0).clamp(8.0, 18.0);
            for (on, y, color) in [
                (
                    preferences.opponent_turn[stop],
                    slot.top() + 2.0,
                    theme::INFO,
                ),
                (
                    preferences.own_turn[stop],
                    slot.bottom() - 4.0,
                    theme::WARNING,
                ),
            ] {
                if on {
                    // A dark edge keeps the mark visible on the current step's highlight.
                    let mark = egui::Rect::from_min_size(
                        egui::pos2(slot.center().x - width / 2.0, y),
                        egui::vec2(width, 2.0),
                    );
                    painter.rect_filled(mark.expand(1.0), 1.5_f32, theme::BACKGROUND);
                    painter.rect_filled(mark, 1.0_f32, color);
                }
            }
        }
    }
    changed
}

/// A rounded card in the right column, matching the seats' corners.
pub(super) fn column_card(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 14.0_f32, theme::SURFACE);
    painter.rect_stroke(
        rect,
        14.0_f32,
        egui::Stroke::new(1.0_f32, theme::BORDER),
        egui::StrokeKind::Inside,
    );
}

/// A small fan of face-down card backs, one per card in a player's hand (up to seven).
pub(super) fn hand_backs(ui: &mut egui::Ui, count: i64) {
    let shown = usize::try_from(count.clamp(0, 7)).unwrap_or(0);
    if shown == 0 {
        return;
    }
    let back = egui::vec2(15.0, 21.0);
    let step = 8.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(back.x + step * (shown - 1) as f32, 34.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    for index in 0..shown {
        let card = egui::Rect::from_min_size(
            egui::pos2(
                rect.left() + step * index as f32,
                rect.center().y - back.y / 2.0,
            ),
            back,
        );
        // A dark edge separates each back from the one beneath it.
        painter.rect_filled(card.expand(1.0), 3.0_f32, Color32::from_black_alpha(160));
        painter.rect_filled(card, 2.5_f32, Color32::from_rgb(86, 58, 36));
        painter.rect_stroke(
            card.shrink(2.0),
            1.5_f32,
            egui::Stroke::new(1.0_f32, Color32::from_rgb(186, 140, 80)),
            egui::StrokeKind::Inside,
        );
    }
}

/// The glass panel under a seat or the dock, outlined in the accent for the active player.
pub(super) fn glass(painter: &egui::Painter, rect: egui::Rect, active: bool) {
    painter.rect_filled(rect, 14.0_f32, Color32::from_black_alpha(70));
    painter.rect_stroke(
        rect,
        14.0_f32,
        egui::Stroke::new(
            1.0_f32,
            if active {
                theme::ACCENT.gamma_multiply(0.5)
            } else {
                Color32::from_white_alpha(18)
            },
        ),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn mana_fill(color: ManaColor) -> Color32 {
    match color {
        ManaColor::White => Color32::from_rgb(246, 238, 206),
        ManaColor::Blue => Color32::from_rgb(110, 172, 236),
        ManaColor::Black => Color32::from_rgb(168, 156, 166),
        ManaColor::Red => Color32::from_rgb(238, 118, 96),
        ManaColor::Green => Color32::from_rgb(112, 194, 128),
        ManaColor::Colorless => Color32::from_rgb(196, 198, 206),
    }
}

/// "POISON" or "poison" as "Poison".
pub(super) fn title_word(word: &str) -> String {
    let lower = word.to_lowercase();
    let mut characters = lower.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

/// A card anywhere in the game view or the current prompt, by id.
/// The words a card carries for choices: its name, its card types and subtypes, and its
/// colours, lowercased. "Legendary Creature — Human Soldier" gives creature, human and soldier.
pub(super) fn card_terms(name: &str, type_line: &str, mana: &str) -> Vec<String> {
    let mut terms = vec![name.to_lowercase()];
    for face in type_line.split(" // ") {
        let (types, subtypes) = face.split_once('—').unwrap_or((face, ""));
        terms.extend(
            types
                .split_whitespace()
                .chain(subtypes.split_whitespace())
                .map(str::to_lowercase),
        );
    }
    for (symbol, colour) in [
        ('W', "white"),
        ('U', "blue"),
        ('B', "black"),
        ('R', "red"),
        ('G', "green"),
    ] {
        if mana.contains(symbol) {
            terms.push(colour.to_owned());
        }
    }
    terms.sort();
    terms.dedup();
    terms
}

/// Your deck's terms, counted by copies, from the catalogue's type lines and mana costs.
pub(super) fn deck_terms(deck: &Deck, store: &Store) -> HashMap<String, u32> {
    let mut terms = HashMap::new();
    for entry in deck
        .section(Zone::Main)
        .entries
        .iter()
        .chain(&deck.section(Zone::Sideboard).entries)
    {
        let faces = store
            .card_by_printing(&entry.set_code, &entry.number)
            .ok()
            .flatten()
            .map(|(_, faces)| faces)
            .unwrap_or_default();
        let type_line = faces
            .iter()
            .map(|face| face.type_line.as_str())
            .collect::<Vec<_>>()
            .join(" // ");
        let mana: String = faces.iter().map(|face| face.mana_cost.as_str()).collect();
        for term in card_terms(&entry.name, &type_line, &mana) {
            *terms.entry(term).or_insert(0) += u32::from(entry.quantity);
        }
    }
    terms
}

/// The terms of every card in view: your hand, the stack, battlefields, graveyards, exile,
/// command zones and revealed cards.
pub(super) fn seen_terms(view: &GameView) -> HashSet<String> {
    let seats = view.players.iter().flat_map(|seat| {
        seat.battlefield
            .iter()
            .chain(&seat.graveyard)
            .chain(&seat.exile)
            .chain(&seat.command)
    });
    view.hand
        .iter()
        .chain(&view.stack)
        .chain(seats)
        .chain(view.zones.iter().flat_map(|zone| &zone.cards))
        .flat_map(|card| card_terms(&card.name, &card.type_line, &card.mana))
        .collect()
}

/// A choice's items in display order: those your deck carries first, most copies first; then
/// those seen this game or marked by XMage (an opponent's creature types, say); then the rest,
/// each group in the server's order.
pub(super) fn choice_order(
    choice: &crate::game::Choice,
    deck: Option<&HashMap<String, u32>>,
    seen: &HashSet<String>,
) -> Vec<(Group, usize)> {
    let mut order: Vec<(Group, u32, usize)> = choice
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let key = item.key.to_lowercase();
            let copies = deck.and_then(|deck| deck.get(&key)).copied().unwrap_or(0);
            let marked = item.label.ends_with("(me)") || item.label.ends_with("(opponent)");
            let group = if copies > 0 {
                Group::Deck
            } else if marked || seen.contains(&key) {
                Group::Seen
            } else {
                Group::Rest
            };
            (group, copies, index)
        })
        .collect();
    order.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    order
        .into_iter()
        .map(|(group, _, index)| (group, index))
        .collect()
}

/// A card the catalogue knows by name, drawn with its printing's picture.
pub(super) fn catalogue_card(printing: &Printing, faces: &[Face]) -> GameCard {
    let face = faces.first();
    GameCard {
        art_name: printing.name.clone(),
        name: printing.name.clone(),
        set: printing.set_code.to_ascii_uppercase(),
        number: printing.number.clone(),
        token: printing.token,
        type_line: face.map(|face| face.type_line.clone()).unwrap_or_default(),
        mana: face.map(|face| face.mana_cost.clone()).unwrap_or_default(),
        rules: face.map(|face| face.rules.clone()).unwrap_or_default(),
        stats: face
            .map(|face| face.stats.replace(' ', ""))
            .unwrap_or_default(),
        ..GameCard::default()
    }
}

/// A game log line with the objects it names highlighted, as the stock log links them: hover
/// one to see the card (see [`named_card`]).
pub(super) fn log_line(
    ui: &mut egui::Ui,
    pieces: &[LogPiece],
    game: InGame<'_>,
    store: &Store,
    images: &mut CardImages,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for piece in pieces {
            match piece {
                LogPiece::Text(text) if mana::has_symbols(text) => {
                    mana::label(ui, text, |text| RichText::new(text));
                }
                LogPiece::Text(text) => {
                    ui.label(text.as_str());
                }
                LogPiece::Object {
                    name,
                    id,
                    alternative,
                } => {
                    let response = ui.add(
                        egui::Label::new(RichText::new(name).color(theme::palette().accent))
                            .sense(egui::Sense::hover()),
                    );
                    response.on_hover_ui(|ui| {
                        let card =
                            named_card(game, *id, alternative.as_deref().unwrap_or(name), store);
                        match card {
                            Some((card, _)) => card_preview(ui, &card, images),
                            None => {
                                ui.label(name.as_str());
                            }
                        }
                    });
                }
            }
        }
    });
}

/// A card's picture with its text beside the pointer, for hints.
pub(super) fn card_preview(ui: &mut egui::Ui, card: &GameCard, images: &mut CardImages) {
    ui.set_max_width(260.0);
    let width = 240.0;
    if let Some(texture) = images.texture_fixed(card, width * ui.ctx().pixels_per_point()) {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(width, width * board::CARD_ASPECT),
            egui::Sense::hover(),
        );
        board::paint_picture(ui.painter(), rect, &texture);
    } else {
        // The picture is still loading; ask for another frame while the tooltip is open.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    board::card_text(ui, card);
}

/// The ability menu's entries for finishing and cancelling the modes of a modal spell, which
/// XMage adds itself (`Modes.CHOOSE_OPTION_DONE_ID` and `CHOOSE_OPTION_CANCEL_ID`).
pub(super) const ABILITY_DONE: Uuid = Uuid::from_u128(0x33e72ad6_17ae_4bfb_a097_6e7aa06b49e9);
pub(super) const ABILITY_CANCEL: Uuid = Uuid::from_u128(0x0125bd0c_5610_4eba_bc80_fc6d0a7b9de6);

/// Cancels an ability choice: by the server's own Cancel entry when it sent one, which also
/// clears the modes chosen so far, otherwise as the stock picker closes.
pub(super) fn ability_cancel(choices: &[(Uuid, String)]) -> Answer {
    if choices.iter().any(|(id, _)| *id == ABILITY_CANCEL) {
        Answer::Choose(ABILITY_CANCEL)
    } else {
        Answer::Boolean(false)
    }
}

pub(super) fn find_card<'a>(
    view: &'a GameView,
    prompt: Option<&'a Prompt>,
    hands: &'a [CardZone],
    id: Uuid,
) -> Option<&'a GameCard> {
    view_cards(view)
        .chain(prompt.into_iter().flat_map(Prompt::cards))
        .chain(hands.iter().flat_map(|hand| &hand.cards))
        .find(|card| card.id == id)
}

/// Every card a view shows: your hand, the stack, each seat's zones and the zones open to look
/// at.
fn view_cards(view: &GameView) -> impl Iterator<Item = &GameCard> {
    let seats = view.players.iter().flat_map(|seat| {
        seat.battlefield
            .iter()
            .chain(&seat.graveyard)
            .chain(&seat.exile)
            .chain(&seat.command)
            .chain(&seat.sideboard)
    });
    view.hand
        .iter()
        .chain(&view.stack)
        .chain(seats)
        .chain(view.zones.iter().flat_map(|zone| &zone.cards))
}

/// Every card seen in this game, by object and by name. A card named where it isn't in view (a
/// spell that has resolved, one cast before a view shows it, a choice that names a card) shows
/// in the printing this game plays, not whichever printing the catalogue prefers: XMage gives
/// a spell on the stack an object of its own, not its card's.
#[derive(Default)]
pub(super) struct SeenCards {
    by_id: HashMap<Uuid, GameCard>,
    by_name: HashMap<String, GameCard>,
}

impl SeenCards {
    /// Notes the cards of a view as they are in it.
    pub(super) fn record_view(&mut self, view: &GameView) {
        self.record(view_cards(view));
    }

    /// Notes these cards as they are now.
    pub(super) fn record<'a>(&mut self, cards: impl IntoIterator<Item = &'a GameCard>) {
        for card in cards {
            // A face-down card shows nothing of its printing, and a card without a set has none.
            if card.face_down || card.set.is_empty() {
                continue;
            }
            for name in [&card.name, &card.art_name] {
                if !name.is_empty() {
                    self.by_name.insert(name.clone(), card.clone());
                }
            }
            self.by_id.insert(card.id, card.clone());
        }
    }

    /// The object as this game last showed it.
    pub(super) fn object(&self, id: Uuid) -> Option<&GameCard> {
        self.by_id.get(&id)
    }

    /// The card of this name as this game last showed it.
    pub(super) fn named(&self, name: &str) -> Option<&GameCard> {
        self.by_name.get(name)
    }
}

/// Where a card the game names was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Found {
    /// In this game: as it is now, as it was last seen, or the printing it plays under its name.
    Game,
    /// Only in the catalogue, under its name: this game hasn't shown it yet.
    Catalogue,
}

/// What the game shows and has shown: the view, the open question, other players' hands you
/// may see, and every card seen.
pub(super) type InGame<'a> = (
    &'a GameView,
    Option<&'a Prompt>,
    &'a [CardZone],
    &'a SeenCards,
);

/// The card a log line names: as it is in the game when it is in view, as this game last
/// showed that object, the printing this game plays under its name, or, for a card the game
/// hasn't shown, the catalogue's preferred printing.
pub(super) fn named_card(
    (view, prompt, hands, seen): InGame<'_>,
    id: Option<Uuid>,
    name: &str,
    store: &Store,
) -> Option<(GameCard, Found)> {
    id.and_then(|id| find_card(view, prompt, hands, id).or_else(|| seen.object(id)))
        .or_else(|| seen.named(name))
        .map(|card| (card.clone(), Found::Game))
        .or_else(|| {
            store
                .preferred_printing(name)
                .ok()
                .flatten()
                .map(|(printing, faces)| (catalogue_card(&printing, &faces), Found::Catalogue))
        })
}

/// "4 card types: Artifact, Creature, Instant, Land" for a graveyard.
pub(super) fn graveyard_types(cards: &[GameCard]) -> String {
    let mut types: Vec<String> = Vec::new();
    for card in cards {
        for word in card.types.split_whitespace() {
            let word = title_word(word);
            if !types.contains(&word) {
                types.push(word);
            }
        }
    }
    types.sort();
    match types.len() {
        0 => "No card types".to_owned(),
        1 => format!("1 card type: {}", types[0]),
        count => format!("{count} card types: {}", types.join(", ")),
    }
}

/// A player's time left, priority time and buffer together as the stock timer shows it,
/// counted down for the player with priority since the view arrived, buffer first as XMage
/// spends it; and whether buffer time remains. None without a timer.
/// How long until a clock counting whole seconds from `elapsed` shows its next value, so it
/// redraws once a second and not more.
pub(super) fn until_next_second(elapsed: f64) -> std::time::Duration {
    std::time::Duration::from_secs_f64((1.0 - elapsed.max(0.0).fract()).max(0.02))
}

pub(super) fn clock(seat: &GamePlayer, elapsed: f64) -> Option<(i64, bool)> {
    if seat.clock <= 0 && seat.buffer <= 0 {
        return None;
    }
    let spent = if seat.priority {
        elapsed.max(0.0) as i64
    } else {
        0
    };
    let buffer = (seat.buffer - spent).max(0);
    let clock = (seat.clock - (spent - seat.buffer).max(0)).max(0);
    // The stock timer shows both together.
    Some((clock + buffer, buffer > 0))
}

/// A player's name and state line: priority, active turn, waiting, a computer, or left.
pub(super) fn identity_text(ui: &mut egui::Ui, seat: &GamePlayer, local: bool, elapsed: f64) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.add(
                egui::Label::new(
                    RichText::new(if local { "You" } else { &seat.name })
                        .strong()
                        .size(14.5)
                        .color(theme::TEXT),
                )
                .truncate(),
            );
            crate::flags::show(ui, &seat.flag);
        });
        let (state, tone) = if seat.left {
            ("Out of the game", theme::DANGER)
        } else if seat.priority {
            ("Priority", theme::WARNING)
        } else if seat.active {
            ("Active turn", theme::ACCENT)
        } else if seat.human {
            ("Waiting", theme::MUTED)
        } else {
            ("Computer", theme::MUTED)
        };
        let (line, tone) = match clock(seat, elapsed) {
            Some((seconds, buffer)) => {
                if seat.priority {
                    ui.ctx().request_repaint_after(until_next_second(elapsed));
                }
                // The stock timer's colours: green while the buffer lasts, red under five
                // minutes.
                let tone = if buffer {
                    theme::ACCENT
                } else if seconds < 300 {
                    theme::DANGER
                } else {
                    tone
                };
                let time = format!("{}:{:02}", seconds / 60, seconds % 60);
                (Some(time), tone)
            }
            None => (None, tone),
        };
        let full = match &line {
            Some(time) => format!("{state} · {time}"),
            None => state.to_owned(),
        };
        // A narrow seat keeps the clock whole rather than cut it off: the colour still tells
        // the state, and the full line shows on hover.
        let font = egui::TextStyle::Small.resolve(ui.style());
        let width = ui
            .painter()
            .layout_no_wrap(full.clone(), font, tone)
            .size()
            .x;
        let shown = match line {
            Some(time) if width > ui.available_width() => time,
            _ => full.clone(),
        };
        let label = ui.add(egui::Label::new(RichText::new(&shown).small().color(tone)).truncate());
        if shown != full {
            label.on_hover_text(full);
        }
    });
}
