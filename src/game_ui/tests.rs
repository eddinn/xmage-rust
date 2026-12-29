//! Tests of the game screen's reading of views and prompts.

use super::*;
use crate::game::Choice;

#[test]
fn the_priority_ring_stays_clear_of_the_library_and_hand_counts() {
    let identity = egui::Rect::from_min_size(egui::pos2(32.0, 100.0), egui::vec2(165.0, 46.0));
    for gap in [4.0, 6.0, 20.0] {
        let counts = identity.translate(egui::vec2(0.0, identity.height() + gap));
        let ring = table::priority_outline(identity, Some(counts));
        assert!(ring.contains_rect(identity));
        assert!(ring.bottom() + 2.0 < counts.top());
        assert_eq!(ring.top(), identity.top() - 6.0);
    }
    assert_eq!(
        table::priority_outline(identity, None),
        identity.expand(6.0)
    );
}

#[test]
fn a_partial_catalogue_uses_other_printings_and_recognises_basic_lands() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let lookup = |name| store.deck_printing("10E", "368", name).1;
    for name in ["Island", "Snow-Covered Island", "Wastes"] {
        assert!(lookup(name)[0].type_line.contains("Land"));
    }
    assert!(lookup("Island Sanctuary").is_empty());
    assert!(lookup("[10E:368]").is_empty());
    let face = crate::catalogue::Face {
        name: "Island Sanctuary".into(),
        type_line: "Enchantment".into(),
        ..Default::default()
    };
    store
        .insert_test_printing(
            "other",
            &face.name,
            "LEA",
            "23",
            std::slice::from_ref(&face),
        )
        .unwrap();
    assert_eq!(lookup("Island Sanctuary")[0].type_line, "Enchantment");
    let island = crate::catalogue::Face {
        name: "Island".into(),
        type_line: "Basic Land — Island".into(),
        ..Default::default()
    };
    store
        .insert_test_printing(
            "exact",
            &island.name,
            "10E",
            "368",
            std::slice::from_ref(&island),
        )
        .unwrap();
    assert_eq!(lookup("Island")[0].type_line, island.type_line);
}

#[test]
fn a_restored_sideboard_keeps_the_offered_sections_and_only_fills_missing_names() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::from_u128(1),
            parent_table: None,
            game: Uuid::from_u128(2),
            player: Some(Uuid::from_u128(3)),
        },
        "Duel".into(),
        false,
    );
    let island = |name: &str, quantity| crate::deck::Entry {
        name: name.into(),
        set_code: "10E".into(),
        number: "368".into(),
        quantity,
    };
    let mut original = Deck::new("Submitted".into());
    original
        .add_printing(Zone::Main, island("Island", 60))
        .unwrap();
    panel.set_deck(Some(original));
    let mut offer = Deck::new("Server".into());
    offer
        .add_printing(Zone::Main, island("[10E:368]", 59))
        .unwrap();
    panel.name_sideboard_cards(&mut offer);
    assert_eq!(
        offer.section(Zone::Main).entries[0].name,
        "[10E:368]",
        "different pool"
    );
    offer
        .add_printing(Zone::Sideboard, island("Already named", 1))
        .unwrap();
    panel.name_sideboard_cards(&mut offer);
    assert_eq!(offer.section(Zone::Main).entries, [island("Island", 59)]);
    assert_eq!(
        offer.section(Zone::Sideboard).entries,
        [island("Already named", 1)]
    );
}

#[test]
fn the_library_tracker_counts_and_smart_stops_pass_when_nothing_is_playable() {
    let me = Uuid::from_u128(1);
    let mut deck = Deck::new("Burn".into());
    for (set, number, name, quantity) in [
        ("M10", "146", "Lightning Bolt", 2),
        ("M11", "149", "Lightning Bolt", 2),
        ("M10", "230", "Mountain", 3),
    ] {
        deck.add_printing(
            Zone::Main,
            crate::deck::Entry {
                set_code: set.into(),
                number: number.into(),
                name: name.into(),
                quantity,
            },
        )
        .unwrap();
    }
    let card = |id: u128, name: &str, types: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        types: types.into(),
        ..GameCard::default()
    };
    let make = || GameView {
        hand: vec![
            card(13, "Lightning Bolt", "INSTANT"),
            card(14, "Lightning Bolt", "INSTANT"),
        ],
        players: vec![GamePlayer {
            id: me,
            name: "You".into(),
            battlefield: vec![card(10, "Mountain", "LAND"), card(11, "Mountain", "LAND")],
            graveyard: vec![card(12, "Lightning Bolt", "INSTANT")],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let view = make();
    let (left, gone) = library_cards(&deck, &view, &view.players[0]);
    assert_eq!(
        left,
        [("Lightning Bolt".to_owned(), 1), ("Mountain".to_owned(), 1)],
        "three Bolts seen across two printings"
    );
    assert!(gone.is_empty());
    let mut all_seen = make();
    all_seen.hand.push(card(15, "Lightning Bolt", "INSTANT"));
    let (_, gone) = library_cards(&deck, &all_seen, &all_seen.players[0]);
    assert_eq!(gone, ["Lightning Bolt"]);

    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let select = GamePrompt::Select {
        message: "Play spells".into(),
        combat: None,
        special: None,
    };
    let with = |playable: &[u128]| {
        let mut view = make();
        view.playable = playable.iter().map(|id| Uuid::from_u128(*id)).collect();
        Arc::new(view)
    };
    panel.prompt = Some(Prompt::new(5, select.clone(), with(&[10, 11])));
    assert_eq!(panel.smart_pass(), None, "the setting is off");
    panel.smart_stops = true;
    assert_eq!(panel.smart_pass(), Some(5), "only lands to tap for mana");
    panel.smart_passed = Some(5);
    assert_eq!(panel.smart_pass(), None, "each prompt once");
    panel.prompt = Some(Prompt::new(6, select.clone(), with(&[10, 13])));
    assert_eq!(panel.smart_pass(), None, "a Bolt to cast");
    panel.prompt = Some(Prompt::new(7, select, with(&[])));
    panel.full_control = true;
    assert_eq!(panel.smart_pass(), None, "full control stops everywhere");
}

#[test]
fn a_transformed_card_and_a_land_with_another_ability_count_as_played() {
    let me = Uuid::from_u128(1);
    let mut deck = Deck::new("Delver".into());
    for (number, name) in [("47", "Delver of Secrets"), ("1", "Wasteland")] {
        deck.add_printing(
            Zone::Main,
            crate::deck::Entry {
                set_code: "MID".into(),
                number: number.into(),
                name: name.into(),
                quantity: 1,
            },
        )
        .unwrap();
    }
    let front = GameCard {
        name: "Delver of Secrets".into(),
        ..GameCard::default()
    };
    let wasteland = GameCard {
        id: Uuid::from_u128(11),
        name: "Wasteland".into(),
        types: "LAND".into(),
        rules: "{T}: Add {C}.\n{T}, Sacrifice Wasteland: Destroy target nonbasic land.".into(),
        ..GameCard::default()
    };
    let view = GameView {
        players: vec![GamePlayer {
            id: me,
            battlefield: vec![
                GameCard {
                    id: Uuid::from_u128(10),
                    name: "Insectile Aberration".into(),
                    types: "CREATURE".into(),
                    transformed: true,
                    other_face: Some(Box::new(front)),
                    ..GameCard::default()
                },
                wasteland,
            ],
            ..GamePlayer::default()
        }],
        playable: [Uuid::from_u128(11)].into_iter().collect(),
        ..GameView::default()
    };
    let (left, gone) = library_cards(&deck, &view, &view.players[0]);
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(gone, ["Delver of Secrets", "Wasteland"]);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    panel.smart_stops = true;
    let select = GamePrompt::Select {
        message: "Play spells".into(),
        combat: None,
        special: None,
    };
    panel.prompt = Some(Prompt::new(5, select, Arc::new(view)));
    assert_eq!(panel.smart_pass(), None, "Wasteland can destroy a land");
}

#[test]
fn the_dock_names_who_you_wait_for_and_turns_bring_a_recap() {
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let view = |turn: i64, active: u128, priority: &str, life: i64| {
        let seat = |id: u128, name: &str, life: i64| GamePlayer {
            id: Uuid::from_u128(id),
            name: name.into(),
            life,
            active: id == active,
            ..GamePlayer::default()
        };
        Arc::new(GameView {
            turn,
            step: "UPKEEP".into(),
            priority_player: priority.into(),
            players: vec![seat(1, "You", life), seat(2, "Computer 1", 20)],
            ..GameView::default()
        })
    };
    let mine = view(1, 1, "You", 20);
    panel.follow_turns(&mine, true);
    assert_eq!(panel.waiting_clock(&mine), None, "your own priority");
    // You pass on to your next turn; later in your own turn, a view that asks you nothing
    // shows a burn spell's damage. You never saw it, so it belongs in the recap.
    let passed = view(1, 1, "Computer 1", 18);
    panel.recording.record_view(&passed);
    panel.follow_turns(&passed, false);
    let theirs = view(2, 2, "Computer 1", 18);
    panel.recording.record_view(&theirs);
    panel.follow_turns(&theirs, false);
    assert_eq!(
        panel.waiting_clock(&theirs),
        Some(("Waiting for Computer 1 · 0:00".to_owned(), false))
    );
    assert!(panel.recap.is_none());
    // The computer's spell resolves with no view showing it on the stack; the log tells it.
    panel.view = Some(Arc::clone(&theirs));
    panel.receive_chat(ChatEvent {
        room: Uuid::nil(),
        message_id: 1,
        kind: "GAME".into(),
        sender: String::new(),
        message: "Computer 1 casts <font color='#FF9933' object_id='00000000-0000-0000-0000-000000000030'>Sign in Blood</font> targeting You".into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    });
    assert_eq!(panel.spells_cast, 0, "the computer's spell isn't yours");
    // Your spells count from the log too, one cast from exile by cascade among them, which
    // left no card in your hand to count by.
    for (id, spell) in [(2, "Bloodbraid Elf"), (3, "Fireball")] {
        panel.receive_chat(ChatEvent {
            room: Uuid::nil(),
            message_id: id,
            kind: "GAME".into(),
            sender: String::new(),
            message: format!("You casts <font color='#FF9933' object_id='00000000-0000-0000-0000-00000000004{id}'>{spell}</font>"),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        });
    }
    assert_eq!(panel.spells_cast, 2);
    let back = view(3, 1, "You", 17);
    panel.follow_turns(&back, true);
    assert_eq!(
        panel.shown_recap().map(|recap| recap.lines.clone()),
        Some(vec![
            "Computer 1 cast Sign in Blood".to_owned(),
            "You lost 3 life (17 now)".to_owned()
        ]),
        "your turn starts with what happened"
    );
    // With the recap turned off, the next turn starts without one.
    panel.recap = None;
    panel.turn_recap = false;
    let theirs = view(4, 2, "Computer 1", 17);
    panel.recording.record_view(&theirs);
    panel.follow_turns(&theirs, false);
    let back = view(5, 1, "You", 14);
    panel.follow_turns(&back, true);
    assert!(panel.recap.is_none(), "the recap is a setting");
}

#[test]
fn a_spell_seen_while_you_were_asked_is_not_told_again() {
    // Found in review, 2026-12-07: the computer's Lightning Bolt in your main phase, seen on
    // the stack while you were asked, came back in the next recap, as the casts were stamped
    // with the replay's step count, which stays the same within a step.
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let view = |turn: i64, active: u128, life: i64| {
        let seat = |id: u128, name: &str, life: i64| GamePlayer {
            id: Uuid::from_u128(id),
            name: name.into(),
            life,
            active: id == active,
            ..GamePlayer::default()
        };
        Arc::new(GameView {
            turn,
            step: "POSTCOMBAT_MAIN".into(),
            players: vec![seat(1, "You", life), seat(2, "Computer 1", 20)],
            ..GameView::default()
        })
    };
    let asked = view(1, 1, 20);
    panel.recording.record_view(&asked);
    panel.follow_turns(&asked, true);
    panel.view = Some(Arc::clone(&asked));
    panel.receive_chat(ChatEvent {
        room: Uuid::nil(),
        message_id: 1,
        kind: "GAME".into(),
        sender: String::new(),
        message: "Computer 1 casts <font color='#FF9933' object_id='00000000-0000-0000-0000-000000000030'>Lightning Bolt</font> targeting You".into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    });
    // Asked again in the same step, with the Bolt's damage taken.
    let again = view(1, 1, 17);
    panel.recording.record_view(&again);
    panel.follow_turns(&again, true);
    let theirs = view(2, 2, 17);
    panel.recording.record_view(&theirs);
    panel.follow_turns(&theirs, false);
    let back = view(3, 1, 17);
    panel.recording.record_view(&back);
    panel.follow_turns(&back, true);
    assert!(
        panel.recap.is_none(),
        "a quiet turn: {:?}",
        panel.shown_recap()
    );
    // Found in the next review: asked with the Bolt on the stack, you pass on to your next
    // turn, and it resolves with no question after it. Its damage is told with its cast.
    panel.view = Some(Arc::clone(&back));
    panel.receive_chat(ChatEvent {
        room: Uuid::nil(),
        message_id: 2,
        kind: "GAME".into(),
        sender: String::new(),
        message: "Computer 1 casts <font color='#FF9933' object_id='00000000-0000-0000-0000-000000000031'>Lightning Bolt</font> targeting You".into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    });
    let mut on_stack = (*view(3, 1, 17)).clone();
    on_stack.stack.push(GameCard {
        name: "Lightning Bolt".into(),
        ..GameCard::default()
    });
    panel.follow_turns(&Arc::new(on_stack), true);
    let theirs = view(4, 2, 14);
    panel.follow_turns(&theirs, false);
    let next = view(5, 1, 14);
    panel.follow_turns(&next, true);
    assert_eq!(
        panel.shown_recap().map(|recap| recap.lines.clone()),
        Some(vec![
            "Computer 1 cast Lightning Bolt".to_owned(),
            "You lost 3 life (14 now)".to_owned()
        ])
    );
}

#[test]
fn the_recap_waits_for_your_turns_first_question() {
    // Found in review, 2026-12-07: the recap was made at your turn's first view, often your
    // upkeep while you passed, so a spell cast in it came too late to be told, and then went
    // with the base at your first question.
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let view = |turn: i64, active: u128, step: &str, life: i64| {
        let seat = |id: u128, name: &str, life: i64| GamePlayer {
            id: Uuid::from_u128(id),
            name: name.into(),
            life,
            active: id == active,
            ..GamePlayer::default()
        };
        Arc::new(GameView {
            turn,
            step: step.into(),
            players: vec![seat(1, "You", life), seat(2, "Computer 1", 20)],
            ..GameView::default()
        })
    };
    let asked = view(1, 1, "PRECOMBAT_MAIN", 20);
    panel.follow_turns(&asked, true);
    let theirs = view(2, 2, "PRECOMBAT_MAIN", 20);
    panel.follow_turns(&theirs, false);
    // Your turn begins while you pass; the computer bolts you in your upkeep.
    let upkeep = view(3, 1, "UPKEEP", 20);
    panel.follow_turns(&upkeep, false);
    assert!(panel.recap.is_none(), "nothing has asked you yet");
    panel.view = Some(Arc::clone(&upkeep));
    panel.receive_chat(ChatEvent {
        room: Uuid::nil(),
        message_id: 1,
        kind: "GAME".into(),
        sender: String::new(),
        message: "Computer 1 casts <font color='#FF9933' object_id='00000000-0000-0000-0000-000000000030'>Lightning Bolt</font> targeting You".into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    });
    let hit = view(3, 1, "UPKEEP", 17);
    panel.follow_turns(&hit, false);
    let main = view(3, 1, "PRECOMBAT_MAIN", 17);
    panel.follow_turns(&main, true);
    assert_eq!(
        panel.shown_recap().map(|recap| recap.lines.clone()),
        Some(vec![
            "Computer 1 cast Lightning Bolt".to_owned(),
            "You lost 3 life (17 now)".to_owned()
        ])
    );
    // Asked again later in the turn: the recap isn't made again.
    panel.recap = None;
    let later = view(3, 1, "POSTCOMBAT_MAIN", 17);
    panel.follow_turns(&later, true);
    assert!(panel.recap.is_none(), "once a turn");
}

#[test]
fn a_creature_killed_in_the_main_phase_it_was_cast_in_counts_as_died() {
    // Seen on macOS, 2026-12-07: Shivan Dragon resolved in main 1 and a Doom Blade killed it
    // in the same main phase; the step's last view showed neither, and the result said no
    // creature of yours died.
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let dragon = GameCard {
        id: Uuid::from_u128(40),
        name: "Shivan Dragon".into(),
        types: "CREATURE".into(),
        ..GameCard::default()
    };
    let view = |battlefield: Vec<GameCard>, graveyard: Vec<GameCard>| {
        Arc::new(GameView {
            turn: 12,
            step: "PRECOMBAT_MAIN".into(),
            players: vec![
                GamePlayer {
                    id: me,
                    name: "You".into(),
                    active: true,
                    battlefield,
                    graveyard,
                    ..GamePlayer::default()
                },
                GamePlayer {
                    id: Uuid::from_u128(2),
                    name: "Computer 1".into(),
                    ..GamePlayer::default()
                },
            ],
            ..GameView::default()
        })
    };
    for (message_id, view) in [
        (1, view(Vec::new(), Vec::new())),
        (2, view(vec![dragon.clone()], Vec::new())),
        (3, view(Vec::new(), vec![dragon])),
    ] {
        panel.update(GameEvent {
            game: Uuid::from_u128(9),
            message_id,
            view,
            kind: GameUpdate::View,
            links: Vec::new(),
        });
    }
    assert_eq!(panel.creatures_died, (1, 0));
}

#[test]
fn done_on_a_choice_of_targets_asked_again_is_answered_again() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let computer = Uuid::from_u128(2);
    let fireball = |chosen: Vec<Uuid>| GamePrompt::Target {
        message: "Select any target".into(),
        targets: vec![Uuid::from_u128(1), computer],
        chosen,
        cards: Vec::new(),
        required: false,
    };
    let ask = |panel: &mut MatchPanel, message_id: i64, kind: GamePrompt| {
        panel.update(GameEvent {
            game: Uuid::from_u128(9),
            message_id,
            view: Arc::new(GameView::default()),
            kind: GameUpdate::Prompt(kind),
            links: Vec::new(),
        });
    };
    let done = |message_id| MatchAction::Answer {
        message_id,
        answer: Answer::Boolean(false),
    };
    // Fireball: the computer chosen, you press Done; XMage asks the same again (as 1.4.63
    // does after a round that added a target), and the client answers Done for you.
    ask(&mut panel, 7, fireball(vec![computer]));
    panel.note_done(Some(&done(7)));
    ask(&mut panel, 8, fireball(vec![computer]));
    assert_eq!(panel.done_again, Some(8));
    // Once: Done answered for you sets up no other.
    panel.done_again = None;
    ask(&mut panel, 9, fireball(vec![computer]));
    assert_eq!(panel.done_again, None, "each Done once");
    // Another question after Done is yours to answer, and an identical one later is a new
    // choice (the next Fireball), not the same asked again.
    ask(&mut panel, 10, fireball(vec![computer]));
    panel.note_done(Some(&done(10)));
    ask(&mut panel, 11, fireball(vec![Uuid::from_u128(1), computer]));
    assert_eq!(panel.done_again, None, "a different choice");
    ask(&mut panel, 12, fireball(vec![computer]));
    assert_eq!(panel.done_again, None, "not right after Done");
    // Cancel with nothing chosen isn't a Done.
    ask(&mut panel, 13, fireball(Vec::new()));
    panel.note_done(Some(&done(13)));
    ask(&mut panel, 14, fireball(Vec::new()));
    assert_eq!(panel.done_again, None, "Cancel");
}

#[test]
fn cards_name_their_types_subtypes_and_colours() {
    let terms = card_terms("Plague Engineer", "Creature — Phyrexian Carrier", "{2}{B}");
    for term in [
        "plague engineer",
        "creature",
        "phyrexian",
        "carrier",
        "black",
    ] {
        assert!(terms.contains(&term.to_owned()), "{term}");
    }
    let split = card_terms("Fire // Ice", "Instant // Instant", "{1}{R} // {1}{U}");
    assert!(split.contains(&"red".to_owned()) && split.contains(&"blue".to_owned()));
}

#[test]
fn choices_put_your_deck_first_then_what_was_seen() {
    let item = |key: &str, label: &str| ChoiceItem {
        key: key.into(),
        label: label.into(),
        hint: None,
    };
    let choice = Choice {
        items: vec![
            item("Elf", "Elf"),
            item("Rat", "Rat (opponent)"),
            item("Zombie", "Zombie"),
            item("Human", "Human"),
            item("Goblin", "Goblin"),
        ],
        ..Choice::default()
    };
    let deck = HashMap::from([("zombie".to_owned(), 4), ("human".to_owned(), 9)]);
    let seen = HashSet::from(["goblin".to_owned()]);
    let order = choice_order(&choice, Some(&deck), &seen);
    let keys: Vec<_> = order
        .iter()
        .map(|(group, index)| (*group, choice.items[*index].key.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            (Group::Deck, "Human"),
            (Group::Deck, "Zombie"),
            (Group::Seen, "Rat"),
            (Group::Seen, "Goblin"),
            (Group::Rest, "Elf"),
        ],
        "most copies first; marked and seen next in the server's order; then the rest"
    );
    // Without a deck, the server's order stands apart from what was seen.
    let order = choice_order(&choice, None, &HashSet::new());
    assert_eq!(order[0], (Group::Seen, 1));
}

#[test]
fn a_whole_library_to_choose_from_wraps_and_scrolls_within_the_table() {
    let table = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 700.0));
    let (width, height) = super::table::card_window_size(table, 53, false, false);
    assert!(width <= table.width() - 40.0, "within the table: {width}");
    assert!(
        height <= table.height() * 0.85,
        "scrolls past most of it: {height}"
    );
    let (small_width, small_height) = super::table::card_window_size(table, 3, false, false);
    assert!(
        small_width < width && small_height < height,
        "three cards, a small window"
    );
    // A narrow table still shows a card a row.
    let narrow = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 400.0));
    let (width, _) = super::table::card_window_size(narrow, 53, false, false);
    assert!((200.0..=260.0).contains(&width), "{width}");
    // A surveil of one card: two halves, each with room for it at full size (2026-12-13: in
    // 280 points it shrank to 60 and the headings' words spread out).
    let (width, height) = super::table::card_window_size(table, 1, false, true);
    let card = 130.0 * crate::sizes::factor(crate::sizes::Area::OtherZones);
    assert!(width >= 2.0 * (card + 12.0) + 24.0, "{width}");
    assert!(
        height >= card * crate::board::CARD_ASPECT + 40.0,
        "{height}"
    );
    // A scry of two: each half takes both side by side.
    let (two, _) = super::table::card_window_size(table, 2, false, true);
    assert!(two >= 4.0 * (card + 12.0) + 24.0, "{two}");
}

#[test]
fn a_game_message_after_a_scrolled_one_opens_at_its_top() {
    // Codex and Fable, 2026-12-07: queued messages shared one dialog, so a tall one after a
    // scrolled tall one opened scrolled down, its heading out of view.
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let tall = |name: &str| {
        (0..80)
            .map(|line| format!("{name} line {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    // The same words three times: OK on each must still show a new dialog, and the third has
    // the first one's dialog again (two take turns).
    for _ in 0..3 {
        panel.messages.push_back(tall("Same"));
    }
    let context = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, crate::theme::SCREEN_ROOM);
    let pass = |panel: &mut MatchPanel, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let _ = context.run(input, |ctx| panel.show_dialogs(ctx, &mut None));
    };
    // Whether the dialog of the message shown now shows a widget above its top edge: scrolled
    // down.
    let scrolled = |context: &egui::Context, panel: &MatchPanel| {
        let id = panel.message_dialog();
        let frame = context
            .memory(|memory| memory.area_rect(id))
            .expect("the message shows");
        context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .filter(|(layer, _)| layer.id == id)
                .flat_map(|(_, widgets)| widgets.iter())
                // Not the backdrop, which covers the window.
                .filter(|widget| widget.rect.width() < frame.width() + 1.0)
                .any(|widget| widget.rect.top() < frame.top() - 1.0)
        })
    };
    for _ in 0..4 {
        pass(&mut panel, Vec::new());
    }
    for next in ["the second", "the third"] {
        pass(
            &mut panel,
            vec![
                egui::Event::PointerMoved(screen.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        for _ in 0..40 {
            pass(&mut panel, Vec::new());
        }
        assert!(
            scrolled(&context, &panel),
            "the message before {next} scrolled down"
        );
        // OK: the next shows in the next pass, in a dialog of its own even with the same words.
        panel.messages.pop_front();
        panel.messages_dismissed += 1;
        for _ in 0..3 {
            pass(&mut panel, Vec::new());
        }
        assert!(!scrolled(&context, &panel), "{next} opens at its top");
    }
}

fn test_result(mine: i64, theirs: i64) -> crate::game::GameResult {
    crate::game::GameResult {
        game: Uuid::from_u128(9),
        won: false,
        game_info: String::new(),
        match_info: String::new(),
        additional_info: String::new(),
        wins: mine,
        wins_needed: 2,
        duration: None,
        game_times: None,
        match_times: None,
        score: String::new(),
        game_type: String::new(),
        games_in_match: 1,
        players: [("You", mine, true), ("test1", theirs, false)]
            .into_iter()
            .map(|(name, wins, local)| crate::game::ResultPlayer {
                name: name.into(),
                life: 0,
                wins,
                left: false,
                local,
            })
            .collect(),
    }
}

#[test]
fn rewinding_commander_damage_never_shows_a_later_hit() {
    let me = Uuid::from_u128(1);
    let mut recording = crate::replay::Recording::new("Commander");
    for (turn, amount) in [(1, None), (2, Some(2)), (3, None), (4, Some(4))] {
        let mut seat = GamePlayer {
            id: me,
            name: "Ann".into(),
            ..Default::default()
        };
        if let Some(amount) = amount {
            seat.battlefield.push(GameCard {
                name: "Isamaru".into(),
                rules: format!("Commander did {amount} combat damage to player Bob."),
                ..Default::default()
            });
        }
        recording.record_view(&Arc::new(GameView {
            turn,
            players: vec![
                seat,
                GamePlayer {
                    id: Uuid::from_u128(2),
                    name: "Bob".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }));
    }
    let panel = MatchPanel::from_replay(recording.clone());
    let steps = &panel.recording.steps;
    assert_eq!(steps[3].view.commander_damage[0].2, 4);
    assert_eq!(
        steps[2].view.commander_damage[0].2, 2,
        "last hit before the card was hidden"
    );
    assert!(steps[0].view.commander_damage.is_empty());

    // A hit and a move to a hidden zone within one step. The last view alone
    // could not recover it. The saved snapshot can.
    let mut damage = CommanderDamage::default();
    let mut hit = recording.steps[1].view.clone();
    damage.record(&mut hit);
    let mut hidden = Arc::new(GameView {
        turn: 2,
        ..Default::default()
    });
    damage.record(&mut hidden);
    let mut saved = crate::replay::Recording::new("Hidden");
    saved.record_view(&hit);
    saved.record_view(&hidden);
    assert_eq!(saved.steps.len(), 1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hidden.xreplay");
    saved.save(&path).unwrap();
    let opened = MatchPanel::from_replay(crate::replay::Recording::open(&path).unwrap());
    assert_eq!(opened.recording.steps[0].view.commander_damage[0].2, 2);

    let mut later = recording.steps[3].view.clone();
    Arc::make_mut(&mut later).step = "COMBAT_DAMAGE".into();
    damage.record(&mut later);
    let mut restart = Arc::new(GameView {
        turn: 4,
        step: "UNTAP".into(),
        ..Default::default()
    });
    let mut extra = Arc::clone(&restart);
    damage.record(&mut extra);
    assert_eq!(
        extra.commander_damage[0].2, 4,
        "an extra untap is not a rollback"
    );
    damage.note_log(&ChatEvent {
        room: Uuid::nil(),
        message_id: 1,
        kind: "GAME".into(),
        sender: String::new(),
        message: "Player request: Rolling back to start of turn 4".into(),
        sound: None,
        time: None,
        turn: None,
        colour: None,
    });
    // The old combat view may still be in flight when the GAME line arrives.
    damage.record(&mut later);
    Arc::make_mut(&mut restart).step = "UPKEEP".into();
    damage.record(&mut restart);
    assert_eq!(restart.commander_damage[0].2, 2);
    let mut earlier = Arc::new(GameView {
        turn: 2,
        ..Default::default()
    });
    damage.record(&mut earlier);
    assert!(earlier.commander_damage.is_empty());
}

#[test]
fn rollback_approval_names_the_requester_once() {
    let game = Uuid::from_u128(9);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game,
            player: Some(Uuid::from_u128(1)),
        },
        "Commander".into(),
        false,
    );
    panel.receive_request(UserRequest {
        game,
        message_id: 1,
        title: "Request by Ann".into(),
        requester: "Bob".into(),
        message: "Allow rollback to the start of the current turn?".into(),
        buttons: vec![("Accept".into(), Some(PlayerAction::ApproveRollback))],
    });
    let approval = panel.requests.front().unwrap();
    assert_eq!(approval.title, "Rollback request");
    assert_eq!(approval.requester, "Bob");
}

#[test]
fn retry_replaces_the_old_vote_without_covering_the_next_prompt() {
    let game = Uuid::from_u128(9);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game,
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let vote = |message_id, message: &str| UserRequest {
        game,
        message_id,
        title: "Request by Ann".into(),
        requester: "Bob".into(),
        message: message.into(),
        buttons: vec![("Accept".into(), Some(PlayerAction::ApproveRollback))],
    };
    panel.receive_request(vote(10, "Current turn?"));
    panel.receive_request(vote(11, "Previous turn?"));
    panel.request_replied(10);
    assert_eq!(panel.requests.len(), 1);
    assert_eq!(panel.requests[0].message, "Previous turn?");
    panel.update(GameEvent {
        game,
        message_id: 12,
        view: Arc::new(GameView::default()),
        kind: GameUpdate::Prompt(GamePrompt::Select {
            message: "Select attackers".into(),
            combat: None,
            special: None,
        }),
        links: Vec::new(),
    });
    panel.request_replied(11);
    assert!(panel.requests.is_empty());
    assert_eq!(panel.prompt.as_ref().unwrap().id, 12);
}

#[test]
fn an_eliminated_player_keeps_watching_without_a_stale_prompt() {
    let me = Uuid::from_u128(1);
    let game = Uuid::from_u128(9);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game,
            player: Some(me),
        },
        "Commander".into(),
        false,
    );
    let update = |id, turn, left, kind| GameEvent {
        game,
        message_id: id,
        view: Arc::new(GameView {
            turn,
            players: vec![GamePlayer {
                id: me,
                left,
                life: 4,
                ..Default::default()
            }],
            ..Default::default()
        }),
        kind,
        links: Vec::new(),
    };
    let ask = || {
        GameUpdate::Prompt(GamePrompt::Select {
            message: "Pass".into(),
            combat: None,
            special: None,
        })
    };
    panel.update(update(1, 20, false, ask()));
    assert!(panel.waiting_for_you());
    panel.update(update(2, 21, true, GameUpdate::View));
    assert_eq!(panel.eliminated_on, Some(21));
    panel.update(update(3, 20, false, ask()));
    assert_eq!(panel.eliminated_on, None, "rollback restored the player");
    assert!(panel.waiting_for_you());
    panel.update(update(4, 21, true, GameUpdate::View));
    panel.update(update(1, 20, false, ask()));
    assert!(!panel.waiting_for_you());
    assert!(!panel.take_attention());
    assert!(panel.has_live_table());
    panel.update(update(5, 26, true, GameUpdate::End("Game ended".into())));
    panel.receive_result(GameResult {
        game_info: "You lost the game on turn 26.".into(),
        ..test_result(0, 2)
    });
    assert_eq!(
        panel.result.as_ref().unwrap().game_info,
        "You lost on turn 21. The game ended on turn 26."
    );
    assert_eq!(panel.stats.unwrap().turns, 26);
}

#[test]
fn a_watched_game_ends_without_a_match_summary() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::from_u128(1),
            parent_table: None,
            game: Uuid::from_u128(2),
            player: None,
        },
        "Duel".into(),
        false,
    );
    assert!(panel.has_live_table());
    panel.ended = true;
    assert!(panel.finished_tab());
    assert!(!panel.has_live_table());
}

#[test]
fn an_ended_game_closes_its_match_only_when_a_player_has_the_wins() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    assert!(panel.match_over(), "no summary yet: taken as over");
    assert!(panel.has_live_table());
    panel.ended = true;
    assert!(panel.has_live_table(), "the summary has not arrived yet");
    panel.result = Some(test_result(0, 1));
    assert!(!panel.match_over(), "1-0 of best of three: a game follows");
    assert!(panel.has_live_table(), "still sideboarding");
    panel.result = Some(test_result(0, 2));
    assert!(panel.match_over());
    assert!(panel.finished_tab());
    assert!(!panel.has_live_table(), "the prior round is still open");
    // 1-1, the other player quit: XMage names the winner, as seen live on 2026-12-08.
    panel.result = Some(crate::game::GameResult {
        match_info: "You won the match!".into(),
        additional_info: "Rude has quit the match. ".into(),
        ..test_result(1, 1)
    });
    assert!(panel.match_over(), "won because the other player quit");
    assert!(!panel.has_live_table());
}

#[test]
fn a_library_search_stacks_in_columns_of_titles_as_the_stock_dialog() {
    let table = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    // 53 cards: three columns of up to 21, each card's title showing.
    let (width, height) = super::table::card_window_size(table, 53, true, false);
    assert!(width < 3.0 * 150.0 + 40.0 && width > 3.0 * 130.0, "{width}");
    assert!(height < 760.0, "{height}");
    let card = |name: &str| GameCard {
        name: name.into(),
        ..GameCard::default()
    };
    assert!(super::prompt::stacked(&vec![card("Forest"); 10]));
    assert!(!super::prompt::stacked(&vec![card("Forest"); 9]));
    let mut trigger = card("Trigger");
    trigger.ability = true;
    let mut with_trigger = vec![card("Forest"); 12];
    with_trigger.push(trigger);
    assert!(
        !super::prompt::stacked(&with_trigger),
        "triggers keep their Order buttons"
    );
}

#[test]
fn all_attack_is_the_main_button_until_attackers_are_chosen() {
    let select = GamePrompt::Select {
        message: "Select attackers".into(),
        combat: Some(vec![Uuid::from_u128(5)]),
        special: Some("All attack".into()),
    };
    let mut view = GameView {
        step: "DECLARE_ATTACKERS".into(),
        ..GameView::default()
    };
    let prompt = Prompt::new(1, select.clone(), Arc::new(view.clone()));
    assert_eq!(prompt.all_attack(), Some("All attack"));
    assert!(matches!(
        prompt.confirm_key(),
        Some(Answer::Text(Some(ref text))) if text == "special"
    ));
    // Once XMage has declared them, Space confirms the attack.
    view.combat = vec![crate::game::CombatGroup {
        attackers: vec![GameCard {
            id: Uuid::from_u128(5),
            ..GameCard::default()
        }],
        ..crate::game::CombatGroup::default()
    }];
    let prompt = Prompt::new(2, select, Arc::new(view));
    assert_eq!(prompt.all_attack(), None);
    assert!(matches!(prompt.confirm_key(), Some(Answer::Boolean(false))));
}

#[test]
fn a_big_hand_keeps_its_names_readable_and_scrolls() {
    use super::seats::hand_layout;
    let room = egui::vec2(490.0, 100.0);
    // Seven cards sit side by side or overlap a little, ending at the edge.
    let seven = hand_layout(room, 7);
    assert!(seven.content <= room.x + 0.5, "{seven:?}");
    // Thirty overlap but each shows its name strip; forty-five scroll.
    for count in [30, 45] {
        let layout = hand_layout(room, count);
        assert!(
            layout.step >= layout.width * super::seats::HAND_STRIP - 0.01,
            "{count}: {layout:?}"
        );
        assert!(layout.content > room.x, "{count} scroll: {layout:?}");
        let last = layout.step * (count - 1) as f32;
        assert!((last + layout.width - layout.content).abs() < 0.01);
    }
    // One card, and none.
    assert_eq!(hand_layout(room, 1).content, hand_layout(room, 1).width);
    assert!(hand_layout(room, 0).content > 0.0);
}

#[test]
fn glows_and_arrows_settle_still_by_the_end_of_their_time() {
    assert_eq!(liveliness(0.0), 1.0);
    assert_eq!(liveliness(GLOW_SECONDS - SETTLE_SECONDS), 1.0);
    let middle = liveliness(GLOW_SECONDS - SETTLE_SECONDS / 2.0);
    assert!(middle > 0.0 && middle < 1.0, "{middle}");
    assert_eq!(liveliness(GLOW_SECONDS), 0.0);
    // Still from then on, however late the screen is drawn again.
    assert_eq!(liveliness(GLOW_SECONDS + 60.0), 0.0);
    let mut previous = 1.0;
    for step in 0..=100 {
        let now = liveliness(GLOW_SECONDS * step as f32 / 100.0);
        assert!(now <= previous);
        previous = now;
    }
}

#[test]
fn space_and_enter_answer_a_question_of_numbers_once_its_total_fits() {
    let colour = |label: &str| crate::game::Amount {
        label: label.into(),
        min: 0,
        max: 2,
        initial: 0,
    };
    let mana = GamePrompt::MultiAmount {
        range: crate::game::Amount {
            label: String::new(),
            min: 2,
            max: 2,
            initial: 0,
        },
        amounts: ["W", "U", "B", "R", "G"].map(colour).to_vec(),
        title: "Add mana".into(),
        header: String::new(),
        can_cancel: false,
    };
    let mut prompt = Prompt::new(1, mana, Arc::new(GameView::default()));
    assert!(prompt.asks_amount());
    // Nothing yet: the total of 0 is short of 2, so the keys wait.
    assert!(prompt.confirm_key().is_none());
    prompt.amounts[3] = 2;
    assert!(matches!(
        prompt.confirm_key(),
        Some(Answer::Text(Some(ref text))) if text == "0 0 0 2 0"
    ));
    let number = GamePrompt::Amount {
        message: "Choose X".into(),
        range: colour("X"),
    };
    let prompt = Prompt::new(2, number, Arc::new(GameView::default()));
    assert!(matches!(prompt.confirm_key(), Some(Answer::Integer(0))));
}

#[test]
fn shift_and_ctrl_count_from_the_click_even_when_let_go_in_the_same_frame() {
    let shift = egui::Modifiers {
        shift: true,
        ..egui::Modifiers::NONE
    };
    let mut input = egui::InputState::default();
    // Shift down, a click, Shift up: all in one frame, so the keys held now are none.
    input.events = vec![
        egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        },
        egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: shift,
        },
    ];
    input.modifiers = egui::Modifiers::NONE;
    assert!(table::click_modifiers(&input).shift);
    // Without a click, the keys held now, as for Space.
    input.events.clear();
    input.modifiers = shift;
    assert!(table::click_modifiers(&input).shift);
    input.modifiers = egui::Modifiers::NONE;
    assert!(!table::click_modifiers(&input).shift);
}

/// Lays a title row like the game's and the auto-pass row after it in a window `wide` points
/// wide: the title's last button, the auto-pass row as shown, and the width counted for it.
fn title_and_skip_row(wide: f32) -> (egui::Rect, egui::Rect, f32) {
    const LABELS: [&str; 7] = [
        "Next turn",
        "End step",
        "Next turn, skipping the stack",
        "Next main",
        "Your next turn",
        "Stack resolves",
        "End step before your turn",
    ];
    let mut shown = (egui::Rect::NOTHING, egui::Rect::NOTHING, 0.0);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(wide, 700.0),
        )),
        ..Default::default()
    };
    let _ = egui::Context::default().run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("p");
                let _ = ui.button("Phase stops");
                let _ = ui.button("Chat and log");
                let title = ui.button("Rewind").rect;
                let width = buttons_width(ui, LABELS);
                let mut row = egui::Rect::NOTHING;
                right_or_own_line(ui, width, |ui, right_to_left| {
                    let mut labels = LABELS;
                    if right_to_left {
                        labels.reverse();
                    }
                    for label in labels {
                        row = row.union(ui.button(label).rect);
                    }
                });
                shown = (title, row, width);
            });
        });
    });
    shown
}

#[test]
fn the_auto_pass_row_sits_right_and_never_covers_the_title_or_leaves_the_window() {
    // The panel's margin is 8 points each side.
    let (title, row, width) = title_and_skip_row(1600.0);
    assert!(
        (row.width() - width).abs() < 1.0,
        "counted {width}, laid {row:?}"
    );
    assert!(
        (row.top() - title.top()).abs() < 1.0,
        "on the title's line: {row:?}"
    );
    assert!((row.right() - 1592.0).abs() < 1.0, "right-aligned: {row:?}");
    assert!(row.left() > title.right(), "{row:?} covers {title:?}");

    let (title, row, _) = title_and_skip_row(900.0);
    assert!(row.top() > title.bottom(), "on a line of its own: {row:?}");
    assert!(row.height() < 2.0 * title.height(), "one line: {row:?}");
    assert!((row.right() - 892.0).abs() < 1.0, "right-aligned: {row:?}");

    let (title, row, _) = title_and_skip_row(500.0);
    assert!(row.top() > title.bottom(), "below the title: {row:?}");
    assert!(row.height() > 2.0 * title.height(), "wrapped: {row:?}");
    assert!(
        row.left() >= 8.0 && row.right() <= 492.0,
        "inside the window: {row:?}"
    );
}

/// Lays the game's status line in a window `wide` points wide, Auto-pass a menu: where each
/// word on it shows.
fn status_line_words(
    wide: f32,
    watch_status: Option<&str>,
) -> std::collections::HashMap<String, egui::Rect> {
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: watch_status.is_none().then_some(me),
        },
        "Duel".into(),
        false,
    );
    panel.auto_pass_buttons = false;
    panel.status = watch_status.map(str::to_owned);
    let view = GameView {
        turn: 1,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "Alpha".into(),
        priority_player: "Alpha".into(),
        ..GameView::default()
    };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(wide, 700.0),
        )),
        ..Default::default()
    };
    let output = egui::Context::default().run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let mut action = None;
            panel.top_line(ui, &view, false, true, None, &mut action);
        });
    });
    let mut words = std::collections::HashMap::new();
    for clipped in output.shapes {
        if let egui::Shape::Text(text) = clipped.shape {
            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
            words.insert(text.galley.text().to_owned(), rect);
        }
    }
    words
}

#[test]
fn a_spectators_status_fits_beside_the_phases() {
    let status =
        "Precombat Main - Computer - mad 1 is waiting for the other player to resolve an ability";
    let narrow = status_line_words(1120., Some(status));
    let shown = narrow
        .iter()
        .find(|(text, _)| text.starts_with("Pre"))
        .unwrap();
    assert!(shown.0.ends_with('…'), "{shown:?}");
    assert!(shown.1.right() + 9.0 <= 1120. - 8.0, "{shown:?}");
    assert!(status_line_words(2000., Some(status)).contains_key(status));
}

#[test]
fn the_game_actions_keep_their_order_at_the_right_whatever_the_window() {
    const ORDER: [&str; 5] = [
        "Auto-pass",
        "Cancel auto-pass",
        "Hold priority",
        "Full control",
        "Game actions",
    ];
    // A game has 1120 points at the least: the status line takes about 870 of them.
    for (wide, own_line) in [(1600.0, false), (1120.0, true)] {
        let words = status_line_words(wide, None);
        let turn = words["Turn 1"];
        let rects: Vec<egui::Rect> = ORDER.iter().map(|word| words[*word]).collect();
        for rect in &rects {
            assert!(
                rect.left() >= 8.0 && rect.right() <= wide - 8.0,
                "{wide}: {rect:?} leaves the window"
            );
            assert_eq!(rect.top() > turn.bottom(), own_line, "{wide}: {rect:?}");
        }
        // The last button ends at the right edge, past its button's margin.
        assert!(
            rects[4].right() > wide - 8.0 - 12.0,
            "{wide}: right-aligned: {:?}",
            rects[4]
        );
        // One line, left to right in the same order.
        for pair in rects.windows(2) {
            let (before, after) = (pair[0], pair[1]);
            assert!(
                (before.top() - after.top()).abs() < 1.0 && before.right() < after.left(),
                "{wide}: {before:?} before {after:?}"
            );
        }
    }
}

#[test]
fn a_card_named_out_of_view_shows_in_the_printing_this_game_plays() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let card = |id: u128, set: &str, number: &str| GameCard {
        id: Uuid::from_u128(id),
        name: "Blood Moon".into(),
        art_name: "Blood Moon".into(),
        set: set.into(),
        number: number.into(),
        ..GameCard::default()
    };
    // The spell on the stack under its own object, then the permanent under its card's.
    let on_stack = GameView {
        stack: vec![card(7, "WOT", "40")],
        ..GameView::default()
    };
    let mut seat = GamePlayer::default();
    seat.battlefield.push(card(3, "WOT", "40"));
    let resolved = GameView {
        players: vec![seat],
        ..GameView::default()
    };
    let mut seen = SeenCards::default();
    seen.record_view(&on_stack);
    seen.record_view(&resolved);
    let named = |id: Option<u128>, name: &str| {
        named_card(
            (&resolved, None, &[], &seen),
            id.map(Uuid::from_u128),
            name,
            &store,
        )
        .map(|(card, found)| (card.id.as_u128(), card.set, card.number, found))
    };
    let game = |id| Some((id, "WOT".to_owned(), "40".to_owned(), Found::Game));
    assert_eq!(named(Some(3), "Blood Moon"), game(3), "in view");
    assert_eq!(
        named(Some(7), "Blood Moon"),
        game(7),
        "the resolved spell, as last seen"
    );
    // A spell cast before any view showed it: the printing the game plays by name.
    assert_eq!(named(Some(9), "Blood Moon"), game(3), "by name");
    // A card the game hasn't shown is the catalogue's (none in an empty one).
    assert_eq!(named(Some(9), "Shock"), None);
    // As stock's findCards, a card named by a part of its name: a split card's other half.
    store
        .insert_test_printing("fire", "Fire // Ice", "APC", "128", &[])
        .unwrap();
    assert_eq!(
        named(Some(9), "Ice").map(|(_, _, number, found)| (number, found)),
        Some(("128".to_owned(), Found::Catalogue))
    );
    // Face-down cards tell nothing of their printing.
    let mut hidden = card(11, "WOT", "40");
    hidden.name = "Morph".into();
    hidden.face_down = true;
    seen.record([&hidden]);
    assert!(seen.named("Morph").is_none());
}

#[test]
fn a_long_question_in_the_dock_scrolls_to_its_answers() {
    // Seen on macOS, 2026-12-07: in the smallest window, trample damage to assign pushed its
    // Confirm below the dock's fold, and nothing showed there was more. Its bar stays in view.
    let context = egui::Context::default();
    // One frame of the dock's column, a question of 12 lines in 120 points, with the events
    // given: how far it runs below.
    let frame = |question: &str, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 120.0),
            )),
            events,
            ..Default::default()
        };
        let mut below = 0.0;
        let _ = context.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let game = egui::Id::new("game");
                (_, below, _) =
                    table::choice_scroll(ui, game, Some(egui::Id::new(question)), |ui| {
                        for line in 0..12 {
                            ui.label(format!("Line {line}"));
                        }
                    });
            });
        });
        below
    };
    let wheel = || {
        vec![
            egui::Event::PointerMoved(egui::pos2(60.0, 60.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1_000.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let trample = "Assign combat damage";
    frame(trample, Vec::new());
    let first = frame(trample, Vec::new());
    assert!(first > 100.0, "the end is hidden: {first}");
    assert!(
        !crate::theme::hidden_by_scrolling(&context).is_empty(),
        "it scrolls"
    );
    frame(trample, wheel());
    let mut below = first;
    for _ in 0..60 {
        below = frame(trample, Vec::new());
    }
    assert_eq!(below, 0.0, "the wheel reaches the end");
    // The next question starts from its top.
    let x = "Choose X";
    frame(x, Vec::new());
    let below = frame(x, Vec::new());
    assert!(below > 100.0, "from the top: {below}");
    assert_eq!(
        table::hidden_below(100.0, 100.0, 0.0),
        0.0,
        "all of it shows"
    );
}

#[test]
fn ability_entries_say_what_each_face_and_choice_gives() {
    let land = |name: &str, rules: &str| GameCard {
        name: name.into(),
        types: "LAND".into(),
        rules: rules.into(),
        ..GameCard::default()
    };
    let entries = |labels: &[&str]| -> Vec<(Uuid, String)> {
        labels
            .iter()
            .enumerate()
            .map(|(index, label)| (Uuid::from_u128(index as u128 + 1), (*label).to_owned()))
            .collect()
    };
    // A Pathway in hand: XMage names each face to play, not the colour it gives.
    let pathway = GameCard {
        other_face: Some(Box::new(land("Boulderloft Pathway", "{T}: Add {W}."))),
        ..land("Branchloft Pathway", "{T}: Add {G}.")
    };
    assert_eq!(
        ability_labels(
            Some(&pathway),
            &entries(&["1. Play Boulderloft Pathway", "2. Play Branchloft Pathway"])
        ),
        [
            "1. Play Boulderloft Pathway — {T}: Add {W}.",
            "2. Play Branchloft Pathway — {T}: Add {G}.",
        ]
    );
    // A modal double-faced spell and land, as XMage 1.4.63 named them (seen on archvillain on
    // 2026-12-08): the spell's cost after its name, the land's rules.
    let awakening = GameCard {
        mana: "{2} {R}".into(),
        rules: "Put any number of cards from your hand on the bottom of your library, then \
                draw that many cards plus one."
            .into(),
        other_face: Some(Box::new(land(
            "Valakut Stoneforge",
            "Valakut Stoneforge enters tapped.\n{T}: Add {R}.",
        ))),
        ..land("Valakut Awakening", "")
    };
    assert_eq!(
        ability_labels(
            Some(&awakening),
            &entries(&[
                "1. Cast Valakut Awakening: Put any number of cards from your hand on the \
                 bottom of your library, then draw that many cards plus one.",
                "2. Play Valakut Stoneforge",
            ])
        ),
        [
            "1. Cast Valakut Awakening {2}{R}: Put any number of cards from your hand on the \
             bottom of your library, then draw that many cards plus one.",
            "2. Play Valakut Stoneforge — Valakut Stoneforge enters tapped. {T}: Add {R}.",
        ]
    );
    // A spell named alone gets its cost too; one with a cost already keeps its words.
    assert_eq!(
        ability_labels(Some(&awakening), &entries(&["Cast Valakut Awakening"])),
        ["Cast Valakut Awakening {2}{R}"]
    );
    assert_eq!(
        ability_labels(
            Some(&awakening),
            &entries(&["Cast Valakut Awakening {2}{R}"])
        ),
        ["Cast Valakut Awakening {2}{R}"]
    );
    // Cavern of Souls with Elf chosen, and a Thriving land with red.
    let cavern = GameCard {
        notes: vec!["Chosen type: Elf".into()],
        ..land("Cavern of Souls", "")
    };
    assert_eq!(
        ability_labels(
            Some(&cavern),
            &entries(&[
                "1. {T}: Add {C}.",
                "2. {T}: Add one mana of any color. Spend this mana only to cast a creature \
                 spell of the chosen type, and that spell can't be countered."
            ])
        ),
        [
            "1. {T}: Add {C}.",
            "2. {T}: Add one mana of any color. Spend this mana only to cast a creature spell \
             of the chosen type (Elf), and that spell can't be countered.",
        ]
    );
    let thriving = GameCard {
        notes: vec!["Chosen color: Red".into()],
        ..land("Thriving Grove", "")
    };
    assert_eq!(
        ability_labels(
            Some(&thriving),
            &entries(&[
                "1. {T}: Add {G}.",
                "2. {T}: Add one mana of the chosen color."
            ])
        ),
        [
            "1. {T}: Add {G}.",
            "2. {T}: Add one mana of the chosen color (Red).",
        ]
    );
    // No card known: the entries as XMage wrote them.
    assert_eq!(
        ability_labels(None, &entries(&["1. Play Boulderloft Pathway"])),
        ["1. Play Boulderloft Pathway"]
    );
}

#[test]
fn alt_one_held_uses_first_mana_abilities_until_let_go() {
    use super::table::first_ability_hold;
    // Pressed with the mode off: on, and off again when let go.
    assert_eq!(
        first_ability_hold(None, (true, true, true), false),
        Some((Some(false), Some(PlayerAction::FirstManaAbility(true))))
    );
    assert_eq!(
        first_ability_hold(Some(false), (false, true, true), true),
        Some((Some(false), None)),
        "held: nothing more, and no other key is read"
    );
    assert_eq!(
        first_ability_hold(Some(false), (false, false, true), true),
        Some((None, Some(PlayerAction::FirstManaAbility(false))))
    );
    // Already on from the menu: it stays on through the hold and after.
    assert_eq!(
        first_ability_hold(None, (true, true, true), true),
        Some((Some(true), None))
    );
    assert_eq!(
        first_ability_hold(Some(true), (false, false, true), true),
        Some((None, None))
    );
    // Let go in a frame that already sends something: it waits for the next.
    assert_eq!(
        first_ability_hold(Some(false), (false, false, false), true),
        Some((Some(false), None))
    );
    // Not pressed: the other keys are read.
    assert_eq!(first_ability_hold(None, (false, false, true), false), None);
}

#[test]
fn the_ability_menus_wheel_and_arrows_move_its_lit_entry_and_stop_at_the_ends() {
    use super::widgets::step_lit;
    assert_eq!(step_lit(None, 1, 3), 0, "down lights the first");
    assert_eq!(step_lit(None, -1, 3), 2, "up lights the last");
    assert_eq!(step_lit(Some(1), 1, 3), 2);
    assert_eq!(step_lit(Some(2), 1, 3), 2, "stops at the end");
    assert_eq!(step_lit(Some(0), -1, 3), 0, "stops at the top");
}

#[test]
fn amount_prompts_name_the_colours_and_say_their_limits() {
    use super::widgets::{amount_limits, colour_amount_label};
    assert_eq!(colour_amount_label("W"), "{W} White");
    assert_eq!(colour_amount_label("G"), "{G} Green");
    assert_eq!(colour_amount_label("Damage to Bob"), "Damage to Bob");
    let amount = |min, max| crate::game::Amount {
        label: String::new(),
        min,
        max,
        initial: 0,
    };
    assert_eq!(amount_limits(&amount(0, 5)), "from 0 to 5");
    assert_eq!(amount_limits(&amount(1, i32::MAX)), "from 1 to any");
}

#[test]
fn ctrl_click_on_done_sends_zero_which_a_select_prompt_takes() {
    let select = GamePrompt::Select {
        message: "Play spells and abilities".into(),
        special: None,
        combat: None,
    };
    let view = GameView::default();
    assert!(select.accepts(&Answer::Integer(0), &view, Uuid::nil()));
    assert!(!select.accepts(&Answer::Integer(1), &view, Uuid::nil()));
}

#[test]
fn a_trigger_picker_takes_no_object_after_always_last_and_no_other_prompt_does() {
    let trigger = |ability| GameCard {
        id: Uuid::from_u128(7),
        name: "Soul Warden".into(),
        ability,
        ..GameCard::default()
    };
    let picker = |ability| GamePrompt::Target {
        message: "Pick triggered ability (goes to the stack first)".into(),
        targets: vec![Uuid::from_u128(7)],
        chosen: vec![],
        cards: vec![trigger(ability)],
        required: true,
    };
    let view = GameView::default();
    // Stock `GamePanel` sends `sendPlayerUUID(null)` after "always last"; seen refused live
    // on 2026-12-08 before this was allowed.
    assert!(picker(true).accepts(&Answer::Refresh, &view, Uuid::nil()));
    assert!(!picker(false).accepts(&Answer::Refresh, &view, Uuid::nil()));
    let select = GamePrompt::Select {
        message: "Play spells and abilities".into(),
        special: None,
        combat: None,
    };
    assert!(!select.accepts(&Answer::Refresh, &view, Uuid::nil()));
}

#[test]
fn ctrl_click_holds_priority_once_whatever_it_answers() {
    use super::table::click_holds_priority;
    // As the stock GamePanel: every Ctrl+press holds, a card, Yes while casting or Pass.
    assert!(click_holds_priority(false, true));
    assert!(!click_holds_priority(true, true), "already holding");
    assert!(!click_holds_priority(false, false), "no Ctrl");
}

#[test]
fn taking_and_losing_control_of_another_players_turn_is_told_once_each() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let view = |controls: bool| {
        Arc::new(GameView {
            controls_other_turn: controls,
            ..GameView::default()
        })
    };
    for (message_id, controls) in [(1, false), (2, true), (3, true), (4, false)] {
        panel.update(GameEvent {
            game: Uuid::from_u128(9),
            message_id,
            view: view(controls),
            kind: GameUpdate::View,
            links: Vec::new(),
        });
    }
    let told: Vec<&str> = panel.messages.iter().map(String::as_str).collect();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].starts_with("You control another player's turn"));
    assert!(told[1].starts_with("You no longer control"));
}

#[test]
fn cards_to_choose_from_show_by_name_whatever_their_number() {
    use super::prompt::by_name;
    let card = |id: u128, name: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        ..GameCard::default()
    };
    let cards = vec![
        card(1, "Shock"),
        card(2, "Counterspell"),
        card(3, "Shock"),
        card(4, "Brainstorm"),
    ];
    let order: Vec<(u128, &str)> = by_name(&cards)
        .into_iter()
        .map(|card| (card.id.as_u128(), card.name.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            (4, "Brainstorm"),
            (2, "Counterspell"),
            (1, "Shock"),
            (3, "Shock")
        ]
    );
}

#[test]
fn ctrl_enter_and_ctrl_space_are_the_keys_to_hold_priority() {
    use super::table::hold_priority_key;
    let key = |key, modifiers, repeat| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers,
    };
    let command = egui::Modifiers::COMMAND;
    assert!(hold_priority_key(&[key(egui::Key::Enter, command, false)]));
    assert!(hold_priority_key(&[key(egui::Key::Space, command, false)]));
    assert!(hold_priority_key(&[key(
        egui::Key::Space,
        command | egui::Modifiers::SHIFT,
        false
    )]));
    assert!(!hold_priority_key(&[key(
        egui::Key::Enter,
        egui::Modifiers::NONE,
        false
    )]));
    assert!(
        !hold_priority_key(&[key(egui::Key::Space, command, true)]),
        "not on repeat"
    );
    assert!(!hold_priority_key(&[key(egui::Key::F2, command, false)]));
}

#[test]
fn requests_wait_in_turn_and_none_replaces_another() {
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let request = |message_id: i64, title: &str| UserRequest {
        game: Uuid::from_u128(9),
        message_id,
        title: title.into(),
        requester: "test1".into(),
        message: String::new(),
        buttons: Vec::new(),
    };
    panel.receive_request(request(1, "See hand"));
    panel.receive_request(request(2, "Rollback"));
    panel.receive_request(request(1, "See hand again"));
    let titles = |panel: &MatchPanel| -> Vec<String> {
        panel.requests.iter().map(|r| r.title.clone()).collect()
    };
    assert_eq!(titles(&panel), ["See hand again", "Rollback"]);
    panel.request_replied(1);
    assert_eq!(titles(&panel), ["Rollback"]);
    panel.request_replied(2);
    assert!(panel.requests.is_empty());
}

#[test]
fn a_game_error_is_reported_as_stocks_error_dialog() {
    let link = super::dialogs::bug_report_link("SERVER - game error", "a b\nä&");
    assert_eq!(
        link,
        "https://github.com/magefree/mage/issues/new?labels=bug\
         &title=SERVER+-+game+error&body=a+b%0A%C3%A4%26"
    );
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: None,
        },
        "Duel".into(),
        false,
    );
    for id in 0..25 {
        panel.receive_chat(ChatEvent {
            room: Uuid::nil(),
            message_id: id,
            kind: "GAME".into(),
            sender: String::new(),
            message: format!("line {id}"),
            time: (id == 24).then(|| "14:05".to_owned()),
            turn: (id == 24).then(|| "T2.M1".to_owned()),
            colour: None,
            sound: None,
        });
    }
    panel.receive_error("Boom".into());
    let report = panel.error.clone().unwrap();
    assert!(report.starts_with("Error type: SERVER - game error\n\nClient version: xmage-rust "));
    assert!(
        report.contains("\nSystem: ") && report.contains("\nTime: 20"),
        "{report}"
    );
    assert!(
        report.contains("\n\nBoom\nLast game logs:\nline 5\n"),
        "{report}"
    );
    assert!(
        report.ends_with("\nline 23\n14:05, T2.M1: line 24"),
        "{report}"
    );
    assert!(
        !report.ends_with('\n') && !report.contains("line 4\n"),
        "{report}"
    );
}

/// A view while you (player 1) declare attackers or blockers: your creatures 5 and 6 on the
/// battlefield, the computer's 7, and `attackers` and `blockers` in combat.
fn combat_view(step: &str, attackers: &[u128], blockers: &[u128]) -> GameView {
    let card = |id: u128| GameCard {
        id: Uuid::from_u128(id),
        ..GameCard::default()
    };
    let seat = |id: u128, cards: &[u128]| crate::game::GamePlayer {
        id: Uuid::from_u128(id),
        battlefield: cards.iter().copied().map(card).collect(),
        ..crate::game::GamePlayer::default()
    };
    GameView {
        step: step.into(),
        players: vec![seat(1, &[5, 6]), seat(2, &[7])],
        combat: vec![crate::game::CombatGroup {
            attackers: attackers.iter().copied().map(card).collect(),
            blockers: blockers.iter().copied().map(card).collect(),
            ..crate::game::CombatGroup::default()
        }],
        ..GameView::default()
    }
}

fn select_combat(message: &str) -> GamePrompt {
    GamePrompt::Select {
        message: message.into(),
        // XMage offers only what isn't in combat yet: an attacker is tapped.
        combat: Some(vec![Uuid::from_u128(6)]),
        special: Some("All attack".into()),
    }
}

#[test]
fn only_defending_priority_before_blocks_prompts_for_activation() {
    let me = Uuid::from_u128(1);
    let priority = GamePrompt::Select {
        message: "Play instants and activated abilities".into(),
        combat: None,
        special: None,
    };
    for (step, active, kind, expected) in [
        ("BEGIN_COMBAT", false, priority.clone(), true),
        ("DECLARE_ATTACKERS", false, priority.clone(), true),
        ("DECLARE_ATTACKERS", true, priority.clone(), false),
        ("DECLARE_BLOCKERS", false, priority.clone(), false),
        ("PRECOMBAT_MAIN", false, priority, false),
        (
            "DECLARE_BLOCKERS",
            false,
            select_combat("Select blockers"),
            false,
        ),
        (
            "DECLARE_ATTACKERS",
            false,
            GamePrompt::Mana {
                message: "Pay".into(),
                confirm: false,
            },
            false,
        ),
    ] {
        let mut view = combat_view(step, &[], &[]);
        view.players[0].active = active;
        let prompt = Prompt::new(1, kind, Arc::new(view));
        assert_eq!(
            prompt.before_blocks(me).is_some(),
            expected,
            "{step}, active {active}"
        );
    }
}

#[test]
fn smart_stops_preserve_undo_before_blocks() {
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    panel.smart_stops = true;
    let priority = GamePrompt::Select {
        message: "Play instants and activated abilities".into(),
        combat: None,
        special: None,
    };
    let mut view = combat_view("DECLARE_ATTACKERS", &[7], &[]);
    view.players[0].undo_available = true;
    panel.prompt = Some(Prompt::new(1, priority.clone(), Arc::new(view.clone())));
    assert!(panel.can_undo(&view, view.players.first()));
    assert_eq!(panel.smart_pass(), None, "keep priority for Undo");
    panel.action_queued(crate::game::PlayerAction::Undo);
    assert!(!panel.can_undo(&view, view.players.first()));
    assert_eq!(panel.smart_pass(), None, "wait to check the result");
    view.stack.push(GameCard::default());
    panel.prompt = Some(Prompt::new(2, priority.clone(), Arc::new(view.clone())));
    assert!(
        !panel.can_undo(&view, view.players.first()),
        "nonempty stack"
    );
    view.stack.clear();
    view.players[0].undo_available = false;
    panel.prompt = Some(Prompt::new(3, priority, Arc::new(view)));
    assert_eq!(panel.smart_pass(), Some(3), "nothing to undo");
}

/// Pressing F6 in your main phase left "Pass" in the dock while the other player held priority
/// in the same step, as XMage answers a skip with no word on the question it closes.
#[test]
fn a_question_of_priority_ends_when_the_other_player_gets_it() {
    let me = Uuid::from_u128(1);
    let start = StartedGame {
        table: Uuid::nil(),
        parent_table: None,
        game: Uuid::from_u128(9),
        player: Some(me),
    };
    let seen = |id: i64, holder: usize, kind: GameUpdate| {
        let mut view = combat_view("PRECOMBAT_MAIN", &[], &[]);
        view.player = Some(me);
        view.players[holder].priority = true;
        GameEvent {
            message_id: id,
            game: start.game,
            view: Arc::new(view),
            kind,
            links: Vec::new(),
        }
    };
    let priority = || {
        GameUpdate::Prompt(GamePrompt::Select {
            message: "Play spells and abilities".into(),
            combat: None,
            special: None,
        })
    };
    let mut panel = MatchPanel::new(start, "Duel".into(), false);
    panel.update(seen(1, 0, priority()));
    panel.update(seen(2, 0, GameUpdate::View));
    assert!(panel.prompt.is_some(), "still yours, as after Undo");
    panel.update(seen(3, 1, GameUpdate::View));
    assert!(panel.prompt.is_none(), "theirs now");
    panel.update(seen(4, 0, priority()));
    assert!(panel.prompt.is_some(), "yours again");
}

/// One frame of the whole game screen, with a key pressed: what it does.
fn key_frame(
    context: &egui::Context,
    panel: &mut MatchPanel,
    keymap: &Keymap,
    pictures: (&Store, &mut CardImages),
    key: Option<(egui::Key, egui::Modifiers)>,
) -> Option<MatchAction> {
    let modifiers = key.map_or(egui::Modifiers::NONE, |(_, modifiers)| modifiers);
    // Pressed and let go: egui takes a second press of a held key for a repeat.
    let events = key
        .iter()
        .flat_map(|key| [(key.0, true), (key.0, false)])
        .map(|(key, pressed)| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .collect();
    events_frame(context, panel, keymap, pictures, (modifiers, events)).0
}

/// One frame of the whole game screen with these events: what it does, and what it draws.
fn events_frame(
    context: &egui::Context,
    panel: &mut MatchPanel,
    keymap: &Keymap,
    (store, images): (&Store, &mut CardImages),
    (modifiers, events): (egui::Modifiers, Vec<egui::Event>),
) -> (Option<MatchAction>, egui::FullOutput) {
    let input = egui::RawInput {
        modifiers,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1120.0, 790.0),
        )),
        events,
        ..Default::default()
    };
    let mut action = None;
    let output = context.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let session = MatchSession {
                busy: false,
                preferences: GamePreferences::default(),
                full_control: false,
                keymap,
                auto_tap: false,
                smart_stops: false,
                turn_recap: false,
                auto_pass_buttons: false,
                ignored: Vec::new(),
                test_mode: false,
            };
            // egui can lay a frame out twice; only the first pass has the key.
            let done = panel.show(ui, session, store, images);
            action = done.or(action.take());
        });
    });
    (action, output)
}

#[test]
fn a_key_for_the_chat_or_a_menu_is_not_the_games_too() -> anyhow::Result<()> {
    // Enter in the chat also answered the Choose window, and Escape there cancelled the
    // ability window and ended Rewind, as Escape in the Emotes menu did
    // (seen on archvillain, 2026-12-28).
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let context = egui::Context::default();
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    panel.chat_enabled = true;
    let keymap = Keymap::default();
    let views =
        ["UPKEEP", "DRAW", "PRECOMBAT_MAIN"].map(|step| Arc::new(combat_view(step, &[], &[])));
    for view in &views {
        panel.recording.record_view(view);
    }
    assert_eq!(panel.recording.steps.len(), 3);
    panel.view = Some(views[2].clone());
    let mut frame = |panel: &mut MatchPanel, key: Option<egui::Key>| {
        let key = key.map(|key| (key, egui::Modifiers::NONE));
        key_frame(&context, panel, &keymap, (&store, &mut images), key)
    };
    let item = |key: &str| ChoiceItem {
        key: key.into(),
        label: key.into(),
        hint: None,
    };
    let choice = GamePrompt::Choice(Choice {
        message: "Choose a creature type".into(),
        items: vec![item("Druid"), item("Elf")],
        search: true,
        ..Choice::default()
    });
    let abilities = GamePrompt::Ability {
        message: "Choose spell or ability to play".into(),
        choices: vec![(Uuid::from_u128(20), "1. Draw a card".into())],
        object: None,
    };
    let chat = egui::Id::new(CHAT_INPUT);
    let menu = egui::Id::new("a menu");
    let mut id = 0;
    for kind in [choice, abilities] {
        for key in [egui::Key::Enter, egui::Key::Escape] {
            id += 1;
            panel.prompt = None;
            frame(&mut panel, None);
            assert!(frame(&mut panel, Some(egui::Key::F12)).is_none());
            frame(&mut panel, None);
            assert!(
                context.memory(|memory| memory.has_focus(chat)),
                "in the chat"
            );
            panel.prompt = Some(Prompt::new(id, kind.clone(), views[2].clone()));
            frame(&mut panel, None);
            assert!(
                frame(&mut panel, Some(key)).is_none(),
                "{key:?} in the chat"
            );
            frame(&mut panel, None);
            assert!(
                !context.memory(|memory| memory.has_focus(chat)),
                "out of it"
            );
            egui::Popup::open_id(&context, menu);
            assert!(frame(&mut panel, Some(key)).is_none(), "{key:?} in a menu");
            frame(&mut panel, None);
        }
        // The next Escape is the window's.
        let action = frame(&mut panel, Some(egui::Key::Escape));
        assert!(matches!(action, Some(MatchAction::Answer { .. })));
    }
    panel.prompt = None;
    // Looking back: the arrows step, but not from the chat or a menu, and Escape leaves those
    // first.
    panel.rewind = Some(1);
    frame(&mut panel, None);
    frame(&mut panel, Some(egui::Key::ArrowLeft));
    assert_eq!(panel.rewind, Some(0));
    frame(&mut panel, Some(egui::Key::ArrowRight));
    assert_eq!(panel.rewind, Some(1));
    for key in [
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::Escape,
    ] {
        frame(&mut panel, Some(egui::Key::F12));
        frame(&mut panel, None);
        assert!(
            context.memory(|memory| memory.has_focus(chat)),
            "in the chat"
        );
        frame(&mut panel, Some(key));
        assert_eq!(panel.rewind, Some(1), "{key:?} in the chat");
        if key != egui::Key::Escape {
            frame(&mut panel, Some(egui::Key::F12));
        }
        frame(&mut panel, None);
        egui::Popup::open_id(&context, menu);
        frame(&mut panel, Some(key));
        assert_eq!(panel.rewind, Some(1), "{key:?} in a menu");
        frame(&mut panel, None);
        panel.shortcuts_open = true;
        frame(&mut panel, None);
        frame(&mut panel, Some(key));
        assert_eq!(panel.rewind, Some(1), "{key:?} in a dialog");
        panel.shortcuts_open = false;
        frame(&mut panel, None);
        frame(&mut panel, None);
    }
    frame(&mut panel, Some(egui::Key::Escape));
    assert_eq!(panel.rewind, None);
    Ok(())
}

#[test]
fn the_emotes_menu_and_a_covered_ability_menu_keep_to_themselves() -> anyhow::Result<()> {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let context = egui::Context::default();
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        true,
    );
    let keymap = Keymap::default();
    let views =
        ["UPKEEP", "DRAW", "PRECOMBAT_MAIN"].map(|step| Arc::new(combat_view(step, &[], &[])));
    for view in &views {
        panel.recording.record_view(view);
    }
    panel.view = Some(views[2].clone());
    panel.rewind = Some(1);
    let mut frame = |panel: &mut MatchPanel, events| {
        let pictures = (&store, &mut images);
        events_frame(
            &context,
            panel,
            &keymap,
            pictures,
            (Modifiers::NONE, events),
        )
        .1
    };
    let press = |key| {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
            .to_vec()
    };
    frame(&mut panel, Vec::new());
    // The real menu, opened by a click on its button.
    let drawn = frame(&mut panel, Vec::new());
    let button = drawn
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Emotes" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("the Emotes button");
    frame(&mut panel, vec![egui::Event::PointerMoved(button)]);
    for pressed in [true, false] {
        let click = egui::Event::PointerButton {
            pos: button,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut panel, vec![click]);
    }
    frame(&mut panel, Vec::new());
    assert!(egui::Popup::is_any_open(&context));
    frame(&mut panel, press(Key::ArrowLeft));
    assert_eq!(panel.rewind, Some(1));
    frame(&mut panel, press(Key::Escape));
    assert_eq!(panel.rewind, Some(1), "Escape closes only the menu");
    frame(&mut panel, Vec::new());
    assert!(!egui::Popup::is_any_open(&context));
    frame(&mut panel, press(Key::Escape));
    assert_eq!(panel.rewind, None);

    // The wheel lights the ability menu's entries, but not beneath a dialog.
    let abilities = GamePrompt::Ability {
        message: "Choose spell or ability to play".into(),
        choices: vec![
            (Uuid::from_u128(20), "1. Draw a card".into()),
            (Uuid::from_u128(21), "2. Gain 1 life".into()),
        ],
        object: None,
    };
    panel.prompt = Some(Prompt::new(1, abilities, views[2].clone()));
    frame(&mut panel, Vec::new());
    frame(&mut panel, Vec::new());
    let menu = egui::Id::new(("ability-menu", 1_i64));
    let over = context
        .memory(|memory| memory.area_rect(menu))
        .expect("the ability menu")
        .center();
    let wheel = || {
        vec![
            egui::Event::PointerMoved(over),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -40.0),
                modifiers: Modifiers::NONE,
            },
        ]
    };
    frame(&mut panel, wheel());
    assert_eq!(panel.ability_highlight, Some((1, 0)));
    panel.shortcuts_open = true;
    frame(&mut panel, Vec::new());
    frame(&mut panel, wheel());
    assert_eq!(panel.ability_highlight, Some((1, 0)), "beneath the keys");
    Ok(())
}

#[test]
fn no_game_key_acts_beneath_any_dialog() -> anyhow::Result<()> {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let context = egui::Context::default();
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let mut view = combat_view("PRECOMBAT_MAIN", &[], &[]);
    view.players[0].undo_available = true;
    let view = Arc::new(view);
    panel.view = Some(view.clone());
    let keymap = Keymap::default();
    let mut frame = |panel: &mut MatchPanel, key| {
        key_frame(&context, panel, &keymap, (&store, &mut images), key)
    };
    let keys = [
        (Key::Space, Modifiers::NONE),
        (Key::F2, Modifiers::NONE),
        (Key::F3, Modifiers::NONE),
        (Key::F4, Modifiers::NONE),
        (Key::Enter, Modifiers::NONE),
        (Key::F5, Modifiers::NONE),
        (Key::F6, Modifiers::NONE),
        (Key::Enter, Modifiers::SHIFT),
        (Key::F7, Modifiers::NONE),
        (Key::F9, Modifiers::NONE),
        (Key::F10, Modifiers::NONE),
        (Key::F11, Modifiers::NONE),
        (Key::Z, Modifiers::NONE),
        (Key::Enter, Modifiers::COMMAND | Modifiers::CTRL),
        (Key::Space, Modifiers::COMMAND | Modifiers::CTRL),
        (Key::Num1, Modifiers::ALT),
    ];
    for cover in [
        "nothing",
        "message",
        "error",
        "shortcuts",
        "stops",
        "concede",
    ] {
        match cover {
            "message" => panel.messages.push_back("You control them.".into()),
            "error" => panel.error = Some("It failed.".into()),
            "shortcuts" => panel.shortcuts_open = true,
            "stops" => panel.settings = Some(GamePreferences::default()),
            "concede" => panel.confirmation = Some(crate::game::PlayerAction::Concede),
            _ => {}
        }
        for key in keys {
            let kind = GamePrompt::Select {
                message: "Play spells and abilities".into(),
                combat: None,
                special: None,
            };
            panel.prompt = Some(Prompt::new(1, kind, view.clone()));
            panel.first_ability_held = None;
            frame(&mut panel, None);
            assert_eq!(crate::theme::modal_open(&context), cover != "nothing");
            let action = frame(&mut panel, Some(key));
            assert_eq!(action.is_some(), cover == "nothing", "{key:?}, {cover}");
        }
        // The chat's key does nothing there either.
        let chat = egui::Id::new(CHAT_INPUT);
        panel.chat_enabled = true;
        frame(&mut panel, Some((Key::F12, Modifiers::NONE)));
        frame(&mut panel, None);
        let typing = context.memory(|memory| memory.has_focus(chat));
        assert_eq!(typing, cover == "nothing", "F12, {cover}");
        context.memory_mut(|memory| memory.surrender_focus(chat));
        frame(&mut panel, None);
        // F1 opens the keys over the table only, and closes them only when they are on top.
        let f1 = Some((Key::F1, Modifiers::NONE));
        assert!(frame(&mut panel, f1).is_none());
        assert_eq!(panel.shortcuts_open, cover == "nothing", "F1, {cover}");
        panel.shortcuts_open = false;
        panel.error = None;
        panel.messages.clear();
        panel.settings = None;
        panel.confirmation = None;
        frame(&mut panel, None);
        frame(&mut panel, None);
    }
    // A message that comes over the open list of keys.
    panel.shortcuts_open = true;
    frame(&mut panel, None);
    panel.messages.push_back("You control them.".into());
    frame(&mut panel, None);
    frame(&mut panel, None);
    frame(&mut panel, Some((Key::F1, Modifiers::NONE)));
    assert!(panel.shortcuts_open, "F1 beneath a message");
    Ok(())
}

#[test]
fn game_keys_wait_while_a_dialog_covers_the_table() -> anyhow::Result<()> {
    // Space passed priority beneath a game message (seen on archvillain, 2026-12-28).
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let context = egui::Context::default();
    let me = Uuid::from_u128(1);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player: Some(me),
        },
        "Duel".into(),
        false,
    );
    let view = Arc::new(combat_view("PRECOMBAT_MAIN", &[], &[]));
    panel.view = Some(view.clone());
    let keymap = Keymap::default();
    let mut frame = |panel: &mut MatchPanel, key: Option<egui::Key>| {
        let key = key.map(|key| (key, egui::Modifiers::NONE));
        key_frame(&context, panel, &keymap, (&store, &mut images), key)
    };
    let priority = GamePrompt::Select {
        message: "Play instants and activated abilities".into(),
        combat: None,
        special: None,
    };
    let abilities = GamePrompt::Ability {
        message: "Choose spell or ability to play".into(),
        choices: vec![(Uuid::from_u128(20), "1. Draw a card".into())],
        object: None,
    };
    let answers = [(priority, egui::Key::Space), (abilities, egui::Key::Num1)];
    for (kind, key) in answers {
        panel.prompt = Some(Prompt::new(1, kind, view.clone()));
        frame(&mut panel, None);
        for cover in ["message", "error", "shortcuts"] {
            match cover {
                "message" => panel
                    .messages
                    .push_back("You control another player's turn.".into()),
                "error" => panel.error = Some("It failed.".into()),
                _ => panel.shortcuts_open = true,
            }
            frame(&mut panel, None);
            assert!(crate::theme::modal_open(&context), "{cover} is open");
            for key in [key, egui::Key::F9] {
                let action = frame(&mut panel, Some(key));
                assert!(action.is_none(), "{key:?} under {cover}");
            }
            // Escape, or F1 for the keys, closes only the dialog.
            let close = if cover == "shortcuts" {
                egui::Key::F1
            } else {
                egui::Key::Escape
            };
            assert!(frame(&mut panel, Some(close)).is_none(), "{cover}");
            frame(&mut panel, None);
            assert!(!crate::theme::modal_open(&context), "{cover} is closed");
        }
        let action = frame(&mut panel, Some(key));
        assert!(
            matches!(action, Some(MatchAction::Answer { message_id: 1, .. })),
            "{key:?} answers again"
        );
    }
    Ok(())
}

#[test]
fn a_creature_of_yours_in_combat_can_be_clicked_out_of_it_again() {
    // Owner 2026-12-13: "I should be able to select creatures to attack, then cancel or
    // unselect said creature/creatures", as MTG Arena does.
    let me = Uuid::from_u128(1);
    let attackers = select_combat("Select attackers");
    let view = combat_view("DECLARE_ATTACKERS", &[5], &[]);
    assert_eq!(attackers.taken_back(&view, me), vec![Uuid::from_u128(5)]);
    assert!(attackers.accepts(&Answer::Choose(Uuid::from_u128(5)), &view, me));
    assert!(attackers.accepts(&Answer::Choose(Uuid::from_u128(6)), &view, me));
    assert!(!attackers.accepts(&Answer::Choose(Uuid::from_u128(7)), &view, me));
    // One attacking untapped (vigilance) is taken back the same way: XMage offers none in
    // combat, so a click on it removes it (seen live on XMage 1.4.63-V2, 2026-12-13).
    let both = combat_view("DECLARE_ATTACKERS", &[5, 6], &[]);
    let none_offered = GamePrompt::Select {
        message: "Select attackers".into(),
        combat: Some(Vec::new()),
        special: None,
    };
    let both_back = vec![Uuid::from_u128(5), Uuid::from_u128(6)];
    assert_eq!(none_offered.taken_back(&both, me), both_back);
    assert!(none_offered.accepts(&Answer::Choose(Uuid::from_u128(6)), &both, me));
    // XMage takes nothing out of combat while a spell or ability waits on the stack.
    let mut busy = view.clone();
    busy.stack.push(GameCard::default());
    assert!(attackers.taken_back(&busy, me).is_empty());
    assert!(!attackers.accepts(&Answer::Choose(Uuid::from_u128(5)), &busy, me));
    // Blocks the same: yours blocking, not the attacker you block.
    let blockers = select_combat("Select blockers");
    let view = combat_view("DECLARE_BLOCKERS", &[7], &[5]);
    assert_eq!(blockers.taken_back(&view, me), vec![Uuid::from_u128(5)]);
    assert!(!blockers.accepts(&Answer::Choose(Uuid::from_u128(7)), &view, me));
    // Another question takes nothing back.
    let pass = GamePrompt::Select {
        message: "Play spells and abilities".into(),
        combat: None,
        special: None,
    };
    assert!(pass.taken_back(&view, me).is_empty());
}

#[test]
fn cancel_attack_takes_back_each_attacker_then_stops() {
    let game = Uuid::from_u128(9);
    let mut panel = MatchPanel::new(
        StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game,
            player: Some(Uuid::from_u128(1)),
        },
        "Duel".into(),
        false,
    );
    let ask = |panel: &mut MatchPanel, message_id: i64, attackers: &[u128]| {
        panel.update(GameEvent {
            game,
            message_id,
            view: Arc::new(combat_view("DECLARE_ATTACKERS", attackers, &[])),
            // Every attacker tapped, so XMage offers none of them.
            kind: GameUpdate::Prompt(GamePrompt::Select {
                message: "Select attackers".into(),
                combat: Some(Vec::new()),
                special: None,
            }),
            links: Vec::new(),
        });
    };
    // Both attack; Cancel attack sends 5 back and starts the rest.
    ask(&mut panel, 7, &[5, 6]);
    panel.cancelling_attack = Some(vec![Uuid::from_u128(5)]);
    ask(&mut panel, 8, &[6]);
    assert_eq!(panel.cancel_next, Some((8, Uuid::from_u128(6))));
    ask(&mut panel, 9, &[]);
    assert_eq!(panel.cancel_next, None);
    assert_eq!(panel.cancelling_attack, None, "all taken back");
    // A creature that must attack, which XMage keeps, is tried once: then it stops.
    ask(&mut panel, 10, &[5, 6]);
    panel.cancelling_attack = Some(vec![Uuid::from_u128(5)]);
    ask(&mut panel, 11, &[5, 6]);
    assert_eq!(panel.cancel_next, Some((11, Uuid::from_u128(6))));
    ask(&mut panel, 12, &[5]);
    assert_eq!(panel.cancel_next, None);
    assert_eq!(panel.cancelling_attack, None, "kept by XMage");
    // Cancel attack then offers to take back none but it, so it isn't offered (review,
    // 2026-12-13: it had stayed, doing nothing); with another attacker it starts from that.
    assert_eq!(panel.kept_attacking, vec![Uuid::from_u128(5)]);
    let offered = |panel: &MatchPanel| {
        let prompt = panel.prompt.as_ref().expect("a question");
        let back = prompt.kind.taken_back(&prompt.view, Uuid::from_u128(1));
        back.into_iter()
            .find(|id| !prompt.kept_attacking.contains(id))
    };
    assert_eq!(offered(&panel), None);
    ask(&mut panel, 13, &[5, 6]);
    assert_eq!(offered(&panel), Some(Uuid::from_u128(6)));
    // Another question ends it, and what XMage kept is forgotten.
    panel.cancelling_attack = Some(vec![Uuid::from_u128(5)]);
    panel.update(GameEvent {
        game,
        message_id: 14,
        view: Arc::new(GameView::default()),
        kind: GameUpdate::Prompt(GamePrompt::Select {
            message: "Play spells and abilities".into(),
            combat: None,
            special: None,
        }),
        links: Vec::new(),
    });
    assert_eq!(panel.cancelling_attack, None);
    assert!(panel.kept_attacking.is_empty());
}

/// Propaganda's {2} is paid while attackers are declared, when XMage lists nothing playable:
/// Auto-pay still finds your untapped lands, as clicking them pays (`GameView::pays_mana`).
#[test]
fn auto_pay_pays_a_cost_to_attack_with_nothing_listed_playable() {
    let me = Uuid::from_u128(1);
    let plains = |id: u128, tapped: bool| GameCard {
        id: Uuid::from_u128(id),
        types: "LAND".into(),
        type_line: "Basic Land - Plains".into(),
        tapped,
        ..GameCard::default()
    };
    let view = GameView {
        players: vec![crate::game::GamePlayer {
            id: me,
            battlefield: vec![plains(10, true), plains(11, false), plains(12, false)],
            ..crate::game::GamePlayer::default()
        }],
        ..GameView::default()
    };
    let mana = GamePrompt::Mana {
        message: "Pay {2} Propaganda".into(),
        confirm: false,
    };
    let prompt = Prompt::new(1, mana, Arc::new(view));
    let land = prompt.auto_pay(me).expect("Auto-pay offered");
    assert!([Uuid::from_u128(11), Uuid::from_u128(12)].contains(&land));
}

#[test]
fn a_seat_menu_reply_does_not_confirm_a_pending_line_and_mutes_survive_restore() {
    let start = crate::game::StartedGame {
        table: Uuid::from_u128(14),
        game: Uuid::from_u128(15),
        player: Some(Uuid::from_u128(16)),
        parent_table: None,
    };
    let mut before = MatchPanel::new(start, "Duel".into(), true);
    before.outbox.draft = "Hello".into();
    before.outbox.submit();
    assert!(before.outbox.take_next().is_some());
    let mut action = None;
    before.seat_talk(SeatTalk::Mute("Opponent".into(), true), &mut action);
    before.seat_talk(SeatTalk::Ignore("Other".into(), true), &mut action);
    assert!(matches!(action, Some(MatchAction::Ignore(name, true)) if name=="Other"));
    before.chat_reply("Ignored".into());
    before.outbox.interrupted();
    let mut after = MatchPanel::new(start, "Duel".into(), true);
    after.restore_chat(&mut before);
    assert_eq!(after.outbox.unconfirmed(), Some("Hello"));
    assert!(after.muted_players.contains("Opponent"));
    assert_eq!(after.chat[0].message, "Ignored");
}

#[test]
fn restored_game_chat_accepts_reused_ids_and_only_mutes_follow_the_match() {
    let start = crate::game::StartedGame {
        table: Uuid::from_u128(14),
        game: Uuid::from_u128(15),
        player: Some(Uuid::from_u128(16)),
        parent_table: None,
    };
    let panel = |start| MatchPanel::new(start, "Duel".into(), true);
    let line = |text: &str| ChatEvent {
        room: start.game,
        message_id: 5,
        kind: "TALK".into(),
        sender: "Player".into(),
        message: text.into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    };
    let mut first = panel(start);
    first.receive_chat(line("Earlier"));
    first.muted = true;
    first.muted_players.insert("Opponent".into());
    let mut restored = panel(start);
    restored.restore_chat(&mut first);
    restored.receive_chat(line("Later"));
    restored.receive_chat(line("Later"));
    assert_eq!(restored.chat.len(), 2);
    assert_eq!(restored.chat[1].message, "Later");
    let mut next = panel(crate::game::StartedGame {
        game: Uuid::from_u128(17),
        ..start
    });
    next.restore_chat(&mut restored);
    assert!(next.chat.is_empty());
    assert!(next.muted && next.muted_players.contains("Opponent"));
    let mut other = panel(crate::game::StartedGame {
        table: Uuid::from_u128(18),
        ..start
    });
    other.restore_chat(&mut next);
    assert!(!other.muted && other.muted_players.is_empty());
}

/// What the game screen writes at `time`, in one running window, and how long it then rests.
fn texts_at(
    context: &egui::Context,
    panel: &mut MatchPanel,
    pictures: (&Store, &mut CardImages),
    time: f64,
) -> (Vec<String>, std::time::Duration) {
    let input = egui::RawInput {
        time: Some(time),
        ..Default::default()
    };
    let _ = context.run(input, |_| {});
    let (store, images) = pictures;
    // A few frames, as a window that just got its size draws again at once.
    let mut frame = || {
        let none = (egui::Modifiers::NONE, Vec::new());
        events_frame(context, panel, &Keymap::default(), (store, images), none).1
    };
    for _ in 0..4 {
        frame();
    }
    let output = frame();
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    let rest = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    (texts, rest)
}

/// A recording of two steps, the other player holding priority with this many seconds left
/// and this much life in each.
fn two_steps(seats: [(i64, i64); 2]) -> crate::replay::Recording {
    let mut recording = crate::replay::Recording::new("Duel");
    for (step, (clock, life)) in ["UPKEEP", "PRECOMBAT_MAIN"].into_iter().zip(seats) {
        let mut view = combat_view(step, &[], &[]);
        view.players[1].priority = true;
        view.players[1].clock = clock;
        view.players[1].life = life;
        view.players[1].battlefield[0].damage = life;
        recording.record_view(&Arc::new(view));
    }
    recording
}

#[test]
fn clocks_run_only_in_the_game_as_it_is_now() -> anyhow::Result<()> {
    // Looking back, and in a replay, the clock of the player with priority counted down from
    // when the latest view arrived or the app started (seen on archvillain, 2026-12-28).
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let recording = two_steps([(600, 20), (500, 20)]);
    let context = egui::Context::default();
    let mut clock = |panel: &mut MatchPanel, time| {
        let (texts, rest) = texts_at(&context, panel, (&store, &mut images), time);
        let clock = texts
            .into_iter()
            .find_map(|text| text.strip_prefix("Priority · ").map(str::to_owned));
        (clock.expect("the clock"), rest)
    };
    for player in [Some(Uuid::from_u128(1)), None] {
        let start = StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::from_u128(9),
            player,
        };
        let mut panel = MatchPanel::new(start, "Duel".into(), true);
        panel.view = Some(Arc::clone(&recording.steps[1].view));
        panel.view_id = Some(1);
        panel.recording = recording.clone();
        let from = if player.is_some() { 100.0 } else { 300.0 };
        clock(&mut panel, from);
        let (live, rest) = clock(&mut panel, from + 60.0);
        assert_eq!(live, "7:20", "the live game");
        assert!(rest.as_secs_f64() <= 1.0, "it counts on");
        panel.rewind = Some(0);
        assert_eq!(clock(&mut panel, from + 70.0).0, "10:00", "looking back");
        panel.rewind = None;
        assert_eq!(clock(&mut panel, from + 80.0).0, "7:00", "the game again");
        let mut last = GameView::clone(&recording.steps[1].view);
        last.players[1].clock = 410;
        panel.update(GameEvent {
            message_id: 2,
            game: start.game,
            view: Arc::new(last),
            kind: GameUpdate::End("Over".into()),
            links: Vec::new(),
        });
        clock(&mut panel, from + 90.0);
        assert_eq!(clock(&mut panel, from + 120.0).0, "6:50", "it is over");
    }
    let mut saved = MatchPanel::from_replay(recording.clone());
    let mut served = MatchPanel::from_server_replay(Uuid::from_u128(9), "Duel");
    served.replay_frame(Arc::clone(&recording.steps[1].view));
    for (panel, shown) in [(&mut saved, "10:00"), (&mut served, "8:20")] {
        clock(panel, 500.0);
        clock(panel, 520.0);
        let (at, rest) = clock(panel, 560.0);
        assert_eq!(at, shown, "a replay");
        assert!(rest.as_secs_f64() > 1.0, "nothing left to redraw: {rest:?}");
    }
    Ok(())
}

#[test]
fn nothing_of_the_live_game_shows_over_an_earlier_step() -> anyhow::Result<()> {
    // A spell shown large, the result and a flash of life were drawn over the step looked back
    // at, and coming back flashed a change that never happened (Codex, 2026-12-28).
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let mut images = CardImages::new(directory.path().to_owned());
    let context = egui::Context::default();
    let start = StartedGame {
        table: Uuid::nil(),
        parent_table: None,
        game: Uuid::from_u128(9),
        player: Some(Uuid::from_u128(1)),
    };
    let recording = two_steps([(0, 20), (0, 13)]);
    let mut panel = MatchPanel::new(start, "Duel".into(), true);
    panel.view = Some(Arc::clone(&recording.steps[1].view));
    panel.recording = recording;
    let mut drawn =
        |panel: &mut MatchPanel, time| texts_at(&context, panel, (&store, &mut images), time);
    let has = |texts: &[String], wanted: &str| texts.iter().any(|text| text == wanted);
    drawn(&mut panel, 100.0);
    panel.rewind = Some(0);
    panel.reveal = Some(Reveal {
        id: Some(Uuid::from_u128(7)),
        name: String::new(),
        since: std::time::Instant::now(),
        shown: false,
    });
    let (back, _) = drawn(&mut panel, 101.0);
    assert!(has(&back, "20") && !has(&back, "+7"), "{back:?}");
    assert!(panel.reveal.is_none(), "that spell came later");
    panel.rewind = None;
    let (live, _) = drawn(&mut panel, 102.0);
    assert!(has(&live, "13") && !has(&live, "-7"), "{live:?}");
    assert!(panel.floating.is_empty(), "no damage came or went");
    // What does change while you look back still shows on the way back.
    panel.rewind = Some(0);
    drawn(&mut panel, 103.0);
    let mut view = GameView::clone(panel.view.as_ref().expect("a view"));
    view.players[1].life = 10;
    panel.view = Some(Arc::new(view));
    panel.rewind = None;
    let (live, _) = drawn(&mut panel, 104.0);
    assert!(has(&live, "10") && has(&live, "-3"), "{live:?}");
    panel.rewind = Some(0);
    drawn(&mut panel, 104.2);
    // The buttons have settled; the flash would last.
    let (back, rest) = drawn(&mut panel, 104.5);
    assert!(rest.as_secs_f64() > 0.1, "that flash redraws nothing here");
    assert!(has(&back, "20") && !has(&back, "-3"), "{back:?}");
    panel.ended = true;
    panel.result = Some(test_result(0, 1));
    panel.rewind = Some(0);
    let word = |texts: &[String]| has(texts, "Victory") || has(texts, "Defeat");
    let (back, _) = drawn(&mut panel, 105.0);
    assert!(!word(&back), "the game goes on there");
    assert!(has(&back, "Looking back."), "nothing goes on meanwhile");
    panel.rewind = None;
    assert!(word(&drawn(&mut panel, 106.0).0), "the result, once back");
    Ok(())
}
