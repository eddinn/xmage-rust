//! Tests of the phase strip, the main button, chat and the effects read from views.

use super::*;

#[test]
fn space_never_cancels_a_target_choice() {
    let target = |required, chosen: Vec<Uuid>| {
        Prompt::new(
            1,
            GamePrompt::Target {
                message: "Select any target".into(),
                targets: vec![Uuid::from_u128(1)],
                chosen,
                cards: Vec::new(),
                required,
            },
            Arc::new(GameView::default()),
        )
    };
    assert!(
        target(false, Vec::new()).confirm_key().is_none(),
        "it would cancel the spell"
    );
    assert!(target(true, Vec::new()).confirm_key().is_none());
    assert!(
        matches!(
            target(false, vec![Uuid::from_u128(2)]).confirm_key(),
            Some(Answer::Boolean(false))
        ),
        "Done finishes a choice with targets picked"
    );
}

#[test]
fn mute_hides_only_other_players_talk() {
    let line = |kind: &str, sender: &str| ChatEvent {
        room: Uuid::nil(),
        message_id: 0,
        kind: kind.into(),
        sender: sender.into(),
        message: "Good game!".into(),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    };
    assert!(muted_line(&line("TALK", "Computer 1"), Some("Me")));
    assert!(
        !muted_line(&line("TALK", "Me"), Some("Me")),
        "your own lines stay"
    );
    assert!(!muted_line(&line("STATUS", ""), Some("Me")), "notices stay");
    assert!(
        !muted_line(&line("WHISPER_FROM", "Friend"), Some("Me")),
        "whispers stay"
    );
    // A player muted on their own: only their talk goes.
    let muted: HashSet<String> = ["Rude".to_owned()].into();
    assert!(muted_player(&line("TALK", "Rude"), &muted));
    assert!(!muted_player(&line("TALK", "Friend"), &muted));
    assert!(!muted_player(&line("STATUS", "Rude"), &muted));
}

/// Draws the strip for a few frames, clicking the Upkeep step, and returns the change.
fn click_upkeep(own_turn: bool) -> Option<GamePreferences> {
    let context = egui::Context::default();
    let marks = StopMarks {
        preferences: GamePreferences::default(),
        own_turn,
        editable: true,
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 200.0));
    // Each frame reports the Upkeep step's place and any change.
    let frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut seen = (None, None);
        let _ = context.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = ui.id().with(("phase-stop", 1_usize));
                let changed = phase_strip(ui, "UPKEEP", Some(marks));
                seen = (ctx.read_response(id).map(|response| response.rect), changed);
            });
        });
        seen
    };
    let (upkeep, _) = frame(Vec::new());
    let point = upkeep.expect("the upkeep step answers clicks").center();
    let button = |pressed| egui::Event::PointerButton {
        pos: point,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, pressed) = frame(vec![egui::Event::PointerMoved(point), button(true)]);
    let (_, released) = frame(vec![button(false)]);
    pressed.or(released)
}

#[test]
fn a_click_on_a_step_changes_its_stop_for_the_turn_under_way() {
    let defaults = GamePreferences::default();
    let mine = click_upkeep(true).expect("a click changes a stop");
    assert_eq!(mine.own_turn[0], !defaults.own_turn[0]);
    assert_eq!(mine.opponent_turn, defaults.opponent_turn);
    let theirs = click_upkeep(false).expect("a click changes a stop");
    assert_eq!(theirs.opponent_turn[0], !defaults.opponent_turn[0]);
    assert_eq!(theirs.own_turn, defaults.own_turn);
}

#[test]
fn the_main_button_speaks_as_mtg_arena_does() {
    let mut view = GameView {
        step: "PRECOMBAT_MAIN".into(),
        ..GameView::default()
    };
    assert_eq!(pass_label(&view, false), "Pass");
    view.stack.push(GameCard::default());
    assert_eq!(pass_label(&view, false), "Resolve");
    view.stack.clear();
    view.step = "DECLARE_ATTACKERS".into();
    assert_eq!(pass_label(&view, true), "No attacks");
    view.combat.push(crate::game::CombatGroup {
        attackers: vec![GameCard::default()],
        ..Default::default()
    });
    assert_eq!(pass_label(&view, true), "Attack");
    view.step = "DECLARE_BLOCKERS".into();
    assert_eq!(pass_label(&view, true), "No blocks");
    view.combat[0].blockers.push(GameCard::default());
    assert_eq!(pass_label(&view, true), "Block");
    assert_eq!(phase_tint("COMBAT_DAMAGE"), theme::DANGER);
    assert_eq!(phase_tint("POSTCOMBAT_MAIN"), theme::INFO);
    assert_eq!(phase_tint("UPKEEP"), theme::ACCENT);
}

#[test]
fn the_main_button_says_where_a_pass_leads() {
    let me = Uuid::from_u128(1);
    let stops = GamePreferences::default();
    let bears = GameCard {
        id: Uuid::from_u128(10),
        name: "Grizzly Bears".into(),
        types: "CREATURE".into(),
        ..GameCard::default()
    };
    let seat = |id: u128, name: &str, active: bool, battlefield: Vec<GameCard>| GamePlayer {
        id: Uuid::from_u128(id),
        name: name.into(),
        active,
        battlefield,
        ..GamePlayer::default()
    };
    let view = |step: &str, my_turn: bool, mine: Vec<GameCard>| GameView {
        step: step.into(),
        players: vec![
            seat(1, "You", my_turn, mine),
            seat(2, "Computer 1", !my_turn, Vec::new()),
        ],
        ..GameView::default()
    };
    let to = |view: &GameView, stops: &GamePreferences| pass_destination(view, me, stops);
    // An ordinary pass stops at the attack on every player's turn, with nothing to attack with
    // too: no stop of yours covers that step (the button said "To main 2", seen on 1.4.64-V1, 2026-12-28).
    for battlefield in [Vec::new(), vec![bears.clone()]] {
        let main = view("PRECOMBAT_MAIN", true, battlefield);
        assert_eq!(to(&main, &stops).as_deref(), Some("To attack"));
    }
    let theirs = view("BEGIN_COMBAT", false, Vec::new());
    assert_eq!(to(&theirs, &stops).as_deref(), Some("To attack"));
    // Without attackers it skips blocks and damage.
    for mine in [true, false] {
        let attack = view("DECLARE_ATTACKERS", mine, Vec::new());
        assert_eq!(to(&attack, &stops).as_deref(), Some("To main 2"));
    }
    // Your stops don't decide while you auto-pass, or for a player whose turn you control.
    let mut passing = view("DECLARE_ATTACKERS", false, Vec::new());
    passing.players[0].skip = Some(crate::game::PlayerAction::NextMain);
    assert_eq!(to(&passing, &stops), None);
    let mut controlled = view("PRECOMBAT_MAIN", false, Vec::new());
    controlled.players[1].priority = true;
    assert_eq!(to(&controlled, &stops), None);
    controlled.players[1].priority = false;
    controlled.players[0].priority = true;
    assert_eq!(to(&controlled, &stops).as_deref(), Some("To attack"));
    let second = view("POSTCOMBAT_MAIN", true, Vec::new());
    assert_eq!(to(&second, &stops).as_deref(), Some("End turn"));
    let upkeep = view("UPKEEP", false, Vec::new());
    assert_eq!(to(&upkeep, &stops).as_deref(), Some("To main 1"));
    let theirs = view("POSTCOMBAT_MAIN", false, Vec::new());
    assert_eq!(to(&theirs, &stops).as_deref(), Some("To your turn"));
    let mut attacked = view("DECLARE_ATTACKERS", false, Vec::new());
    attacked.combat.push(crate::game::CombatGroup {
        attackers: vec![bears],
        defender_id: Some(me),
        ..Default::default()
    });
    assert_eq!(to(&attacked, &stops).as_deref(), Some("To blocks"));
    attacked.step = "DECLARE_BLOCKERS".into();
    assert_eq!(to(&attacked, &stops).as_deref(), Some("To damage"));
    let main = view("PRECOMBAT_MAIN", false, Vec::new());
    assert_eq!(
        to(&main, &stops.full_control()).as_deref(),
        Some("To combat"),
        "full control stops everywhere"
    );
    // With three players, the turn passes to the next one in order still playing.
    let mut three = view("END_TURN", false, Vec::new());
    three.players.push(seat(3, "Computer 2", false, Vec::new()));
    assert_eq!(to(&three, &stops).as_deref(), Some("To Computer 2's turn"));
    three.players[2].left = true;
    assert_eq!(to(&three, &stops).as_deref(), Some("To your turn"));
}

#[test]
fn cancelling_an_auto_pass_takes_it_off_the_table_and_the_question_at_once() {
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
    let seat = |id: u128, skip| GamePlayer {
        id: Uuid::from_u128(id),
        active: id == 2,
        skip,
        ..GamePlayer::default()
    };
    let skip = Some(crate::game::PlayerAction::OwnTurn);
    let view = Arc::new(GameView {
        step: "DECLARE_ATTACKERS".into(),
        players: vec![seat(1, skip), seat(2, skip)],
        ..GameView::default()
    });
    let priority = GamePrompt::Select {
        message: "Pass?".into(),
        combat: None,
        special: None,
    };
    panel.view = Some(view.clone());
    panel.prompt = Some(Prompt::new(1, priority, view));
    let leads = |panel: &MatchPanel| {
        let asked = &panel.prompt.as_ref().unwrap().view;
        pass_destination(asked, me, &GamePreferences::default())
    };
    assert_eq!(leads(&panel), None);

    panel.action_sent(crate::game::PlayerAction::CancelSkip);
    assert_eq!(leads(&panel).as_deref(), Some("To main 2"));
    let shown = panel.view.as_ref().unwrap();
    assert_eq!(shown.players[0].skip, None);
    assert_eq!(shown.players[1].skip, skip, "another player's stays");
}

#[test]
fn the_f6_auto_pass_shows_until_xmage_ends_it() {
    // `PlayerView` has no field for this skip: the dock never named it, and Pass said where it
    // would stop (seen on archvillain, 2026-12-28).
    use crate::game::{GameEvent, GameUpdate, PlayerAction};
    let me = Uuid::from_u128(1);
    let f6 = Some(PlayerAction::NextTurnSkipStack);
    let priority = || {
        GameUpdate::Prompt(GamePrompt::Select {
            message: "Pass?".into(),
            combat: None,
            special: None,
        })
    };
    // The opponent's turn; `theirs` while you answer their priority.
    let event = |turn, step: &str, skip, theirs, kind| GameEvent {
        game: Uuid::from_u128(9),
        message_id: 1,
        view: Arc::new(GameView {
            turn,
            step: step.into(),
            players: vec![
                GamePlayer {
                    id: me,
                    skip,
                    ..GamePlayer::default()
                },
                GamePlayer {
                    id: Uuid::from_u128(2),
                    active: true,
                    priority: theirs,
                    ..GamePlayer::default()
                },
            ],
            ..GameView::default()
        }),
        kind,
        links: Vec::new(),
    };
    let seen = |turn, step: &str, skip| event(turn, step, skip, false, GameUpdate::View);
    let asked = |turn, step: &str, skip| event(turn, step, skip, false, priority());
    let new_panel = || {
        MatchPanel::new(
            StartedGame {
                table: Uuid::nil(),
                parent_table: None,
                game: Uuid::from_u128(9),
                player: Some(me),
            },
            "Duel".into(),
            false,
        )
    };
    let press = |panel: &mut MatchPanel, action| {
        panel.action_queued(action);
        panel.action_sent(action);
    };
    let start = || {
        let mut panel = new_panel();
        panel.update(asked(5, "PRECOMBAT_MAIN", None));
        press(&mut panel, PlayerAction::NextTurnSkipStack);
        panel
    };
    let shown = |panel: &MatchPanel| {
        let table = panel.view.as_ref().unwrap();
        assert_eq!(table.players[1].skip, None, "yours alone");
        table.players[0].skip
    };
    let line = |panel: &MatchPanel| {
        let view = &panel.prompt.as_ref().unwrap().view;
        pass_destination(view, me, &GamePreferences::default())
    };
    let mut panel = start();
    assert_eq!((shown(&panel), line(&panel)), (f6, None), "at once");
    // It asks only as you are attacked, and goes on after that, through an extra combat too.
    panel.update(asked(5, "DECLARE_ATTACKERS", None));
    assert_eq!((shown(&panel), line(&panel)), (f6, None));
    for step in ["POSTCOMBAT_MAIN", "BEGIN_COMBAT"] {
        panel.update(seen(5, step, None));
        assert_eq!(shown(&panel), f6, "{step}");
    }
    // Their priority, answered by you, isn't yours.
    panel.update(event(5, "POSTCOMBAT_MAIN", None, true, priority()));
    assert_eq!(shown(&panel), f6);
    // F10 with an empty stack does nothing on XMage.
    press(&mut panel, PlayerAction::StackResolved);
    panel.update(seen(5, "END_TURN", None));
    assert_eq!(shown(&panel), f6);
    // A reconnect to the same game keeps it.
    let mut again = new_panel();
    again.restore_chat(&mut panel);
    again.update(seen(5, "END_TURN", None));
    assert_eq!(shown(&again), f6);
    // So does one after the session ended, for the same turn only.
    let kept = panel.stack_skip().expect("running");
    let mut back = new_panel();
    back.resume_stack_skip(&kept);
    back.update(seen(5, "END_TURN", None));
    assert_eq!(shown(&back), f6);
    let mut late = new_panel();
    late.resume_stack_skip(&kept);
    late.update(seen(6, "UPKEEP", None));
    assert_eq!(shown(&late), None);
    // Nor when the turn was rolled back while you were away.
    let mut rolled = new_panel();
    rolled.resume_stack_skip(&kept);
    rolled.update(seen(5, "UPKEEP", None));
    assert_eq!(shown(&rolled), None);
    for (turn, step) in [(6, "UPKEEP"), (6, "DRAW")] {
        panel.update(seen(turn, step, None));
        assert_eq!(shown(&panel), None, "over with the turn");
    }

    // Cancelled.
    let mut panel = start();
    press(&mut panel, PlayerAction::CancelSkip);
    assert_eq!(shown(&panel), None);
    assert_eq!(line(&panel).as_deref(), Some("To attack"));
    panel.update(seen(5, "BEGIN_COMBAT", None));
    assert_eq!(shown(&panel), None);
    // By XMage itself, when you won't lose floating mana: it asks for your priority again.
    let mut panel = start();
    panel.update(asked(5, "PRECOMBAT_MAIN", None));
    assert_eq!(shown(&panel), None);
    assert_eq!(line(&panel).as_deref(), Some("To attack"));

    // Another skip takes its place, and F10 once XMage shows it.
    let main = Some(PlayerAction::NextMain);
    let mut panel = start();
    press(&mut panel, PlayerAction::NextMain);
    panel.update(seen(5, "BEGIN_COMBAT", main));
    assert_eq!(shown(&panel), main);
    panel.update(seen(5, "POSTCOMBAT_MAIN", None));
    assert_eq!(shown(&panel), None);
    let resolving = Some(PlayerAction::StackResolved);
    let mut panel = start();
    press(&mut panel, PlayerAction::StackResolved);
    panel.update(seen(5, "PRECOMBAT_MAIN", resolving));
    assert_eq!(shown(&panel), resolving);
    panel.update(seen(5, "PRECOMBAT_MAIN", None));
    assert_eq!(shown(&panel), None);
    // A view sent before XMage had F6 still names the skip it took the place of.
    let mut panel = start();
    panel.update(seen(5, "PRECOMBAT_MAIN", main));
    panel.update(seen(5, "BEGIN_COMBAT", None));
    assert_eq!(shown(&panel), f6);

    // The turn rolled back.
    let mut panel = start();
    panel.update(seen(5, "UPKEEP", None));
    assert_eq!(shown(&panel), None);
    // The next turn came before XMage's answer.
    let mut panel = new_panel();
    panel.update(asked(5, "END_TURN", None));
    panel.action_queued(PlayerAction::NextTurnSkipStack);
    panel.update(seen(6, "UPKEEP", None));
    panel.action_sent(PlayerAction::NextTurnSkipStack);
    assert_eq!(shown(&panel), None);
}

#[test]
fn other_players_creatures_get_their_printed_stats_from_the_catalogue() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let store = Store::open(directory.path())?;
    let face = crate::catalogue::Face {
        name: "Typhoid Rats".into(),
        stats: "1 / 1".into(),
        ..Default::default()
    };
    store.insert_test_printing("rats", "Typhoid Rats", "M15", "118", &[face])?;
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
    let card = |id: u128, name: &str, stats: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        set: "M15".into(),
        number: "118".into(),
        stats: stats.into(),
        ..GameCard::default()
    };
    // Grown Typhoid Rats, and a copy of another creature made from that printing.
    let battlefield = vec![
        card(10, "Typhoid Rats", "4/4"),
        card(11, "Grizzly Bears", "2/2"),
    ];
    panel.view = Some(Arc::new(GameView {
        players: vec![GamePlayer {
            id: Uuid::from_u128(2),
            battlefield,
            ..GamePlayer::default()
        }],
        ..GameView::default()
    }));
    panel.view_id = Some(1);
    panel.fill_printed_stats(&store);
    let view = panel.view.clone().expect("a view");
    let rats = &view.players[0].battlefield[0];
    assert_eq!(rats.original_stats.as_deref(), Some("1/1"));
    assert_eq!(
        board::stat_changes(rats),
        Some((std::cmp::Ordering::Greater, std::cmp::Ordering::Greater))
    );
    assert_eq!(
        view.players[0].battlefield[1].original_stats, None,
        "a copy"
    );
    Ok(())
}

#[test]
fn permanents_that_entered_this_turn_are_marked() {
    let card = |id: u128| GameCard {
        id: Uuid::from_u128(id),
        ..GameCard::default()
    };
    let view = |turn: i64, mine: &[u128], theirs: &[u128]| {
        let seat = |id: u128, cards: &[u128]| GamePlayer {
            id: Uuid::from_u128(id),
            battlefield: cards.iter().map(|id| card(*id)).collect(),
            ..GamePlayer::default()
        };
        Arc::new(GameView {
            turn,
            players: vec![seat(1, mine), seat(2, theirs)],
            ..GameView::default()
        })
    };
    let marks = |view: &GameView| -> Vec<(u128, bool)> {
        view.players
            .iter()
            .flat_map(|player| &player.battlefield)
            .map(|card| (card.id.as_u128(), card.entered))
            .collect()
    };
    let (mut seen, mut entered) = (None, HashMap::new());
    // Joined midway: what is there already isn't new.
    let first = mark_entered(&view(3, &[10], &[20]), &mut seen, &mut entered);
    assert_eq!(marks(&first), [(10, false), (20, false)]);
    // A land played this turn, and the other player's creature taken over.
    let played = mark_entered(&view(3, &[10, 11, 20], &[]), &mut seen, &mut entered);
    assert_eq!(marks(&played), [(10, false), (11, true), (20, false)]);
    // Next turn, nothing is new any more.
    let next = mark_entered(&view(4, &[10, 11, 20], &[]), &mut seen, &mut entered);
    assert_eq!(marks(&next), [(10, false), (11, false), (20, false)]);
    // Bounced and played again in the same turn: it entered again.
    mark_entered(&view(4, &[10, 20], &[]), &mut seen, &mut entered);
    let again = mark_entered(&view(4, &[10, 11, 20], &[]), &mut seen, &mut entered);
    assert_eq!(marks(&again), [(10, false), (11, true), (20, false)]);
    // Phased out in turn 5 and in again in turn 6: off the battlefield meanwhile, and not new
    // when it is back.
    let mut out = (*view(5, &[10, 11], &[])).clone();
    out.players[0].phased_out.push(card(20));
    mark_entered(&Arc::new(out), &mut seen, &mut entered);
    let back = mark_entered(&view(6, &[10, 11, 20], &[]), &mut seen, &mut entered);
    assert_eq!(marks(&back), [(10, false), (11, false), (20, false)]);
}

#[test]
fn drawn_cards_come_from_the_library_only() {
    let me = Uuid::from_u128(99);
    let card = |id: u128| GameCard {
        id: Uuid::from_u128(id),
        name: format!("Card {id}"),
        ..GameCard::default()
    };
    let view = |step: &str, library: i64, hand: &[u128], battlefield: &[u128]| GameView {
        step: step.into(),
        player: Some(me),
        hand: hand.iter().map(|id| card(*id)).collect(),
        players: vec![GamePlayer {
            id: me,
            library_count: library,
            battlefield: battlefield.iter().map(|id| card(*id)).collect(),
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let ids = |cards: Vec<GameCard>| -> Vec<u128> {
        cards.iter().map(|card| card.id.as_u128()).collect()
    };
    let before = view("UPKEEP", 40, &[1, 2], &[5]);
    assert_eq!(
        ids(drawn_cards(&before, &view("DRAW", 39, &[1, 2, 3], &[5]))),
        [3]
    );
    assert_eq!(
        ids(drawn_cards(&before, &view("UPKEEP", 40, &[1, 2, 5], &[]))),
        Vec::<u128>::new(),
        "a bounced permanent isn't drawn"
    );
    assert_eq!(
        ids(drawn_cards(
            &view("", 40, &[1], &[]),
            &view("", 33, &[7, 8, 9], &[])
        )),
        Vec::<u128>::new(),
        "mulligans show large already"
    );
    // Remand: the spell (its own object) leaves the stack and its card comes back.
    let mut cast = view("PRECOMBAT_MAIN", 39, &[1], &[]);
    let mut spell = card(4);
    spell.id = Uuid::from_u128(40);
    cast.stack.push(spell);
    assert_eq!(
        ids(drawn_cards(
            &cast,
            &view("PRECOMBAT_MAIN", 39, &[1, 4], &[])
        )),
        Vec::<u128>::new(),
        "a returned spell isn't drawn"
    );
    // Its sounds: something new on the stack; a draw.
    assert_eq!(
        view_sounds(&view("PRECOMBAT_MAIN", 39, &[1, 4], &[]), &cast),
        [Sound::StackNew]
    );
    assert_eq!(
        view_sounds(&before, &view("DRAW", 39, &[1, 2, 3], &[5])),
        [Sound::Draw]
    );
    // Draw a card in response: only as many as left the library.
    assert_eq!(
        ids(drawn_cards(
            &cast,
            &view("PRECOMBAT_MAIN", 38, &[1, 4, 6], &[])
        )),
        [6]
    );
}

#[test]
fn changes_float_in_words_a_player_reads() {
    let numbers = |damage: i64, stats: &str, counters: &[(&str, i64)]| CardNumbers {
        damage,
        stats: stats.into(),
        counters: counters
            .iter()
            .map(|(name, count)| ((*name).to_owned(), *count))
            .collect(),
    };
    let before = numbers(0, "2/2", &[]);
    assert_eq!(
        number_changes(&before, &numbers(3, "2/2", &[])),
        [("-3".to_owned(), false)]
    );
    assert_eq!(
        number_changes(&before, &numbers(0, "5/5", &[])),
        [("+3/+3".to_owned(), true)]
    );
    assert_eq!(
        number_changes(&before, &numbers(0, "0/0", &[])),
        [("-2/-2".to_owned(), false)]
    );
    assert_eq!(
        number_changes(&before, &numbers(0, "3/3", &[("+1/+1", 1)])),
        [("+1/+1".to_owned(), true), ("+1 +1/+1".to_owned(), true)]
    );
    assert_eq!(
        number_changes(&numbers(3, "2/2", &[]), &numbers(0, "2/2", &[])),
        Vec::<(String, bool)>::new(),
        "damage wearing off floats nothing"
    );
    assert_eq!(
        number_changes(&numbers(0, "*/*", &[]), &numbers(0, "4/4", &[])),
        Vec::<(String, bool)>::new(),
        "no number to compare"
    );
}

#[test]
fn scry_and_surveil_split_the_cards_into_rows() {
    assert_eq!(
        library_split("Select cards to PUT on the BOTTOM of your library (Scry)"),
        Some(("Stay on top", "To the bottom"))
    );
    assert_eq!(
        library_split("Select card to PUT into your GRAVEYARD (Surveil)"),
        Some(("Stay on top", "Into your graveyard"))
    );
    assert_eq!(library_split("Select a creature to sacrifice"), None);
}

#[test]
fn commander_damage_is_read_from_the_commanders_rules() {
    let seat = |id: u128, name: &str, command: Vec<GameCard>| GamePlayer {
        id: Uuid::from_u128(id),
        name: name.into(),
        command,
        ..GamePlayer::default()
    };
    let atraxa = GameCard {
        name: "Atraxa, Praetors' Voice".into(),
        rules: "Flying, vigilance, deathtouch, lifelink\nCommander did 13 combat damage to \
                    player Bob.\nCommander did 4 combat damage to player Cleo."
            .into(),
        ..GameCard::default()
    };
    let view = GameView {
        players: vec![
            seat(1, "Ann", vec![atraxa]),
            seat(2, "Bob", Vec::new()),
            seat(3, "Cleo", Vec::new()),
        ],
        ..GameView::default()
    };
    let nil = Uuid::nil();
    assert_eq!(
        commander_damage(&view, &mut HashMap::new()),
        [
            (
                Uuid::from_u128(2),
                nil,
                "Ann · Atraxa, Praetors' Voice".to_owned(),
                13
            ),
            (
                Uuid::from_u128(3),
                nil,
                "Ann · Atraxa, Praetors' Voice".to_owned(),
                4
            ),
        ]
    );
    // Two players' Atraxas stay apart, and one in a graveyard still counts.
    let mut second = view.players[0].command[0].clone();
    second.id = Uuid::from_u128(9);
    second.rules = "Commander did 7 combat damage to player Bob.".into();
    let mut two = view;
    two.players[2].graveyard.push(second);
    let bob: Vec<i64> = commander_damage(&two, &mut HashMap::new())
        .into_iter()
        .filter(|(target, ..)| *target == Uuid::from_u128(2))
        .map(|(.., amount)| amount)
        .collect();
    assert_eq!(bob, [13, 7]);
    let mut stolen = two.players[2].graveyard.pop().unwrap();
    stolen.owner = "Cleo".into();
    two.players[0].battlefield.push(stolen);
    let labels: Vec<_> = commander_damage(&two, &mut HashMap::new())
        .into_iter()
        .filter(|(target, ..)| *target == Uuid::from_u128(2))
        .map(|(_, _, label, _)| label)
        .collect();
    assert_eq!(
        labels,
        [
            "Cleo · Atraxa, Praetors' Voice",
            "Ann · Atraxa, Praetors' Voice"
        ]
    );
    let mut attached = two.players[0].battlefield.pop().unwrap();
    attached.controller = std::mem::take(&mut attached.owner);
    two.players[0].battlefield.push(attached);
    let mut owners = HashMap::new();
    assert_eq!(commander_damage(&two, &mut owners)[0].2, labels[0]);
    let mut returned = two.players[0].battlefield.pop().unwrap();
    returned.controller.clear();
    two.hand.push(returned);
    assert_eq!(
        commander_damage(&two, &mut owners).last().unwrap().2,
        labels[0]
    );
}

#[test]
fn the_mechanics_in_play_are_listed_with_their_holders() {
    let ring = GameCard {
        name: "The Ring".into(),
        type_line: "Emblem".into(),
        rules: "Your Ring-bearer is legendary and can't be blocked by creatures with \
                    greater power."
            .into(),
        ..GameCard::default()
    };
    let commander = GameCard {
        name: "Atraxa, Praetors' Voice".into(),
        types: "CREATURE".into(),
        ..GameCard::default()
    };
    let view = GameView {
        players: vec![
            GamePlayer {
                name: "Ann".into(),
                monarch: true,
                counters: vec![("poison".into(), 3)],
                command: vec![ring, commander],
                ..GamePlayer::default()
            },
            GamePlayer {
                name: "Bob".into(),
                counters: vec![("poison".into(), 7)],
                designations: vec!["City's Blessing".into()],
                ..GamePlayer::default()
            },
        ],
        ..GameView::default()
    };
    let found = mechanics(&view);
    let names: Vec<&str> = found
        .iter()
        .map(|mechanic| mechanic.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "The monarch",
            "Poison counters",
            "The Ring",
            "City's Blessing"
        ],
        "a commander isn't a mechanic"
    );
    assert_eq!(found[1].holders, ["Ann (3)", "Bob (7)"]);
    assert!(found[2].meaning.starts_with("Your Ring-bearer"));
    assert!(mechanics(&GameView::default()).is_empty());
}

#[test]
fn ambiguous_spells_send_nothing_astray() {
    let card = |id: u128, name: &str, targets: Vec<Uuid>| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        targets,
        ..GameCard::default()
    };
    let (ann, bob) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let seat = |id: Uuid, graveyard: Vec<GameCard>| GamePlayer {
        id,
        graveyard,
        ..GamePlayer::default()
    };
    // Two Lightning Bolts, one each, leave together: neither flies, as either could be
    // whose.
    let before = GameView {
        stack: vec![
            card(70, "Lightning Bolt", Vec::new()),
            card(71, "Lightning Bolt", Vec::new()),
        ],
        players: vec![seat(ann, Vec::new()), seat(bob, Vec::new())],
        ..GameView::default()
    };
    let after = GameView {
        players: vec![
            seat(ann, vec![card(72, "Lightning Bolt", Vec::new())]),
            seat(bob, vec![card(73, "Lightning Bolt", Vec::new())]),
        ],
        ..GameView::default()
    };
    assert!(departures(&before, &after, std::time::Instant::now()).is_empty());
}

#[test]
fn departures_fly_to_their_zone_one_after_another() {
    let card = |id: u128, targets: Vec<Uuid>| GameCard {
        id: Uuid::from_u128(id),
        targets,
        ..GameCard::default()
    };
    let me = Uuid::from_u128(1);
    let rats = card(20, Vec::new());
    let named = |id: u128, name: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        ..GameCard::default()
    };
    let mut disfigure = card(30, Vec::new());
    disfigure.name = "Disfigure".into();
    let before = GameView {
        stack: vec![card(10, vec![rats.id]), card(11, Vec::new()), disfigure],
        players: vec![GamePlayer {
            id: me,
            battlefield: vec![rats.clone()],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let after = GameView {
        players: vec![GamePlayer {
            id: me,
            // The spell resolved as its card, which has another id.
            graveyard: vec![card(10, Vec::new()), rats, named(31, "Disfigure")],
            exile: vec![card(11, Vec::new())],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let now = std::time::Instant::now();
    let found = departures(&before, &after, now);
    let described: Vec<(u128, String, f32)> = found
        .iter()
        .map(|departure| {
            let kind = match departure.kind {
                DepartureKind::Zone(_, zone) => zone.to_owned(),
            };
            let delay = departure.start.duration_since(now).as_secs_f32();
            (
                departure.card.id.as_u128(),
                kind,
                (delay * 100.0).round() / 100.0,
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            (10, "Graveyard".to_owned(), 0.0),
            (11, "Exile".to_owned(), 0.22),
            (30, "Graveyard".to_owned(), 0.44),
            (20, "Graveyard".to_owned(), 0.0),
        ]
    );
}

#[test]
fn casts_and_drops_are_found_between_views() {
    let named = |id: u128, name: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        ..GameCard::default()
    };
    let seat = |battlefield: Vec<GameCard>| GamePlayer {
        id: Uuid::from_u128(1),
        battlefield,
        ..GamePlayer::default()
    };
    // Casting Grizzly Bears: the hand card goes, a spell of its name comes on the stack.
    let before = GameView {
        hand: vec![named(10, "Grizzly Bears"), named(11, "Forest")],
        players: vec![seat(Vec::new())],
        ..GameView::default()
    };
    let cast = GameView {
        hand: vec![named(11, "Forest")],
        stack: vec![named(20, "Grizzly Bears")],
        players: vec![seat(Vec::new())],
        ..GameView::default()
    };
    let casts = own_casts(&before, &cast);
    assert_eq!(
        casts
            .iter()
            .map(|(stack, hand, _)| (stack.as_u128(), hand.as_u128()))
            .collect::<Vec<_>>(),
        [(20, 10)]
    );
    // It resolves: the spell leaves the stack, a permanent of its name arrives.
    let resolved = GameView {
        hand: vec![named(11, "Forest")],
        players: vec![seat(vec![named(30, "Grizzly Bears")])],
        ..GameView::default()
    };
    assert_eq!(
        drops(&cast, &resolved),
        [(Uuid::from_u128(30), Uuid::from_u128(20))]
    );
    assert!(own_casts(&cast, &resolved).is_empty());
}

#[test]
fn clocks_redraw_when_their_second_turns() {
    let after = |elapsed: f64| until_next_second(elapsed).as_secs_f64();
    assert!((after(2.25) - 0.75).abs() < 1e-9);
    assert!((after(0.0) - 1.0).abs() < 1e-9);
    assert!((after(4.999) - 0.02).abs() < 1e-9, "never a busy loop");
}

#[test]
fn clocks_spend_the_buffer_first_and_only_with_priority() {
    let seat = GamePlayer {
        clock: 600,
        buffer: 10,
        priority: true,
        ..GamePlayer::default()
    };
    assert_eq!(clock(&seat, 0.0), Some((610, true)));
    assert_eq!(clock(&seat, 4.5), Some((606, true)));
    assert_eq!(clock(&seat, 30.0), Some((580, false)));
    let waiting = GamePlayer {
        clock: 600,
        buffer: 10,
        ..GamePlayer::default()
    };
    assert_eq!(
        clock(&waiting, 30.0),
        Some((610, true)),
        "only priority spends time"
    );
    assert_eq!(clock(&GamePlayer::default(), 5.0), None, "no timer");
}

#[test]
fn graveyards_count_their_card_types() {
    let card = |types: &str| GameCard {
        types: types.into(),
        ..GameCard::default()
    };
    let graveyard = [
        card("CREATURE ARTIFACT"),
        card("INSTANT"),
        card("CREATURE"),
        card("LAND"),
    ];
    assert_eq!(
        graveyard_types(&graveyard),
        "4 card types: Artifact, Creature, Instant, Land"
    );
    assert_eq!(graveyard_types(&graveyard[1..2]), "1 card type: Instant");
}

#[test]
fn full_control_stops_everywhere_and_keeps_the_rest() {
    let mut preferences = GamePreferences {
        pass_after_cast: true,
        automatic_mana: false,
        ..GamePreferences::default()
    };
    preferences.own_turn = [false; 7];
    let full = preferences.full_control();
    assert_eq!(full.own_turn, [true; 7]);
    assert_eq!(full.opponent_turn, [true; 7]);
    assert!(full.stop_new_stack && full.stop_no_blockers && !full.pass_after_cast);
    assert!(!full.automatic_mana, "mana settings stay");
}

#[test]
fn a_creature_dead_of_damage_stays_a_moment_before_it_flies() {
    let me = Uuid::from_u128(1);
    let creature = |id: u128, damage: i64| GameCard {
        id: Uuid::from_u128(id),
        name: "Kor Spiritdancer".into(),
        stats: "0/2".into(),
        damage,
        ..GameCard::default()
    };
    // XMage's view after the damage, then the one after it checked what died.
    let before = GameView {
        players: vec![GamePlayer {
            id: me,
            battlefield: vec![creature(20, 3), creature(21, 1)],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let after = GameView {
        players: vec![GamePlayer {
            id: me,
            graveyard: vec![creature(20, 0), creature(21, 0)],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    };
    let now = std::time::Instant::now();
    let found: Vec<(u128, bool, bool)> = departures(&before, &after, now)
        .iter()
        .map(|departure| {
            (
                departure.card.id.as_u128(),
                departure.held,
                departure.start > now,
            )
        })
        .collect();
    // The one at 0/-1 waits where it was; the one damaged but not to death (sacrificed, say)
    // goes at once.
    assert_eq!(found, [(20, true, true), (21, false, false)]);
}

#[test]
fn commanders_are_known_on_the_battlefield_by_their_command_zone_names() {
    let me = Uuid::from_u128(1);
    let card = |id: u128, name: &str, types: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        types: types.into(),
        ..GameCard::default()
    };
    let mut known = HashMap::new();
    // Turn 1: Atraxa waits in the command zone beside an emblem.
    let first = Arc::new(GameView {
        players: vec![GamePlayer {
            id: me,
            command: vec![
                card(10, "Atraxa, Praetors' Voice", "CREATURE"),
                card(11, "Emblem Jace", ""),
            ],
            battlefield: vec![card(20, "Forest", "LAND")],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    });
    assert!(!mark_commanders(&first, &mut known).players[0].battlefield[0].commander);
    // Cast: it left the command zone, and is known on the battlefield; a token copy isn't.
    let mut copy = card(31, "Atraxa, Praetors' Voice", "CREATURE");
    copy.token = true;
    let later = Arc::new(GameView {
        players: vec![GamePlayer {
            id: me,
            battlefield: vec![card(30, "Atraxa, Praetors' Voice", "CREATURE"), copy],
            ..GamePlayer::default()
        }],
        ..GameView::default()
    });
    let marked = mark_commanders(&later, &mut known);
    let flags: Vec<bool> = marked.players[0]
        .battlefield
        .iter()
        .map(|card| card.commander)
        .collect();
    assert_eq!(flags, [true, false]);
}

#[test]
fn a_card_dragged_along_the_hand_opens_its_place() {
    let layout = HandLayout {
        width: 100.0,
        step: 60.0,
        content: 340.0,
    };
    // Centres at 50, 110, 170, 230, 290.
    assert_eq!(hand_spot(0.0, layout, 5), 0);
    assert_eq!(hand_spot(175.0, layout, 5), 2);
    assert_eq!(hand_spot(900.0, layout, 5), 4);
    assert_eq!(hand_places(5, None), [0, 1, 2, 3, 4]);
    // The first card held over the fourth place: the three after it shift left to open it.
    assert_eq!(hand_places(5, Some((0, 3))), [3, 0, 1, 2, 4]);
    // The last card held over the second place: those from there shift right.
    assert_eq!(hand_places(5, Some((4, 1))), [0, 2, 3, 4, 1]);
    // It lifts only past 20 of the system's pixels, as stock's; short of that it is a click.
    use super::seats::lifts;
    assert!(!lifts(egui::vec2(19.0, -19.0), 1.0));
    assert!(lifts(egui::vec2(-20.0, 0.0), 1.0));
    assert!(lifts(egui::vec2(0.0, 20.0), 1.0));
    // At 200 % a point is two of the system's pixels.
    assert!(!lifts(egui::vec2(9.0, 0.0), 2.0));
    assert!(lifts(egui::vec2(10.0, 0.0), 2.0));
}
