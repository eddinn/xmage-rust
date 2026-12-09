//! The layout sweep: the real client drawn headless, screen by screen, page by page and dialog
//! by dialog, in windows from the least the client allows up to large screens, with long
//! names, long chat lines and full lists. Text or a control cut by the window or by the area
//! it is drawn in, and text out past the window's bottom where nothing scrolls, are reported.
//! The owner's case, 2026-12-08: in a 1115-point window the lobby chat ran off the right edge,
//! its lines and Send cut.
//!
//! `SWEEP_QUICK=1` tries the smallest window only; `SWEEP_LABELS=1` prints the labels in sight
//! at the game's states, for naming what to click next.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};

use eframe::egui::{self, Pos2, Rect, Shape, Vec2, accesskit};

use super::{Screen, Viewer};
use crate::catalogue::Store;
use crate::lobby::{ComputerKind, LobbySnapshot, Mode, RoomPlayer, RoomRoster, Table};
use crate::lobby_session::{Event, Request, Session};
use crate::theme::{self, Appearance};
use crate::tournament::TournamentMode;
use crate::wire::ChatEvent;
use uuid::Uuid;

/// Window sizes in points: the least any screen gets ([`theme::SCREEN_ROOM`]) up to a large
/// screen at 100 %, with the owner's 1115 among them.
const WIDTHS: [f32; 9] = [
    760.0, 860.0, 980.0, 1115.0, 1280.0, 1600.0, 1920.0, 2560.0, 3200.0,
];
const HEIGHTS: [f32; 4] = [560.0, 760.0, 1080.0, 1440.0];
/// A game's least room ([`theme::GAME_ROOM`]) and up.
const GAME_WIDTHS: [f32; 6] = [1120.0, 1280.0, 1600.0, 1920.0, 2560.0, 3200.0];
const GAME_HEIGHTS: [f32; 3] = [760.0, 900.0, 1200.0];

pub(super) struct Harness {
    _directory: tempfile::TempDir,
    context: egui::Context,
    frame: eframe::Frame,
    pub(super) viewer: Viewer,
    size: Vec2,
    time: f64,
    events: Option<Sender<Event>>,
    _requests: Option<Receiver<Request>>,
    output: Option<egui::FullOutput>,
    /// The first start's question, drawn in place of the client while it is set.
    setup: Option<crate::setup_ui::SetupScreen>,
    /// The modifier keys held, as every frame's input has them.
    modifiers: egui::Modifiers,
}

/// A long line, as players write them, with a word too long for any line, a link and cards
/// named in double brackets.
const LONG_CHAT: &str = "Anyone up for a Commander game with precons only? No infinite combos \
    please, and no fast mana either, we want a long friendly game where everybody gets to play \
    their cards, [[Lightning Bolt]] included, and [[Our Market Research Shows That Players Like \
    Really Long Card Names So We Made This Card to Have the Absolute Longest Card Name Ever \
    Elemental]] too. Also: https://example.org/a/very/long/link/that/never/breaks/anywhere/at/all";

/// A chat line in other scripts, a card with a ligature and a link with a name in Japanese.
const WORLD_CHAT: &str = "你好世界！Привет, мир! Ἀθῆναι. [[Æther Vial]] är bäst,     se https://例え.テスト/パス/ünïcödé och [[Lim-Dûl's Vault]]. مرحبا بالعالم";

pub(super) const LONG_NAME: &str = "Our Market Research Shows That Players Like Really Long \
    Card Names So We Made This Card to Have the Absolute Longest Card Name Ever Elemental";

impl Harness {
    pub(super) fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path()).unwrap();
        let cards = directory.path().join("cards.json");
        std::fs::write(&cards, catalogue_lines()).unwrap();
        store.import_file(&cards).unwrap();
        for (name, cards) in [
            (
                "Burn",
                "4 [M10:146] Lightning Bolt\n20 [M10:230] Mountain\n",
            ),
            (
                "Elfball with a name long enough to fill the whole row of the deck list and more",
                "4 [M10:146] Lightning Bolt\n",
            ),
            ("Mono-white Weenie", "4 [M10:146] Lightning Bolt\n"),
            ("A deck of long names", &big_deck()),
        ] {
            let deck = crate::deck::Deck::parse(&format!("NAME:{name}\n{cards}"), "x").unwrap();
            store.save_deck(&deck, None).unwrap();
        }
        let appearance = Appearance {
            scale: 1.0,
            fit_window: false,
            download_pictures: false,
            effects: crate::effects::Effects::Off,
            ..Appearance::default()
        };
        store
            .save_setting(theme::APPEARANCE_SETTING, &appearance)
            .unwrap();
        store.save_setting(crate::update::SETTING, &false).unwrap();
        let context = egui::Context::default();
        context.enable_accesskit();
        theme::apply(&context, &appearance);
        let viewer = Viewer::new(directory.path().to_owned(), store, true).unwrap();
        Self {
            _directory: directory,
            context,
            frame: eframe::Frame::_new_kittest(),
            viewer,
            size: egui::vec2(1280.0, 800.0),
            time: 0.0,
            events: None,
            _requests: None,
            output: None,
            setup: None,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// One frame at the current size, with the input given.
    pub(super) fn run(&mut self, input: Vec<egui::Event>) {
        self.run_after(0.05, input);
    }

    /// One frame `seconds` after the last.
    fn run_after(&mut self, seconds: f64, input: Vec<egui::Event>) {
        self.time += seconds;
        // As eframe gives it: the window's pixels in points at the zoom the client set, the
        // screen's own scale 1.
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                self.size / self.context.zoom_factor(),
            )),
            time: Some(self.time),
            focused: true,
            events: input,
            modifiers: self.modifiers,
            ..Default::default()
        };
        raw.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            },
        );
        let (viewer, frame, setup) = (&mut self.viewer, &mut self.frame, &mut self.setup);
        let output = self.context.run(raw, |context| match setup {
            Some(setup) => {
                setup.show(context);
            }
            None => eframe::App::update(viewer, context, frame),
        });
        self.output = Some(output);
    }

    /// Frames enough for a change to settle: sizes measured, panels laid out.
    pub(super) fn settle(&mut self) {
        // A second apart, so fades are over.
        for _ in 0..4 {
            self.run_after(1.0, Vec::new());
        }
    }

    pub(super) fn resize(&mut self, size: Vec2) {
        self.size = size;
        self.settle();
    }

    /// The labelled widgets of the last frame, with their places.
    fn nodes(&self) -> Vec<(String, Rect, accesskit::NodeId, bool)> {
        let Some(update) = self
            .output
            .as_ref()
            .and_then(|output| output.platform_output.accesskit_update.as_ref())
        else {
            return Vec::new();
        };
        update
            .nodes
            .iter()
            .filter_map(|(id, node)| {
                let label = node.label().or(node.value())?.to_owned();
                let bounds = node.bounds()?;
                let rect = Rect::from_min_max(
                    Pos2::new(bounds.x0 as f32, bounds.y0 as f32),
                    Pos2::new(bounds.x1 as f32, bounds.y1 as f32),
                );
                Some((label, rect, *id, node.is_disabled()))
            })
            .collect()
    }

    /// Every label on screen, for finding what to click.
    pub(super) fn labels(&self) -> Vec<String> {
        let mut labels: Vec<_> = self.nodes().into_iter().map(|(text, ..)| text).collect();
        labels.sort();
        labels.dedup();
        labels
    }

    /// Clicks the widget labelled `label`, the first one found.
    pub(super) fn click(&mut self, label: &str) {
        let nodes = self.nodes();
        // Its part in sight: a widget scrolled out of its area can't be clicked.
        let visible = |id: accesskit::NodeId| {
            self.context.viewport(|viewport| {
                viewport
                    .prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, layer)| layer.iter())
                    .find(|widget| accesskit::NodeId(widget.id.value()) == id)
                    .map(|widget| widget.interact_rect)
                    .filter(|shown| shown.width() > 1.0 && shown.height() > 1.0)
            })
        };
        let Some((disabled, shown)) = nodes
            .iter()
            .filter(|(text, ..)| text == label)
            .find_map(|(_, _, id, disabled)| visible(*id).map(|shown| (*disabled, shown)))
        else {
            let mut labels: Vec<_> = nodes.into_iter().map(|(text, ..)| text).collect();
            labels.sort();
            panic!("nothing in sight labelled {label:?}; there are {labels:?}");
        };
        assert!(!disabled, "{label:?} is turned off");
        let at = shown.center();
        self.run(vec![egui::Event::PointerMoved(at)]);
        self.run(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        self.run(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        // Away again, so no tooltip covers what is checked.
        self.run(vec![egui::Event::PointerGone]);
        self.settle();
    }

    /// An event from the server, as the connection passes it on.
    pub(super) fn send(&mut self, event: Event) {
        self.events
            .as_ref()
            .expect("signed in")
            .send(event)
            .unwrap();
        self.settle();
    }

    /// Sends an event and draws one frame, the clock hardly moved, for timing a notice.
    fn send_now(&mut self, event: Event) {
        self.events
            .as_ref()
            .expect("signed in")
            .send(event)
            .unwrap();
        self.run(Vec::new());
    }

    /// Signs in to a lobby full of tables, players and chat.
    pub(super) fn sign_in(&mut self) {
        let (session, events, requests) = Session::detached();
        self.viewer.lobby.sign_in_detached(
            session,
            "xmage.example.org:17171",
            "A guest with a rather long name",
        );
        self.events = Some(events);
        self._requests = Some(requests);
        self.send(Event::Connected(snapshot()));
        self.send(Event::LobbyChatReady(true));
        for index in 0..40 {
            let message = match index % 4 {
                0 => LONG_CHAT.to_owned(),
                1 => "gg".to_owned(),
                2 => WORLD_CHAT.to_owned(),
                _ => "x".repeat(140),
            };
            self.send(Event::LobbyChat(ChatEvent {
                room: Uuid::nil(),
                message_id: index,
                kind: "TALK".into(),
                sender: format!("Player number {index} with a long name"),
                message,
                time: None,
                turn: None,
                colour: None,
                sound: None,
            }));
        }
        self.send(Event::Players(RoomRoster {
            players: (0..60)
                .map(|index| RoomPlayer {
                    name: format!("Somebody{index}WithAVeryLongUserNameIndeed"),
                    flag: "se".into(),
                    activity: "Playing 3 games: Commander, Two Player Duel, Freeform".into(),
                    match_history: "Matches: 1234 (Quit: 5%)".into(),
                    tournament_history: "Tourneys: 56 (Quit: 0%)".into(),
                    constructed_rating: 1500 + index,
                    limited_rating: 1400 + index,
                    match_quit_ratio: 5,
                    tournament_quit_ratio: 0,
                    ping: "0.4 secs".into(),
                })
                .collect(),
            active_games: 12,
            game_threads: 14,
            most_games: 200,
        }));
        self.send(Event::History(
            (0..30)
                .map(|index| crate::lobby::FinishedMatch {
                    name: format!("Match {index}: {LONG_NAME}"),
                    mode: "Two Player Duel".into(),
                    format: "Constructed - Commander / Elder Dragon Highlander".into(),
                    players: "Somebody0WithAVeryLongUserNameIndeed, Computer - mad".into(),
                    result: "Somebody0WithAVeryLongUserNameIndeed won 2 - 1".into(),
                    rated: index % 2 == 0,
                    start: Some(1_765_000_000_000),
                    end: Some(1_765_000_000_000 + 1_234_000),
                })
                .collect(),
        ));
        self.send(Event::Promotions(vec![
            format!("Welcome to the server! Read the rules at https://xmage.example.org/a/very/long/path/to/the/rules/page.html {LONG_NAME}"),
            "Second message".into(),
        ]));
    }

    /// What is cut in the last frame: text past the area it is drawn in or the window, text
    /// out past the window's bottom where nothing scrolls, and controls cut at the side.
    pub(super) fn problems(&self) -> Vec<String> {
        let output = self.output.as_ref().expect("a frame");
        // The window in points at the zoom shown: a game in a small window shows smaller to
        // fit, so its points reach past the window's size.
        let screen = self.context.input(|input| input.content_rect());
        let mut problems = Vec::new();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        for clipped in &output.shapes {
            let clip = clipped.clip_rect.intersect(screen);
            let mut texts = Vec::new();
            collect_text(&clipped.shape, &mut texts);
            for (rect, text) in texts {
                if rect.width() <= 0.5 || text.trim().is_empty() {
                    continue;
                }
                let shown: String = text.chars().take(60).collect();
                // Wholly scrolled out of an area is fine; partly out at the side is cut.
                let overlaps_vertically = rect.max.y > clip.min.y && rect.min.y < clip.max.y;
                if overlaps_vertically
                    && (rect.max.x > clip.max.x + 1.0 || rect.min.x < clip.min.x - 1.0)
                {
                    problems.push(format!(
                        "text cut at the side: {shown:?} spans x {:.0}..{:.0}, its area {:.0}..{:.0}",
                        rect.min.x, rect.max.x, clip.min.x, clip.max.x
                    ));
                }
                // An area reaching the window's bottom scrolls nothing: text past it is lost.
                if clipped.clip_rect.max.y >= screen.max.y - 1.0 && rect.max.y > screen.max.y + 1.0
                {
                    problems.push(format!(
                        "text past the window's bottom: {shown:?} at y {:.0}..{:.0}, its area to {:.0} of {:.0}",
                        rect.min.y, rect.max.y, clipped.clip_rect.max.y, screen.max.y
                    ));
                }
            }
        }
        // Widgets cut at the side by the area they are in, or out of it altogether: a widget's
        // shown part is its place within its area, worked out a direction at a time, so one
        // only scrolled out of sight above or below still shows its whole width.
        let labels: HashMap<accesskit::NodeId, String> = self
            .nodes()
            .into_iter()
            .map(|(label, _, id, _)| (id, label))
            .collect();
        self.context.viewport(|viewport| {
            for (_, layer) in viewport.prev_pass.widgets.layers() {
                for widget in layer {
                    let rect = widget.rect;
                    if !rect.is_finite() || rect.width() <= 0.5 || rect.height() <= 0.5 {
                        continue;
                    }
                    let shown = widget.interact_rect;
                    let cut = shown.width() < rect.width() - 1.0;
                    let off = rect.max.x > screen.max.x + 1.0 || rect.min.x < screen.min.x - 1.0;
                    if cut || off {
                        // Unnamed, it is told by the first text drawn in it.
                        let label = labels
                            .get(&accesskit::NodeId(widget.id.value()))
                            .cloned()
                            .or_else(|| {
                                texts
                                    .iter()
                                    .find(|(place, _)| rect.contains_rect(*place))
                                    .map(|(_, text)| format!("(holding) {text}"))
                            })
                            .unwrap_or_else(|| format!("{:?}", widget.id));
                        let label: String = label.chars().take(60).collect();
                        problems.push(format!(
                            "widget cut at the side: {label:?} spans x {:.0}..{:.0}, shown {:.0}..{:.0}",
                            rect.min.x, rect.max.x, shown.min.x, shown.max.x
                        ));
                    }
                }
            }
        });
        // A field's label left at the end of a row, its field begun on the next.
        let widgets: Vec<Rect> = self.context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, layer)| layer.iter().map(|widget| widget.rect))
                .filter(|rect| rect.is_finite() && rect.width() > 0.5)
                .collect()
        });
        for (rect, text) in &texts {
            if FIELD_LABELS.contains(&text.as_str())
                && !widgets.iter().any(|widget| {
                    // A field starts soon after its label (a filter group's toggles after its
                    // name's column) and is about a row high: a scroll bar or a panel
                    // reaching past the row isn't one.
                    (rect.max.x - 1.0..=rect.max.x + 80.0).contains(&widget.min.x)
                        && widget.height() < 60.0
                        && widget.min.y <= rect.center().y
                        && widget.max.y >= rect.center().y
                })
            {
                problems.push(format!(
                    "a label parted from its field: {text:?} ends its row at y {:.0}",
                    rect.center().y
                ));
            }
        }
        problems.sort();
        problems.dedup();
        problems
    }

    /// The state drawn at every size given, each problem with the size it showed at.
    pub(super) fn sweep_sizes(
        &mut self,
        name: &str,
        widths: &[f32],
        heights: &[f32],
    ) -> Vec<String> {
        let mut found = Vec::new();
        // SWEEP_QUICK=1 tries the smallest size only, for a quick look while fixing.
        let quick = std::env::var_os("SWEEP_QUICK").is_some();
        let (widths, heights) = if quick {
            (&widths[..1], &heights[..1])
        } else {
            (widths, heights)
        };
        for &height in heights {
            for &width in widths {
                self.resize(egui::vec2(width, height));
                for problem in self.problems() {
                    found.push(format!("{name} at {width} × {height}: {problem}"));
                }
            }
        }
        // Back to a common size, so the next state starts from a known place.
        self.resize(egui::vec2(1280.0, 800.0));
        found
    }

    pub(super) fn sweep(&mut self, name: &str) -> Vec<String> {
        self.sweep_sizes(name, &WIDTHS, &HEIGHTS)
    }

    pub(super) fn sweep_game(&mut self, name: &str) -> Vec<String> {
        self.sweep_sizes(name, &GAME_WIDTHS, &GAME_HEIGHTS)
    }
}

/// Labels each followed by their field on the same row, wherever they appear.
const FIELD_LABELS: [&str; 12] = [
    "Deck name",
    "Author",
    "Copies",
    "Creatures",
    "Other spells",
    "Seats",
    "Swiss rounds",
    "Deck-building time",
    "Pick timer",
    "Skill",
    "Add basic lands",
    "Computer 1",
];

fn collect_text(shape: &Shape, into: &mut Vec<(Rect, String)>) {
    match shape {
        Shape::Text(text) => {
            into.push((text.visual_bounding_rect(), text.galley.text().to_owned()))
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, into);
            }
        }
        _ => {}
    }
}

fn snapshot() -> LobbySnapshot {
    let mode = |name: &str, min, max| Mode {
        name: name.into(),
        min_seats: min,
        max_seats: max,
        use_attack: max > 2,
        use_range: max > 2,
    };
    let tournament = |name: &str, limited, draft| TournamentMode {
        name: name.into(),
        min_seats: 2,
        max_seats: 16,
        boosters: if limited { 3 } else { 0 },
        limited,
        draft,
        cube: false,
        jumpstart: false,
        elimination: true,
        pool: None,
    };
    LobbySnapshot {
        tables: (0..40)
            .map(|index| Table {
                id: Uuid::from_u128(1000 + index),
                tournament: index % 5 == 0,
                limited: index % 4 == 0,
                passworded: index % 3 == 0,
                spectators: true,
                controller: format!("Somebody{index}WithAVeryLongUserNameIndeed"),
                name: format!("Table {index}: {LONG_NAME}"),
                state: if index % 2 == 0 { "WAITING" } else { "DUELING" }.into(),
                occupied_seats: 1,
                total_seats: 4,
                game_mode: "Commander Free For All".into(),
                deck_format: "Constructed - Commander / Elder Dragon Highlander".into(),
                rated: index % 2 == 0,
                skill: "SERIOUS".into(),
                quit_ratio: "30%".into(),
                minimum_rating: "1500".into(),
                info: "Wins: 2, Mulligan: Vancouver, Time: 20 Minutes, Buffer: 30 Seconds, SP, Rng: All".into(),
                info_full: "Wins required: 2 (Best of 3)\nSeats: 1/4\nSpectators allowed (SP)".into(),
                state_text: if index % 2 == 0 {
                    "Waiting for players (1/4)"
                } else {
                    "Dueling Round: 2"
                }
                .into(),
                created: Some(1_765_000_000_000 + index as i64 * 60_000),
            })
            .collect(),
        game_modes: vec![
            mode("Two Player Duel", 2, 2),
            mode("Free For All", 3, 10),
            mode("Commander Free For All", 3, 10),
            mode("Brawl Two Player Duel", 2, 2),
        ],
        tournament_modes: vec![
            tournament("Booster Draft Elimination (Cube)", true, true),
            tournament("Sealed Elimination", true, false),
            tournament("Constructed Elimination", false, false),
        ],
        cubes: vec!["MTGO Vintage Cube".into(), "Legacy Cube (600 cards)".into()],
        deck_formats: vec![
            "Constructed - Standard".into(),
            "Constructed - Vintage".into(),
            "Constructed - Commander / Elder Dragon Highlander".into(),
            "Limited".into(),
        ],
        computer_kinds: vec![ComputerKind::Mad, ComputerKind::MonteCarlo],
        draft_bot_available: true,
        test_mode: true,
    }
}

/// A deck full of long names, main deck and sideboard.
fn big_deck() -> String {
    let mut lines = vec![
        format!("4 [UNF:999] {LONG_NAME}"),
        "20 [M10:230] Mountain".to_owned(),
    ];
    for index in 0..30 {
        lines.push(format!(
            "1 [MH2:{index}] Asmoranomardicadaistinaculdacar the {index}th"
        ));
    }
    for index in 30..45 {
        lines.push(format!(
            "SB: 1 [MH2:{index}] Asmoranomardicadaistinaculdacar the {index}th"
        ));
    }
    lines.join("\n") + "\n"
}

/// Cards for the catalogue and the decks, in Scryfall's lines, long names among them.
fn catalogue_lines() -> String {
    let card = |id: u32, name: &str, set: &str, number: &str, type_line: &str, text: &str| {
        serde_json::json!({
            "id": format!("00000000-0000-0000-0000-{id:012}"), "name": name, "set": set,
            "set_name": "Magic 2010 with a long set name", "collector_number": number,
            "layout": "normal", "type_line": type_line, "oracle_text": text,
            "mana_cost": "{R}", "cmc": 1.0, "rarity": "common", "colors": ["R"],
            "released_at": "2009-07-17",
        })
        .to_string()
    };
    let mut lines = vec![
        card(
            1,
            "Lightning Bolt",
            "m10",
            "146",
            "Instant",
            "Lightning Bolt deals 3 damage to any target.",
        ),
        card(
            2,
            "Mountain",
            "m10",
            "230",
            "Basic Land — Mountain",
            "({T}: Add {R}.)",
        ),
        card(
            3,
            LONG_NAME,
            "unf",
            "999",
            "Creature — Elemental",
            &LONG_CHAT.repeat(3),
        ),
    ];
    for index in 0..60 {
        lines.push(card(
            100 + index,
            &format!("Asmoranomardicadaistinaculdacar the {index}th"),
            "mh2",
            &index.to_string(),
            "Legendary Creature — Human Wizard Warlock Shaman",
            "As long as you've discarded a card this turn, you may pay {B/R} to cast this spell.",
        ));
    }
    lines.join("\n")
}

/// Fails with every problem found, grouped so the list reads.
fn report(found: Vec<String>) {
    assert!(
        found.is_empty(),
        "{} cut:\n{}",
        found.len(),
        found.join("\n")
    );
}

impl Harness {
    /// Clicks the first widget whose label starts with `label`.
    pub(super) fn click_starting(&mut self, label: &str) {
        let found = self
            .labels()
            .into_iter()
            .find(|text| text.starts_with(label))
            .unwrap_or_else(|| panic!("nothing starts with {label:?}: {:?}", self.labels()));
        self.click(&found);
    }

    /// Closes whatever dialog is open: Escape, then its Cancel or Close where it has one.
    pub(super) fn close_dialog(&mut self) {
        self.key(egui::Key::Escape);
        for label in ["Cancel", "Close"] {
            if self.labels().iter().any(|text| text == label) {
                self.click(label);
                return;
            }
        }
    }

    /// Frames until a widget labelled `label` shows, for work done on another thread; at most
    /// ten seconds.
    pub(super) fn wait_for(&mut self, label: &str) {
        for _ in 0..200 {
            if self.labels().iter().any(|text| text == label) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            self.run(Vec::new());
        }
        panic!("{label:?} never showed");
    }

    /// Right-clicks the first widget in sight whose label starts with `label`.
    pub(super) fn right_click_starting(&mut self, label: &str) {
        let found = self
            .labels()
            .into_iter()
            .find(|text| text.starts_with(label))
            .unwrap_or_else(|| panic!("nothing starts with {label:?}"));
        let nodes = self.nodes();
        let (_, rect, ..) = nodes
            .iter()
            .find(|(text, ..)| *text == found)
            .expect("its node");
        let at = rect.center();
        self.run(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.run(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        self.run(vec![egui::Event::PointerGone]);
        self.settle();
    }

    pub(super) fn key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            self.run(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        self.settle();
    }

    /// Where the first widget labelled `label` is.
    fn rect_of(&self, label: &str) -> Rect {
        self.nodes()
            .into_iter()
            .find(|(text, ..)| text == label)
            .unwrap_or_else(|| panic!("no {label:?}: {:?}", self.labels()))
            .1
    }

    fn shows(&self, start: &str) -> bool {
        self.labels().iter().any(|text| text.starts_with(start))
    }

    /// Opens what `open` names, sweeps it, and closes it with Escape or the label given.
    fn sweep_opened(&mut self, name: &str, open: &str, close: Option<&str>) -> Vec<String> {
        eprintln!("opening {name}");
        self.click_starting(open);
        let found = self.sweep(name);
        match close {
            Some(label) => self.click_starting(label),
            None => self.key(egui::Key::Escape),
        }
        found
    }
}

#[test]
fn the_lobby_fits_every_window() {
    let mut harness = Harness::new();
    let mut found = Vec::new();
    harness.settle();
    found.extend(harness.sweep("connection screen"));
    found.extend(harness.sweep_opened("Create account", "Create account", Some("Close")));
    found.extend(harness.sweep_opened("Reset password", "Reset password", Some("Close")));
    harness.click("Another server");
    found.extend(harness.sweep("connection screen, another server"));
    harness.sign_in();
    found.extend(harness.sweep("lobby: Tables"));
    harness.click("Filters");
    found.extend(harness.sweep("lobby: Tables with the filters"));
    harness.click("Filters");
    found.extend(harness.sweep_opened("Create match", "Create match", Some("Cancel")));
    // The server turning a table down: its words in the dialog's own strip.
    harness.click_starting("Create match");
    harness.send(Event::Rejected(format!("XMage refused: {LONG_CHAT}")));
    assert!(
        harness.shows("XMage refused") && harness.shows("Cancel"),
        "the refusal shows in the open dialog"
    );
    found.extend(harness.sweep("Create match, turned down"));
    harness.close_dialog();
    found.extend(harness.sweep_opened("Create tournament", "Create tournament", Some("Cancel")));
    found.extend(harness.sweep_opened("Join a table", "Join", Some("Cancel")));
    found.extend(harness.sweep_opened("Join from invite", "Join from invite", None));
    harness.click("Chat and players");
    found.extend(harness.sweep("lobby: Chat and players"));
    harness.click("Match history");
    found.extend(harness.sweep("lobby: Match history"));
    // A notice over the lobby, and an error, which stays.
    harness.send(Event::Notice(format!("XMage says: {LONG_CHAT}")));
    harness.click("Tables");
    found.extend(harness.sweep_sizes("lobby with a notice", &WIDTHS[..1], &HEIGHTS[..1]));
    harness.send(Event::Rejected(format!("XMage refused: {LONG_CHAT}")));
    harness.close_dialog();
    found.extend(harness.sweep("lobby with an error"));
    // The waiting room of a table you made, full of players with long names.
    let table = Uuid::from_u128(1000);
    harness.send(Event::Joined {
        seat: crate::wire::JoinedTable {
            room: Uuid::nil(),
            table,
            message_id: 1,
            tournament: false,
        },
        owner: true,
        chat_enabled: true,
    });
    let mut seated = snapshot().tables.remove(0);
    seated.total_seats = 10;
    seated.occupied_seats = 8;
    harness.send(Event::Seats(crate::lobby::WaitingTable {
        table: seated,
        players: (0..10)
            .map(|index| (index < 8).then(|| format!("Seated{index}WithAVeryLongUserNameIndeed")))
            .collect(),
        flags: vec!["se".into(); 10],
        seats: vec![
            crate::lobby::SeatFacts {
                rating: 1512,
                kind: "Human".into(),
                history: "Matches: 120 (Won: 70, Lost: 50, Quit: 0) Tourneys: 9".into(),
            };
            10
        ],
    }));
    for index in 0..20 {
        harness.send(Event::TableChat(
            table,
            ChatEvent {
                room: Uuid::nil(),
                message_id: index,
                kind: "TALK".into(),
                sender: format!("Seated{index}WithAVeryLongUserNameIndeed"),
                message: LONG_CHAT.into(),
                time: None,
                turn: None,
                colour: None,
                sound: None,
            },
        ));
    }
    found.extend(harness.sweep("waiting room"));
    // Another's table, where you only sit and wait.
    let theirs = Uuid::from_u128(1001);
    harness.send(Event::Joined {
        seat: crate::wire::JoinedTable {
            room: Uuid::nil(),
            table: theirs,
            message_id: 2,
            tournament: false,
        },
        owner: false,
        chat_enabled: true,
    });
    let mut other_table = snapshot().tables.remove(1);
    other_table.id = theirs;
    harness.send(Event::Seats(crate::lobby::WaitingTable {
        table: other_table,
        players: vec![
            Some("TheOwnerWithAVeryLongUserNameIndeed".into()),
            Some("You with a rather long name".into()),
        ],
        flags: vec!["se".into(); 2],
        seats: Vec::new(),
    }));
    if std::env::var_os("SWEEP_LABELS").is_some() {
        eprintln!("LABELS waiting as a guest: {:?}", harness.labels());
    }
    found.extend(harness.sweep("waiting room, another's table"));
    // The connection lost.
    harness.send(Event::ConnectionLost(format!(
        "The connection was lost: {LONG_CHAT}"
    )));
    found.extend(harness.sweep("connection lost"));
    report(found);
}

/// The texts drawn in the last frame, with their places.
fn drawn_texts(harness: &Harness) -> Vec<(Rect, String)> {
    let mut texts = Vec::new();
    for clipped in &harness.output.as_ref().expect("a frame").shapes {
        collect_text(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn a_chat_card_stays_shown_while_hovered() {
    // Seen on 2026-12-08 on a Mac in the smallest window: the card shown for a name in the
    // chat came up faint and went at the least move, as it covered the pointer. A long name
    // and a short one: a card of little text is narrower unless held at a preview's width.
    for card in ["Asmoranomardicadaistinaculdacar the 0th", "Mountain"] {
        card_stays_shown_while_hovered(card);
    }
}

fn card_stays_shown_while_hovered(card: &str) {
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.click("Chat and players");
    harness.resize(egui::vec2(760.0, 760.0));
    harness.send(Event::LobbyChat(ChatEvent {
        room: Uuid::nil(),
        message_id: 100,
        kind: "TALK".into(),
        sender: "gamma".into(),
        message: format!("[[{card}]]"),
        time: None,
        turn: None,
        colour: None,
        sound: None,
    }));
    harness.settle();
    let (place, _) = drawn_texts(&harness)
        .into_iter()
        .rfind(|(_, text)| text.ends_with(card))
        .expect("the card's name in the chat");
    // Over the name, just inside its end, then along it towards its start; the card shows to
    // the pointer's left there, where it grows towards the pointer.
    let mut at = place.right_center() - egui::vec2(8.0, 0.0);
    harness.run(vec![egui::Event::PointerMoved(at)]);
    // Past the hover delay, then every frame, with the pointer resting and moving along it.
    harness.run_after(1.0, Vec::new());
    let mut width = None;
    for frame in 0..40 {
        if frame % 4 == 0 {
            // Checked on the frame of the move too: the card stays while the pointer moves.
            at.x -= 3.0;
            harness.run(vec![egui::Event::PointerMoved(at)]);
        } else {
            harness.run(Vec::new());
        }
        assert!(
            drawn_texts(&harness)
                .iter()
                .any(|(_, text)| text == "Click to keep it open."),
            "{card}, frame {frame}, the pointer at {at:?}: the card isn't shown"
        );
        // Never over the pointer, which would take the hover from the name, and as wide from
        // the first frame as with a picture, so one that comes doesn't widen it over the
        // pointer.
        let shown = harness.context.memory(|memory| {
            memory
                .areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|layer| layer.order == egui::Order::Tooltip)
                .find_map(|layer| memory.area_rect(layer.id))
        });
        let shown = shown.expect("the card's area");
        assert!(
            !shown.contains(at),
            "{card}, frame {frame}: the card {shown:?} is over the pointer at {at:?}"
        );
        assert!(
            (crate::game_ui::preview_width()..=crate::game_ui::preview_width() + 30.0)
                .contains(&shown.width()),
            "{card}, frame {frame}: the card {shown:?} isn't a preview's width"
        );
        assert_eq!(*width.get_or_insert(shown.width()), shown.width());
    }
}

/// A notice keeps its strip's space, so nothing under it moves as it comes and goes; it goes
/// after ten seconds, given again it starts its time afresh, and an error stays until closed.
#[test]
fn a_server_message_stays_until_closed() {
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.send_now(Event::ServerMessage {
        title: "Server message".into(),
        message: "The server restarts in 5 minutes.".into(),
    });
    assert!(harness.shows("The server restarts in 5 minutes."));
    harness.run_after(30.0, Vec::new());
    harness.run(Vec::new());
    assert!(
        harness.shows("The server restarts in 5 minutes."),
        "still shown after half a minute"
    );
    harness.click("OK");
    harness.run(Vec::new());
    assert!(!harness.shows("The server restarts in 5 minutes."));
}

#[test]
fn notices_keep_their_place_and_their_time() {
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.click("Tables");
    let before = harness.rect_of("Create match");
    harness.send_now(Event::Notice("Somebody joined your table.".into()));
    assert!(harness.shows("Somebody joined your table."));
    assert_eq!(
        harness.rect_of("Create match"),
        before,
        "the notice moved the lobby"
    );
    harness.run_after(8.0, Vec::new());
    // The same words again, two seconds before the first ones would go.
    harness.send_now(Event::Notice("Somebody joined your table.".into()));
    assert!(harness.shows("Somebody joined your table."));
    // A frame to draw what is left once a notice is over.
    harness.run_after(4.0, Vec::new());
    harness.run(Vec::new());
    assert!(
        harness.shows("Somebody joined your table."),
        "given again, it starts afresh"
    );
    harness.run_after(6.5, Vec::new());
    harness.run(Vec::new());
    assert!(
        !harness.shows("Somebody joined your table."),
        "gone after ten seconds"
    );
    assert_eq!(
        harness.rect_of("Create match"),
        before,
        "its going moved the lobby"
    );
    // An error stays until its × is clicked.
    harness.send(Event::Rejected("The deck isn't valid.".into()));
    harness.run_after(60.0, Vec::new());
    harness.run(Vec::new());
    assert!(harness.shows("The deck isn't valid."), "an error stays");
    assert_eq!(
        harness.rect_of("Create match"),
        before,
        "the error moved the lobby"
    );
    harness.click("×");
    assert!(!harness.shows("The deck isn't valid."), "closed with its ×");
    assert_eq!(
        harness.rect_of("Create match"),
        before,
        "closing it moved the lobby"
    );
    // In a dialog, over the lobby's emptied strip, information goes after its ten seconds too.
    harness.click_starting("Create match");
    harness.send_now(Event::Notice("Somebody left your table.".into()));
    assert!(
        harness.shows("Somebody left your table."),
        "shown in the dialog"
    );
    harness.run_after(10.5, Vec::new());
    harness.run(Vec::new());
    assert!(
        !harness.shows("Somebody left your table."),
        "gone from the dialog"
    );
    harness.close_dialog();
}

/// A game in progress: crowded battlefields, a full hand, the stack, long names everywhere.
fn crowded_view(me: Uuid, other: Uuid) -> std::sync::Arc<crate::game::GameView> {
    use crate::game::{GameCard, GamePlayer, GameView};
    let card = |id: u128, name: &str, types: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        art_name: name.into(),
        set: "MH2".into(),
        number: "1".into(),
        mana: "{2}{B}{R}".into(),
        types: types.into(),
        type_line: "Legendary Creature — Human Wizard Warlock Shaman".into(),
        rules: LONG_CHAT.into(),
        stats: "4/4".into(),
        counters: vec![("+1/+1".into(), 3)],
        ..GameCard::default()
    };
    let battlefield = |start: u128, controller: &str| -> Vec<GameCard> {
        (0..24)
            .map(|index| {
                let mut permanent = if index % 3 == 0 {
                    card(start + index, "Mountain", "LAND")
                } else {
                    card(start + index, LONG_NAME, "CREATURE")
                };
                permanent.controller = controller.into();
                permanent.tapped = index % 4 == 0;
                permanent
            })
            .collect()
    };
    let player = |id: Uuid, name: &str, start: u128| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        library_count: 53,
        hand_count: 7,
        battlefield: battlefield(start, name),
        graveyard: (0..12)
            .map(|index| card(start + 100 + index, LONG_NAME, "INSTANT"))
            .collect(),
        exile: (0..5)
            .map(|index| card(start + 200 + index, LONG_NAME, "SORCERY"))
            .collect(),
        mana: [1, 2, 3, 4, 5, 6],
        clock: 1200,
        counters: vec![("poison".into(), 3), ("energy".into(), 12)],
        designations: vec!["City's Blessing".into()],
        flag: "se".into(),
        ..GamePlayer::default()
    };
    std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 12,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "You with a rather long name".into(),
        priority_player: "You with a rather long name".into(),
        hand: (0..12)
            .map(|index| card(5000 + index, LONG_NAME, "CREATURE"))
            .collect(),
        players: vec![
            player(me, "You with a rather long name", 1000),
            player(other, "Opponent0WithAVeryLongUserNameIndeed", 2000),
        ],
        stack: (0..4)
            .map(|index| card(6000 + index, LONG_NAME, "INSTANT"))
            .collect(),
        ..GameView::default()
    })
}

#[test]
fn a_game_fits_every_window() {
    use crate::game::{Amount, Choice, ChoiceItem, GameEvent, GamePrompt, GameUpdate};
    let mut harness = Harness::new();
    let mut found = Vec::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some(format!("Table 0: {LONG_NAME}")),
    });
    let view = crowded_view(me, other);
    let mut message_id = 0;
    let mut update = |harness: &mut Harness, kind: GameUpdate| {
        message_id += 1;
        harness.send(Event::Game(GameEvent {
            game,
            message_id,
            view: view.clone(),
            kind,
            links: Vec::new(),
        }));
    };
    update(&mut harness, GameUpdate::Init);
    for index in 0..30 {
        harness.send(Event::GameChat(
            game,
            ChatEvent {
                room: Uuid::nil(),
                message_id: index,
                kind: if index % 2 == 0 { "TALK" } else { "GAME" }.into(),
                sender: "Opponent0WithAVeryLongUserNameIndeed".into(),
                message: LONG_CHAT.into(),
                time: None,
                turn: None,
                colour: None,
                sound: None,
            },
        ));
    }
    let long = || format!("{LONG_CHAT} {LONG_CHAT}");
    let cards = view.players[1].battlefield[..10].to_vec();
    let prompts = vec![
        ("mulligan", GamePrompt::Mulligan(long())),
        (
            "a question",
            GamePrompt::Question {
                message: long(),
                yes: "Yes, and do it again every time".into(),
                no: "No, never ask me this again".into(),
                auto_answer: Some(long()),
                original_id: Some(Uuid::from_u128(9)),
            },
        ),
        (
            "priority",
            GamePrompt::Select {
                message: long(),
                combat: None,
                special: Some("Play a land from the top of your library".into()),
            },
        ),
        (
            "targets",
            GamePrompt::Target {
                message: long(),
                targets: cards.iter().map(|card| card.id).collect(),
                chosen: Vec::new(),
                cards: cards.clone(),
                required: true,
            },
        ),
        (
            "a choice",
            GamePrompt::Choice(Choice {
                message: long(),
                message_links: Vec::new(),
                sub_message: long(),
                items: (0..40)
                    .map(|index| ChoiceItem {
                        key: index.to_string(),
                        label: format!("{index}: {LONG_NAME}"),
                        hint: None,
                    })
                    .collect(),
                required: true,
                search: true,
                special: None,
            }),
        ),
        (
            "abilities",
            GamePrompt::Ability {
                message: long(),
                object: None,
                choices: (0..8)
                    .map(|index| (Uuid::from_u128(9000 + index), long()))
                    .collect(),
            },
        ),
        (
            "piles",
            GamePrompt::Pile {
                message: long(),
                piles: [cards[..5].to_vec(), cards[5..].to_vec()],
            },
        ),
        (
            "an amount",
            GamePrompt::Amount {
                message: long(),
                range: Amount {
                    label: long(),
                    min: 0,
                    max: 20,
                    initial: 0,
                },
            },
        ),
        (
            "amounts",
            GamePrompt::MultiAmount {
                range: Amount {
                    label: long(),
                    min: 0,
                    max: 10,
                    initial: 0,
                },
                amounts: (0..6)
                    .map(|_| Amount {
                        label: LONG_NAME.into(),
                        min: 0,
                        max: 10,
                        initial: 0,
                    })
                    .collect(),
                title: long(),
                header: long(),
                can_cancel: true,
            },
        ),
        (
            "add mana",
            GamePrompt::MultiAmount {
                range: Amount {
                    label: String::new(),
                    min: 3,
                    max: 3,
                    initial: 0,
                },
                amounts: ["W", "U", "B", "R", "G"]
                    .map(|colour| Amount {
                        label: colour.into(),
                        min: 0,
                        max: 3,
                        initial: 0,
                    })
                    .to_vec(),
                title: "Add mana".into(),
                header: String::new(),
                can_cancel: false,
            },
        ),
        ("another prompt", GamePrompt::Other(long())),
        (
            "starting player",
            GamePrompt::StartingPlayer(vec![me, other]),
        ),
    ];
    for (name, prompt) in prompts {
        update(&mut harness, GameUpdate::Prompt(prompt));
        if std::env::var_os("SWEEP_LABELS").is_some() {
            eprintln!("LABELS {name}: {:?}", harness.labels());
        }
        found.extend(harness.sweep_game(&format!("game: {name}")));
    }
    update(&mut harness, GameUpdate::Status(long()));
    found.extend(harness.sweep_game("game: a status"));
    // The game's panels and menus, each opened and closed again.
    for open in [
        "Emotes",
        "Game actions",
        "Auto-pass",
        "Mechanics · 3",
        "Graveyard 12",
        "Exile 5",
    ] {
        harness.click(open);
        if std::env::var_os("SWEEP_LABELS").is_some() {
            eprintln!("LABELS {open}: {:?}", harness.labels());
        }
        found.extend(harness.sweep_game(&format!("game: {open}")));
        harness.close_dialog();
    }
    // The dialogs behind the Game actions menu: conceding, leaving, and the phase stops.
    for (menu, item) in [
        (Some("Game actions"), "Concede game"),
        (Some("Game actions"), "Leave match…"),
        (None, "Phase stops"),
    ] {
        if let Some(menu) = menu {
            harness.click(menu);
        }
        harness.click(item);
        if std::env::var_os("SWEEP_LABELS").is_some() {
            eprintln!("LABELS {item}: {:?}", harness.labels());
        }
        found.extend(harness.sweep_game(&format!("game: {item}")));
        harness.close_dialog();
    }
    // Back over the game's steps, with Save replay…: a turn later gives a step to go back to.
    let mut later = (*view).clone();
    later.turn += 1;
    let later = std::sync::Arc::new(later);
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1000,
        view: later,
        kind: GameUpdate::View,
        links: Vec::new(),
    }));
    harness.click("Rewind");
    found.extend(harness.sweep_game("game: rewinding"));
    harness.click("Back to the game");
    for open in ["Game log", "Chat and log"] {
        harness.click(open);
        found.extend(harness.sweep_game(&format!("game: {open}")));
    }
    // The keyboard shortcuts list, opened with F1.
    harness.key(egui::Key::F1);
    assert!(harness.shows("Keyboard shortcuts"), "F1 opens the list");
    found.extend(harness.sweep_game("game: the keyboard shortcuts"));
    harness.close_dialog();
    // A card's inspector, opened with a right-click.
    harness.right_click_starting("Our Market Research");
    found.extend(harness.sweep_game("game: the card inspector"));
    harness.close_dialog();
    harness.send(Event::Request(crate::wire::UserRequest {
        game,
        message_id: 99,
        title: long(),
        requester: "Opponent0WithAVeryLongUserNameIndeed".into(),
        message: long(),
        buttons: vec![
            ("Accept the request and show the hand".into(), None),
            ("Refuse".into(), None),
        ],
    }));
    if std::env::var_os("SWEEP_LABELS").is_some() {
        eprintln!("LABELS a request: {:?}", harness.labels());
    }
    found.extend(harness.sweep_game("game: a request"));
    harness.send(Event::GameResult(crate::game::GameResult {
        game,
        won: false,
        game_info: long(),
        match_info: long(),
        additional_info: long(),
        wins: 1,
        wins_needed: 2,
        duration: Some(std::time::Duration::from_secs(1800)),
        game_times: Some((1_765_000_000_000, 1_765_001_800_000)),
        match_times: Some((1_765_000_000_000, 1_765_003_600_000)),
        score: format!("You with a rather long name: 1 - {LONG_NAME}: 1"),
        game_type: "Two Player Duel".into(),
        games_in_match: 2,
        players: vec![
            crate::game::ResultPlayer {
                name: "You with a rather long name".into(),
                life: 0,
                wins: 1,
                left: false,
                local: true,
            },
            crate::game::ResultPlayer {
                name: "Opponent0WithAVeryLongUserNameIndeed".into(),
                life: 20,
                wins: 1,
                left: false,
                local: false,
            },
        ],
    }));
    if std::env::var_os("SWEEP_LABELS").is_some() {
        eprintln!("LABELS the result: {:?}", harness.labels());
    }
    found.extend(harness.sweep_game("game: the result"));
    let deck =
        crate::deck::Deck::parse(&format!("NAME:Sideboarding\n{}", big_deck()), "x").unwrap();
    harness.send(Event::Sideboard {
        game,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(600),
        deck,
    });
    found.extend(harness.sweep("sideboarding"));
    harness.click("List");
    found.extend(harness.sweep("sideboarding as a list"));
    report(found);
}

#[test]
fn a_tournament_fits_every_window() {
    use crate::tournament::{
        DraftCard, DraftPick, DraftProgress, DraftStart, Pairing, PrintingRef, TournamentPlayer,
        TournamentStart, TournamentView,
    };
    let mut harness = Harness::new();
    let mut found = Vec::new();
    harness.settle();
    harness.sign_in();
    let (table, id, me) = (
        Uuid::from_u128(1000),
        Uuid::from_u128(500),
        Uuid::from_u128(1),
    );
    harness.send(Event::OpenTournament {
        start: TournamentStart {
            table,
            id,
            player: Some(me),
        },
        chat_enabled: true,
    });
    harness.send(Event::TournamentView(TournamentView {
        id,
        name: format!("Tournament: {LONG_NAME}"),
        mode: "Booster Draft Elimination (Cube)".into(),
        state: "Drafting".into(),
        info: LONG_CHAT.into(),
        watching_allowed: true,
        players: (0..16)
            .map(|index| TournamentPlayer {
                name: format!("Drafter{index}WithAVeryLongUserNameIndeed"),
                state: "Drafting (pick 3 of pack 1) and waiting".into(),
                points: 3,
                record: "2-1-0 (Won, Lost, Won)".into(),
                flag: "se".into(),
                history: "Matches: 1234 (Quit: 5%) Tourneys: 56 (Quit: 0%)".into(),
            })
            .collect(),
        pairings: (0..8)
            .map(|index| Pairing {
                round: 1,
                table: Some(Uuid::from_u128(800 + index)),
                state: "Dueling".into(),
                players: format!(
                    "Drafter{index}WithAVeryLongUserNameIndeed - Drafter{}WithAVeryLongUserNameIndeed",
                    index + 8
                ),
                result: "1-1 in game 3".into(),
            })
            .collect(),
        start: Some(1_765_000_000_000),
        end: None,
        step_elapsed: Some(std::time::Duration::from_secs(95)),
        construction_seconds: 1200,
        received: std::time::Instant::now(),
    }));
    for index in 0..20 {
        harness.send(Event::TournamentChat(ChatEvent {
            room: Uuid::nil(),
            message_id: index,
            kind: "TALK".into(),
            sender: format!("Drafter{index}WithAVeryLongUserNameIndeed"),
            message: LONG_CHAT.into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        }));
    }
    found.extend(harness.sweep("tournament standings"));
    harness.click("Close window");
    found.extend(harness.sweep("lobby beside a closed tournament"));
    harness.click("🏆 Tournament");
    assert!(
        harness.labels().iter().any(|label| label == "Close window"),
        "the tournament tab brings the screen back"
    );
    harness.send(Event::OpenDraft(DraftStart {
        table,
        id,
        player: me,
    }));
    let printing = |index: u32| DraftCard {
        id: Uuid::from_u128(7000 + u128::from(index)),
        printing: PrintingRef {
            set: "MH2".into(),
            number: index.to_string(),
        },
    };
    harness.send(Event::DraftProgress {
        view: DraftProgress {
            id,
            position: (1, 3),
            packs: vec!["MH2 - Modern Horizons 2".into(); 3],
            players: (0..8)
                .map(|index| format!("Drafter{index}WithAVeryLongUserNameIndeed"))
                .collect(),
            pick: Some(DraftPick {
                booster: (0..15).map(printing).collect(),
                picks: (15..45).map(printing).collect(),
                seconds: 60,
                picking: true,
                suggestions: Vec::new(),
            }),
        },
        deadline: None,
    });
    found.extend(harness.sweep("draft"));
    harness.resize(egui::vec2(
        WIDTHS[WIDTHS.len() - 1],
        HEIGHTS[HEIGHTS.len() - 1],
    ));
    harness.click("Cards");
    found.extend(harness.sweep("draft picks as cards"));
    harness.click("Piles");
    found.extend(harness.sweep("draft picks in piles"));
    let mut deck = crate::deck::Deck::new(format!("Draft deck: {LONG_NAME}"));
    for index in 0..45 {
        deck.add_printing(
            if index < 23 {
                crate::deck::Zone::Main
            } else {
                crate::deck::Zone::Sideboard
            },
            crate::deck::Entry {
                set_code: "MH2".into(),
                number: index.to_string(),
                name: format!("Asmoranomardicadaistinaculdacar the {index}th"),
                quantity: 1,
            },
        )
        .unwrap();
    }
    harness.send(Event::LimitedBuild {
        table,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(1200),
        deck,
        sideboarding: false,
    });
    found.extend(harness.sweep("deck building"));
    harness.click("List");
    found.extend(harness.sweep("deck building as a list"));
    report(found);
}

#[test]
fn the_catalogue_decks_and_preferences_fit_every_window() {
    let mut harness = Harness::new();
    let mut found = Vec::new();
    harness.settle();
    harness.viewer.screen = Screen::Catalogue;
    harness.settle();
    found.extend(harness.sweep("Card catalogue"));
    // The stock viewer's books of 3×3 and 4×4 cards, then back to cards that fit.
    for size in ["3x3", "4x4", "Fit"] {
        harness.click(size);
        found.extend(harness.sweep(&format!("Card catalogue as {size}")));
    }
    // Seen on 2026-12-08 on a Mac at the smallest window: the header left out Download
    // pictures… and the count; they go to a row of their own instead.
    for &width in &WIDTHS {
        harness.resize(egui::vec2(width, HEIGHTS[0]));
        for text in ["Download pictures…", "Refresh catalogue"] {
            assert!(
                harness.shows(text),
                "{text} at {width}: {:?}",
                harness.labels()
            );
        }
        assert!(
            harness
                .labels()
                .iter()
                .any(|label| label.ends_with("local printings")),
            "the count at {width}: {:?}",
            harness.labels()
        );
    }
    // A newer version linked in the header, and pictures downloading in the bar at the foot.
    harness.viewer.update = Some(crate::update::Release {
        version: "0.2.0-rc.99".into(),
        page: "https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.99".into(),
    });
    harness.viewer.download = Some(crate::picture_download::Download::under_way(98_765, 54_321));
    found.extend(harness.sweep("Card catalogue with an update and a download"));
    // An error over the catalogue stays in its strip, whatever its length.
    harness.viewer.notice.set((
        format!("Downloading pictures failed: {LONG_CHAT}"),
        theme::palette().danger,
        true,
    ));
    found.extend(harness.sweep("Card catalogue with an error"));
    harness.click_starting("Asmoranomardicadaistinaculdacar the 0th");
    found.extend(harness.sweep("Card catalogue, a card chosen"));
    // A card clicked in a chat, in its window over the screen.
    crate::chat_text::pin(&harness.context, "Asmoranomardicadaistinaculdacar the 0th");
    found.extend(harness.sweep("a card pinned from a chat"));
    crate::chat_text::unpin(&harness.context);
    harness.viewer.screen = Screen::Decks;
    harness.settle();
    found.extend(harness.sweep("Decks"));
    harness.viewer.screen = Screen::Preferences;
    harness.settle();
    for tab in ["Main", "Game", "Keys", "Sounds", "Cards and folders"] {
        harness.click(tab);
        if tab == "Cards and folders" {
            // The folders are measured on a thread of their own.
            harness.wait_for("Choose folder…");
        }
        found.extend(harness.sweep(&format!("Preferences: {tab}")));
    }
    report(found);
}

#[test]
fn the_deck_editor_fits_every_window() {
    let mut harness = Harness::new();
    let mut found = Vec::new();
    harness.settle();
    harness.viewer.screen = Screen::Decks;
    harness.settle();
    found.extend(harness.sweep("Edit deck"));
    for open in [
        "Import",
        "Export",
        "Generate…",
        "Lands…",
        "Test hand…",
        "Save as…",
        "Delete deck",
        "Sort",
        "Download pictures…",
    ] {
        harness.click(open);
        found.extend(harness.sweep(&format!("Edit deck: {open}")));
        if open == "Generate…" {
            // The random generator, with its distribution panel on.
            harness.click("Random deck");
            harness.click("Customize distribution");
            found.extend(harness.sweep("Edit deck: Generate…, Random deck"));
        }
        harness.close_dialog();
    }
    harness.click("List");
    found.extend(harness.sweep("Edit deck as a list"));
    harness.click("Filters");
    found.extend(harness.sweep("Edit deck, the catalogue's filters"));
    // The set row sits right under the Filters header (seen on 2026-12-09: a right-to-left
    // row took the panel's height and dropped the filters to the middle of a tall window).
    harness.resize(Vec2::new(1920.0, 1080.0));
    let (header, sets) = (harness.rect_of("Filters"), harness.rect_of("Sets…"));
    assert!(
        sets.top() > header.bottom() && sets.top() - header.bottom() < 30.0,
        "the Filters header at {header:?}, the set row at {sets:?}"
    );
    harness.click("Filters");
    harness.click("My decks");
    found.extend(harness.sweep("My decks"));
    harness.click("New deck");
    found.extend(harness.sweep("a new deck"));
    report(found);
}

#[test]
fn the_first_start_fits_every_window() {
    let mut harness = Harness::new();
    let mut found = Vec::new();
    // Files from before in a deep folder, and a catalogue gone missing from another.
    let deep: std::path::PathBuf = [
        "/home",
        "someone-with-a-long-user-name",
        "Games and other things I keep",
        "Magic the Gathering",
        "XMage Rust from before the folders came",
        "a folder with no end in sight",
    ]
    .iter()
    .collect();
    harness.setup = Some(crate::setup_ui::SetupScreen::new(
        Some(deep.clone()),
        Some(deep.join("missing")),
    ));
    harness.settle();
    found.extend(harness.sweep("first start, files from before"));
    harness.setup = Some(crate::setup_ui::SetupScreen::new(None, None));
    harness.settle();
    found.extend(harness.sweep("first start"));
    report(found);
}

#[test]
fn holding_alt_e_or_alt_s_shows_the_card_under_the_pointer_at_once() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let bears = GameCard {
        id: Uuid::from_u128(500),
        name: "Grizzly Bears".into(),
        art_name: "Grizzly Bears".into(),
        types: "CREATURE".into(),
        type_line: "Creature — Bear".into(),
        rules: "A plain bear.".into(),
        stats: "2/2".into(),
        controller: "You".into(),
        ..GameCard::default()
    };
    let player = |id, name: &str, battlefield| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        battlefield,
        ..GamePlayer::default()
    };
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view: std::sync::Arc::new(GameView {
            player: Some(me),
            turn: 1,
            step: "PRECOMBAT_MAIN".into(),
            players: vec![
                player(me, "You", vec![bears]),
                player(other, "Them", Vec::new()),
            ],
            ..GameView::default()
        }),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    harness.settle();
    let shown = |harness: &Harness| {
        drawn_texts(harness)
            .iter()
            .any(|(_, text)| text.contains("A plain bear."))
    };
    assert!(
        !shown(&harness),
        "no preview before the pointer is on the card"
    );
    let (place, _) = drawn_texts(&harness)
        .into_iter()
        .find(|(_, text)| text == "Grizzly Bears")
        .expect("the card on the table");
    harness.run(vec![egui::Event::PointerMoved(place.center())]);
    harness.run(Vec::new());
    assert!(
        !shown(&harness),
        "the preview waits for the pointer to rest"
    );
    for key in [egui::Key::E, egui::Key::S] {
        harness.modifiers = egui::Modifiers::ALT;
        harness.run(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        // Held: a new area takes a frame to measure itself before it is drawn.
        harness.run(Vec::new());
        assert!(shown(&harness), "{key:?} held: the card shows at once");
        harness.run(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        harness.modifiers = egui::Modifiers::NONE;
        // The pointer moves on the card, so the rest starts over.
        harness.run(vec![egui::Event::PointerMoved(
            place.center() + egui::vec2(1.0, 0.0),
        )]);
        harness.run(Vec::new());
        assert!(!shown(&harness), "{key:?} let go: back to waiting");
    }
    // Let go with the pointer long at rest, not moved: the preview still waits again, as the
    // stock client hides the enlarged card when the keys go up.
    harness.run_after(5.0, Vec::new());
    harness.run(Vec::new());
    assert!(shown(&harness), "the pointer at rest shows the card");
    harness.modifiers = egui::Modifiers::ALT;
    let key = |pressed| egui::Event::Key {
        key: egui::Key::E,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::ALT,
    };
    harness.run(vec![key(true)]);
    harness.run(Vec::new());
    harness.run(vec![key(false)]);
    harness.modifiers = egui::Modifiers::NONE;
    harness.run(Vec::new());
    assert!(!shown(&harness), "let go at rest: back to waiting");
    harness.run_after(5.0, Vec::new());
    harness.run(Vec::new());
    assert!(shown(&harness), "and shown again after the rest");
}

#[test]
fn the_card_hints_helper_opens_up_to_five_and_fits_every_window() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let jailer = GameCard {
        id: Uuid::from_u128(0xabc << 116),
        name: "Palace Jailer".into(),
        types: "CREATURE".into(),
        hints: vec!["✔ Monarch: You".into()],
        ..GameCard::default()
    };
    let player = |id, name: &str, battlefield| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        battlefield,
        ..GamePlayer::default()
    };
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view: std::sync::Arc::new(GameView {
            player: Some(me),
            turn: 1,
            step: "PRECOMBAT_MAIN".into(),
            players: vec![
                player(me, "You", vec![jailer]),
                player(other, "Them", Vec::new()),
            ],
            ..GameView::default()
        }),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    harness.settle();
    for _ in 0..6 {
        harness.click("Game actions");
        harness.click("Card hints helper");
    }
    let titles = harness
        .nodes()
        .into_iter()
        .filter(|(label, ..)| label == "Card hints helper [Hints]")
        .count();
    assert_eq!(titles, 5, "five at most: {:?}", harness.labels());
    // Drawn a word at a time, the card's id a link.
    let labels = harness.labels();
    for piece in ["You:", "Monarch: ", "[abc]"] {
        assert!(
            labels.iter().any(|label| label == piece),
            "{piece} in {labels:?}"
        );
    }
    report(harness.sweep_game("game: the card hints helper"));
}
