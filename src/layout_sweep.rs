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
        // SWEEP_SCALE=0.7 (an interface size) and SWEEP_FIT=1 (Fit to window) sweep as a
        // player with those settings sees the client; the sweep's own sizes are at 100 %.
        let appearance = Appearance {
            scale: std::env::var("SWEEP_SCALE")
                .ok()
                .and_then(|scale| scale.parse().ok())
                .unwrap_or(1.0),
            fit_window: std::env::var("SWEEP_FIT").is_ok_and(|value| value == "1"),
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
        self.click_at(shown.center());
    }

    pub(super) fn click_at(&mut self, at: egui::Pos2) {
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
                    // Stock's ping info as XMage sends it, of each kind.
                    ping: match index % 4 {
                        0 => "28ms (avg: 30ms)  (online: 1:05; seen: 3 sec ago)".into(),
                        1 => "1250ms (avg: 980ms)  (online: 12:41; seen: 9 sec ago)".into(),
                        2 => " (discon. 12 secs)".into(),
                        _ => " (online: 0:02; seen: 1 sec ago)".into(),
                    },
                })
                .collect(),
        }));
        self.send(Event::History(
            (0..30)
                .map(|index| crate::lobby::FinishedMatch {
                    tournament: None,
                    replays: vec![Uuid::from_u128(index as u128 + 1), Uuid::new_v4()],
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
    }

    /// What is cut in the last frame: text past the area it is drawn in or the window, text
    /// out past the window's bottom where nothing scrolls, and controls cut at the side.
    pub(super) fn problems(&self) -> Vec<String> {
        let output = self.output.as_ref().expect("a frame");
        // The window in points at the zoom shown: a game in a small window shows smaller to
        // fit, so its points reach past the window's size.
        let screen = self.context.input(|input| input.content_rect());
        let hidden = theme::hidden_by_scrolling(&self.context);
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
                // Text cut at an area's top or bottom inside the window is in a scroll area,
                // which must show that more is there: its bar (the owner, 2026-12-12:
                // "I had no idea it was scrollable").
                for (side, edge, cut) in [
                    (
                        theme::Side::Bottom,
                        clip.max.y,
                        rect.min.y < clip.max.y - 1.0 && rect.max.y > clip.max.y + 1.0,
                    ),
                    (
                        theme::Side::Top,
                        clip.min.y,
                        rect.max.y > clip.min.y + 1.0 && rect.min.y < clip.min.y - 1.0,
                    ),
                ] {
                    let inside = edge < screen.max.y - 1.0 && edge > screen.min.y + 1.0;
                    if cut
                        && inside
                        && !hidden.iter().any(|(area, cued, ..)| {
                            // egui clips a scroll area's content a few points outside
                            // it (its clip margin).
                            *cued == side
                                && area.min.y <= edge + 4.0
                                && area.max.y >= edge - 4.0
                                && area.min.x < rect.max.x
                                && area.max.x > rect.min.x
                        })
                    {
                        problems.push(format!(
                            "text cut at the {side:?} of nothing that scrolls: {shown:?} at x {:.0}..{:.0}, y {:.0}..{:.0}, its area {:.0}..{:.0}",
                            rect.min.x, rect.max.x, rect.min.y, rect.max.y, clip.min.y, clip.max.y
                        ));
                    }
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
        problems.extend(self.needless_scrolls(&theme::hidden_by_scrolling(&self.context), screen));
        // An area over by a few points hides its bar (owner 2026-12-13, "they are not needed
        // there"), so the strip it hides must hold nothing: a widget reaching
        // into it is cut with no sign.
        let widgets: Vec<(egui::LayerId, Rect, Rect)> = self.context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(id, layer)| {
                    layer
                        .iter()
                        .map(move |widget| (*id, widget.rect, widget.interact_rect))
                })
                .filter(|(_, rect, _)| {
                    rect.is_finite() && rect.width() > 0.5 && rect.height() > 0.5
                })
                .collect()
        });
        for (area, clip, over, layer) in theme::slack_areas(&self.context) {
            let seen = area.intersect(clip).intersect(screen);
            if seen.width() <= 1.0 || seen.height() <= 1.0 {
                continue;
            }
            const PAST: f32 = 1.5;
            // A widget of a smaller area inside, one that scrolls, is that area's.
            let inner: Vec<Rect> = theme::hidden_by_scrolling(&self.context)
                .into_iter()
                .filter(|(rect, _, _, on)| {
                    *on == layer
                        && area.expand(1.0).contains_rect(*rect)
                        && rect.area() < area.area() - 1.0
                })
                .map(|(rect, _, _, _)| rect)
                .collect();
            // What shows of a widget (egui's interact rect is the widget within its clip) must
            // reach this area's edge: one clipped sooner is cut by an area inside, as a list's
            // rows scrolled out of its view below.
            let cut = widgets
                .iter()
                .filter(|(on, _, _)| *on == layer)
                .find(|(_, rect, shown)| {
                    if inner
                        .iter()
                        .any(|inner| inner.expand(1.0).contains(rect.min))
                    {
                        return false;
                    }
                    let inside = rect.min.x >= area.min.x - 0.5
                        && rect.min.y >= area.min.y - 0.5
                        && rect.width() < area.width()
                        && rect.height() < area.height();
                    let foot = over.y > 0.0
                        && rect.min.y < area.max.y - 0.5
                        && rect.max.y > area.max.y + PAST
                        && shown.max.y >= area.max.y - PAST
                        && rect.max.x > area.min.x
                        && rect.min.x < area.max.x;
                    let end = over.x > 0.0
                        && rect.min.x < area.max.x - 0.5
                        && rect.max.x > area.max.x + PAST
                        && shown.max.x >= area.max.x - PAST
                        && rect.max.y > area.min.y
                        && rect.min.y < area.max.y;
                    inside && (foot || end)
                });
            if let Some((_, rect, _)) = cut {
                problems.push(format!(
                    "a widget cut by an area over by {:.2} x {:.2}, with no bar: {rect:?} in {area:?}",
                    over.x, over.y
                ));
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
        // A pixel or more: at a small zoom (Fit to window at 70 %) a point is half a pixel,
        // and egui's rounding to whole points shows nothing cut.
        let pixel = (1.0 / self.context.pixels_per_point()).max(1.0);
        // Menus in the window where they are drawn: one opened near an edge is moved to fit
        // after its area's own widget is placed, which then says it is cut.
        let areas: Vec<egui::LayerId> = self.context.memory(|memory| memory.layer_ids().collect());
        let menus: Vec<egui::Id> = areas
            .into_iter()
            .map(|layer| layer.id)
            .filter(|id| egui::Popup::is_id_open(&self.context, *id))
            .filter(|id| {
                self.context
                    .memory(|memory| memory.area_rect(*id))
                    .is_some_and(|drawn| screen.expand(1.0).contains_rect(drawn))
            })
            .collect();
        self.context.viewport(|viewport| {
            for (layer_id, layer) in viewport.prev_pass.widgets.layers() {
                // A window or pop-up larger than the room it is kept in, which egui cuts at
                // that room's edges: its area's own widget shows only the part within it.
                let area = layer_id.id.with("move");
                for widget in layer
                    .iter()
                    .filter(|widget| widget.id == area && !menus.contains(&layer_id.id))
                {
                    let (whole, kept) = (widget.rect, widget.interact_rect);
                    if kept.height() < whole.height() - 1.0 || kept.width() < whole.width() - 1.0 {
                        let label = texts
                            .iter()
                            .find(|(place, _)| whole.contains_rect(*place))
                            .map_or_else(|| format!("{layer_id:?}"), |(_, text)| text.clone());
                        let label: String = label.chars().take(60).collect();
                        problems.push(format!(
                            "a window cut by its room: {label:?} is {:.0} × {:.0}, {:.0} × {:.0} shown",
                            whole.width(),
                            whole.height(),
                            kept.width(),
                            kept.height()
                        ));
                    }
                }
                for widget in layer {
                    let rect = widget.rect;
                    if !rect.is_finite() || rect.width() <= 0.5 || rect.height() <= 0.5 {
                        continue;
                    }
                    let shown = widget.interact_rect;
                    let cut = shown.width() < rect.width() - pixel;
                    let off = rect.max.x > screen.max.x + pixel || rect.min.x < screen.min.x - pixel;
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
        // Text under a dialog's close X: a dialog without a heading ran its first line under
        // it (the Bling message, seen on macOS). The X is a click target of its size, alone in
        // a layer over the dialog.
        let crosses: Vec<Rect> = self.context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .filter(|(layer, _)| layer.order == egui::Order::Tooltip)
                .flat_map(|(_, layer)| layer.iter())
                .filter(|widget| {
                    widget.sense.senses_click()
                        && (widget.rect.size() - Vec2::splat(crate::theme::CLOSE_SIZE)).length()
                            < 0.5
                })
                .map(|widget| widget.rect.shrink(4.0))
                .collect()
        });
        // The dialog's own text: what is painted after its dimmed backdrop, a rect over the
        // whole window; the text behind the dialog is hidden by it.
        let backdrop = output.shapes.iter().rposition(|clipped| {
            matches!(&clipped.shape, Shape::Rect(rect) if rect.rect.contains_rect(screen.shrink(1.0)))
        });
        let mut over = Vec::new();
        for clipped in output
            .shapes
            .iter()
            .skip(backdrop.map_or(0, |index| index + 1))
        {
            collect_text(&clipped.shape, &mut over);
        }
        for cross in &crosses {
            for (rect, text) in &over {
                if rect.intersects(*cross) && !text.trim().is_empty() {
                    let shown: String = text.chars().take(60).collect();
                    problems.push(format!(
                        "text under a dialog's close X: {shown:?} at {:.0}..{:.0}, {:.0}",
                        rect.min.x, rect.max.x, rect.min.y
                    ));
                }
            }
        }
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

    /// Areas that scroll over nothing (the owner, 2026-12-13, of the Sideboard's empty foot):
    /// nothing is drawn cut at the side one scrolls to or wholly past it.
    fn needless_scrolls(&self, scrolls: &[theme::HiddenSide], screen: Rect) -> Vec<String> {
        use theme::Side;
        let output = self.output.as_ref().expect("a frame");
        // How far past an edge counts: egui's clip margin lets content show a few points out.
        const PAST: f32 = 1.5;
        const MARGIN: f32 = 8.0;
        // `rect` reaches past the `side` of `area`, kept to it by `clip` (the area cuts it). On
        // a way it doesn't scroll egui clips an area as the one around it, so only the clip's
        // edge on the cued side is the area's.
        let hidden = |area: Rect, side: Side, rect: Rect, clip: Rect| -> bool {
            let (past, cut, along) = match side {
                Side::Bottom => (
                    rect.max.y > area.max.y + PAST,
                    (area.max.y - 1.0..=area.max.y + MARGIN).contains(&clip.max.y)
                        && clip.min.y < area.max.y,
                    rect.max.x > area.min.x && rect.min.x < area.max.x,
                ),
                Side::Top => (
                    rect.min.y < area.min.y - PAST,
                    (area.min.y - MARGIN..=area.min.y + 1.0).contains(&clip.min.y)
                        && clip.max.y > area.min.y,
                    rect.max.x > area.min.x && rect.min.x < area.max.x,
                ),
                Side::Right => (
                    rect.max.x > area.max.x + PAST,
                    (area.max.x - 1.0..=area.max.x + MARGIN).contains(&clip.max.x)
                        && clip.min.x < area.max.x,
                    rect.max.y > area.min.y && rect.min.y < area.max.y,
                ),
                Side::Left => (
                    rect.min.x < area.min.x - PAST,
                    (area.min.x - MARGIN..=area.min.x + 1.0).contains(&clip.min.x)
                        && clip.max.x > area.min.x,
                    rect.max.y > area.min.y && rect.min.y < area.max.y,
                ),
            };
            past && cut && along
        };
        // Widgets are kept even where they aren't painted, scrolled out of sight: their shown
        // part is their rect within the area's clip, inverted when wholly out.
        let widgets: Vec<(Rect, Rect)> = self.context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, layer)| {
                    layer
                        .iter()
                        .map(|widget| (widget.rect, widget.interact_rect))
                })
                .filter(|(rect, _)| rect.is_finite() && rect.width() > 0.5 && rect.height() > 0.5)
                .collect()
        });
        let mut problems = Vec::new();
        for (area, side, around, _) in scrolls {
            let (area, side) = (*area, *side);
            // An area whose side is out of sight, below the window or scrolled out of the page
            // around it, isn't seen.
            let seen = around.intersect(screen).expand(1.0);
            let edge_seen = match side {
                Side::Bottom | Side::Top => {
                    let y = if side == Side::Bottom {
                        area.max.y
                    } else {
                        area.min.y
                    };
                    (seen.min.y..=seen.max.y).contains(&y)
                }
                Side::Left | Side::Right => {
                    let x = if side == Side::Right {
                        area.max.x
                    } else {
                        area.min.x
                    };
                    (seen.min.x..=seen.max.x).contains(&x)
                }
            };
            if !edge_seen {
                continue;
            }
            let drawn = output.shapes.iter().any(|clipped| {
                let rect = clipped.shape.visual_bounding_rect();
                rect.is_finite() && hidden(area, side, rect, clipped.clip_rect)
            });
            let kept = widgets.iter().any(|(rect, shown)| {
                // The shown part of one wholly out is inverted; its clip is the area's edge.
                let clip = Rect::from_min_max(shown.min.min(shown.max), shown.max.max(shown.min));
                let clip = match side {
                    Side::Bottom => Rect::from_x_y_ranges(clip.x_range(), area.min.y..=shown.max.y),
                    Side::Top => Rect::from_x_y_ranges(clip.x_range(), shown.min.y..=area.max.y),
                    Side::Right => Rect::from_x_y_ranges(area.min.x..=shown.max.x, clip.y_range()),
                    Side::Left => Rect::from_x_y_ranges(shown.min.x..=area.max.x, clip.y_range()),
                };
                !rect.contains_rect(area) && hidden(area, side, *rect, clip)
            });
            if !drawn && !kept {
                problems.push(format!(
                    "an area that scrolls to nothing: {side:?} of the area {:.0},{:.0}..{:.0},{:.0}",
                    area.min.x, area.min.y, area.max.x, area.max.y
                ));
            }
        }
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
    // As many sets as XMage has, so the set list is as long as it really is (the set tabs ran
    // off the catalogue's side with them, 2026-12-12).
    for index in 0..400_u32 {
        lines.push(
            serde_json::json!({
                "id": format!("00000000-0000-0000-0001-{index:012}"),
                "name": format!("Card of set {index}"), "set": format!("s{index:03}"),
                "set_name": format!("Set number {index} with a name as long as some are"),
                "collector_number": "1", "layout": "normal", "type_line": "Instant",
                "oracle_text": "Draw a card.", "mana_cost": "{U}", "cmc": 1.0,
                "rarity": "common", "colors": ["U"], "released_at": "2020-01-01",
            })
            .to_string(),
        );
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
        self.right_click_at(rect.center());
    }

    pub(super) fn right_click_at(&mut self, at: egui::Pos2) {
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
fn format_search_accepts_a_click_and_resets_after_selection() {
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.click("Create match");
    harness.click("Limited");
    let field = drawn_texts(&harness)
        .into_iter()
        .find(|(_, text)| text == "Find a format")
        .expect("format search field")
        .0;
    harness.click_at(field.center());
    assert!(
        harness.shows("Constructed - Vintage"),
        "clicking in the search field closed the format list"
    );
    harness.run(vec![egui::Event::Text("vintage".into())]);
    harness.settle();
    assert!(!harness.shows("Constructed - Standard"));
    harness.click("Constructed - Vintage");
    assert!(harness.shows("Constructed - Vintage"));
    assert!(!harness.shows("Limited"));
    harness.click("Constructed - Vintage");
    assert!(
        harness.shows("Limited"),
        "the previous filter survived reopening"
    );
    harness.run(vec![egui::Event::Text("standard".into())]);
    harness.settle();
    assert!(!harness.shows("Limited"));
    harness.click("Deck format");
    harness.click("Constructed - Vintage");
    assert!(
        harness.shows("Limited"),
        "dismissing the list kept its filter"
    );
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
    // Both forms at their longest: the form alone scrolls, the dialog's buttons in sight under
    // it (seen on archvillain, 2026-12-15: both scrolled, the buttons below the window).
    for (open, longer) in [
        ("Create match", Some("Match options")),
        ("Create tournament", None),
    ] {
        harness.click_starting(open);
        if let Some(longer) = longer {
            harness.click(longer);
        }
        found.extend(harness.sweep(&format!("{open} at its longest")));
        for height in HEIGHTS {
            harness.resize(egui::vec2(1120.0, height));
            // A dialog grows over some frames: egui offers it the size it last had.
            harness.settle();
            harness.settle();
            let screen = harness.context.input(|input| input.content_rect());
            for button in ["Create and join", "Cancel"] {
                let at = harness.rect_of(button);
                assert!(
                    screen.contains_rect(at),
                    "{open} at {height}: {button} at {at:?}"
                );
            }
        }
        harness.click("Cancel");
    }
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

#[test]
fn the_players_list_keeps_its_places_as_ratings_pings_and_activity_change() {
    // The owner, 2026-12-12: the players' cards wrapped and moved everything as a rating or
    // ping changed live. Every place in the list stays where it was as XMage's figures change.
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.click("Chat and players");
    let places = |harness: &Harness| {
        let mut places: Vec<Pos2> = drawn_texts(harness)
            .into_iter()
            .filter(|(_, text)| {
                text.starts_with("Somebody")
                    || ["Whisper", "Ignore"].contains(&text.as_str())
                    || ["MQP", "TQP", "Constructed", "Limited", "Con ", "Lim "]
                        .iter()
                        .any(|start| text.starts_with(start))
            })
            .map(|(rect, _)| rect.min)
            .collect();
        places.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        places
    };
    // XMage's figures for every player, two ways apart: short and long activities, ratings
    // from none to Master, pings of every kind.
    let roster = |turn: i64| RoomRoster {
        players: (0..60)
            .map(|index| RoomPlayer {
                name: format!("Somebody{index}WithAVeryLongUserNameIndeed"),
                flag: "se".into(),
                activity: if (index + turn) % 2 == 0 {
                    String::new()
                } else {
                    format!("Playing 12 games and watching 3: {LONG_NAME}")
                },
                match_history: "Matches: 99999 (Quit: 100%)".into(),
                tournament_history: "Tourneys: 9999 (Quit: 100%)".into(),
                constructed_rating: if turn == 0 { 0 } else { 800 + index * 37 },
                limited_rating: if turn == 0 { 2400 - index } else { 0 },
                match_quit_ratio: 100 * turn,
                tournament_quit_ratio: 100 - 100 * turn,
                ping: match (index + turn) % 4 {
                    3 => "(discon. 2m 10s)".into(),
                    0 => "<1ms (avg: <1ms)  (online: 120:05; seen: 0 sec ago)".into(),
                    1 => " Offline".into(),
                    _ => "99999ms (avg: 99999ms)  (online: 0:00; seen: 59 sec ago)".into(),
                },
            })
            .collect(),
    };
    for (turn, (width, height)) in [(WIDTHS[0], HEIGHTS[0]), (1280.0, 800.0), (1920.0, 1080.0)]
        .into_iter()
        .enumerate()
    {
        harness.resize(egui::vec2(width, height));
        let before = places(&harness);
        assert!(before.len() >= 4, "the list shows at {width}: {before:?}");
        harness.send(Event::Players(roster(turn as i64 % 2)));
        let after = places(&harness);
        assert_eq!(before, after, "at {width} × {height}, the places moved");
        // Whole at their widest, too (seen on macOS, 2026-12-15: "MQP 1…" for 100 %).
        let cut: Vec<String> = shortened_texts(&harness)
            .into_iter()
            .filter(|text| !text.starts_with("Somebody") && !text.starts_with("Playing"))
            .collect();
        assert_eq!(
            cut,
            Vec::<String>::new(),
            "at {width} × {height}, cut short"
        );
    }
}

/// The texts of the last frame that ended in "…" for want of room, whole.
fn shortened_texts(harness: &Harness) -> Vec<String> {
    fn collect(shape: &Shape, into: &mut Vec<String>) {
        match shape {
            Shape::Text(text) if text.galley.elided => into.push(text.galley.text().to_owned()),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, into)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for clipped in &harness.output.as_ref().expect("a frame").shapes {
        collect(&clipped.shape, &mut texts);
    }
    texts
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
        deck: None,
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
fn limited_sideboard_list_keeps_submit_and_tournament_tabs_in_reach() {
    use crate::lobby_session::LimitedRecovery;
    use crate::tournament::TournamentStart;
    let mut harness = Harness::new();
    harness.resize(egui::vec2(1120., 760.));
    harness.sign_in();
    let id = Uuid::from_u128;
    for n in [1, 2] {
        harness.send(Event::OpenTournament {
            start: TournamentStart {
                id: id(n),
                table: id(n + 10),
                player: Some(id(n + 20)),
            },
            chat_enabled: true,
        });
        harness.send(Event::LimitedBuild {
            tournament: id(n),
            table: id(n + 30),
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(180),
            deck: crate::deck::Deck::parse(
                "40 [NPH:54] Chancellor of the Dross\nSB: 50 [NPH:54] Chancellor of the Dross",
                "Pool",
            )
            .unwrap(),
            sideboarding: true,
        });
    }
    harness.settle();
    harness.click("List");
    harness.send(Event::LimitedInterrupted(id(32), LimitedRecovery::Retry));
    harness.settle();
    assert!(harness.shows("Submission interrupted"));
    assert_eq!(
        harness
            .labels()
            .iter()
            .filter(|s| s.contains("check deck"))
            .count(),
        1
    );
    let hidden = theme::hidden_by_scrolling(&harness.context);
    assert!(hidden.is_empty(), "unexpected scrolling: {hidden:?}");
    assert!(harness.shows("Submit deck"));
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
                quit: false,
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
                game: None,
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
        harness.send(Event::TournamentChat(
            id,
            ChatEvent {
                room: Uuid::nil(),
                message_id: index,
                kind: "TALK".into(),
                sender: format!("Drafter{index}WithAVeryLongUserNameIndeed"),
                message: LONG_CHAT.into(),
                time: None,
                turn: None,
                colour: None,
                sound: None,
            },
        ));
    }
    found.extend(harness.sweep("tournament standings"));
    // Seen on 2026-12-09 on a Mac: the standings opened scrolled to the foot of the deck
    // building before them. Stock opens each as a panel of its own, at its top.
    assert_eq!(harness.viewer.lobby.tournament_page(), "tournament-screen");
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
    assert_eq!(harness.viewer.lobby.tournament_page(), "tournament-draft");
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
        tournament: id,
        table,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(1200),
        deck,
        sideboarding: false,
    });
    found.extend(harness.sweep("deck building"));
    assert_eq!(harness.viewer.lobby.tournament_page(), "tournament-deck");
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
    for tab in [
        "Main",
        "Game",
        "Sizes",
        "Keys",
        "Sounds",
        "Cards and folders",
    ] {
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
    // Old versions asks first and then tells what it replaced, in stock's message box.
    harness.click("Old versions");
    found.extend(harness.sweep("Edit deck: Old versions"));
    harness.click("Yes");
    assert!(harness.shows("Message"), "the message box's heading");
    found.extend(harness.sweep("Edit deck: Old versions' message"));
    harness.close_dialog();
    harness.click("List");
    found.extend(harness.sweep("Edit deck as a list"));
    harness.click("Filters");
    found.extend(harness.sweep("Edit deck, the catalogue's filters"));
    // Open Booster with no one set chosen: stock's message box.
    harness.click("Open Booster");
    assert!(harness.shows("Message"), "the message box's heading");
    found.extend(harness.sweep("Edit deck: Open Booster's message"));
    harness.close_dialog();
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
fn play_first_keeps_its_place_whatever_order_the_seats_come_in() {
    use crate::game::{GameEvent, GamePlayer, GamePrompt, GameUpdate, GameView};
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    for players in [[other, me], [me, other]] {
        let mut harness = Harness::new();
        harness.settle();
        harness.sign_in();
        harness.send(Event::OpenGame {
            deck: None,
            start: crate::game::StartedGame {
                table: Uuid::from_u128(1000),
                parent_table: None,
                game,
                player: Some(me),
            },
            chat_enabled: true,
            title: Some("Table 0".into()),
        });
        let view = std::sync::Arc::new(GameView {
            player: Some(me),
            players: players
                .map(|id| GamePlayer {
                    id,
                    name: if id == me { "You" } else { "Them" }.into(),
                    human: true,
                    life: 20,
                    ..GamePlayer::default()
                })
                .to_vec(),
            ..GameView::default()
        });
        for (message_id, kind) in [
            (1, GameUpdate::Init),
            (
                2,
                GameUpdate::Prompt(GamePrompt::StartingPlayer(players.to_vec())),
            ),
        ] {
            harness.send(Event::Game(GameEvent {
                game,
                message_id,
                view: view.clone(),
                kind,
                links: Vec::new(),
            }));
            harness.settle();
        }
        let place = |label: &str| {
            drawn_texts(&harness)
                .into_iter()
                .find(|(_, text)| text == label)
                .unwrap_or_else(|| panic!("{label} shown"))
                .0
        };
        assert!(
            place("Play first").left() < place("Draw first").left(),
            "Play first comes first with the seats as {players:?}"
        );
    }
}

#[test]
fn holding_alt_e_or_alt_s_shows_the_card_under_the_pointer_at_once() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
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
fn the_hand_card_under_the_pointer_is_the_one_previewed() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let card = |index: u128| GameCard {
        id: Uuid::from_u128(500 + index),
        name: format!("Hand card {index}"),
        art_name: format!("Hand card {index}"),
        types: "LAND".into(),
        type_line: "Land".into(),
        rules: format!("The rules of hand card {index}."),
        controller: "You".into(),
        ..GameCard::default()
    };
    let player = |id, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        ..GamePlayer::default()
    };
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view: std::sync::Arc::new(GameView {
            player: Some(me),
            turn: 1,
            step: "PRECOMBAT_MAIN".into(),
            hand: (0..11).map(card).collect(),
            players: vec![player(me, "You"), player(other, "Them")],
            ..GameView::default()
        }),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    harness.settle();
    let previewed = |harness: &Harness| -> Vec<String> {
        drawn_texts(harness)
            .into_iter()
            .filter_map(|(_, text)| {
                text.strip_prefix("The rules of hand card ")
                    .map(|rest| rest.trim_end_matches('.').to_owned())
            })
            .collect()
    };
    // Each card's own place in the hand, as laid out at rest: where its name is drawn.
    let places: Vec<Rect> = (0..11)
        .map(|index| {
            drawn_texts(&harness)
                .into_iter()
                .find(|(_, text)| *text == format!("Hand card {index}"))
                .unwrap_or_else(|| panic!("hand card {index} drawn"))
                .0
        })
        .collect();
    let away = harness.size / harness.context.zoom_factor() * 0.5 - egui::vec2(0.0, 200.0);
    // Seen on 2026-12-09 on Windows: a hand card pops up out of the foot of its place, and the
    // pointer left there was over the card before it, which then showed (and would have been
    // played by a click) while the popped card looked chosen. From the top of each card's
    // place to below its foot, the pointer previews that card or none.
    // A smaller zoom leaves room for taller cards. Probe all the way to the
    // window edge, even if the card grew beyond the usual 180 point sample.
    let steps = (((harness.size.y / harness.context.zoom_factor() - places[5].top()) / 6.0).ceil()
        as usize
        + 1)
    .max(30);
    let mut seen_foot = false;
    for index in [1, 5, 10] {
        let mut previews = 0;
        for step in 0..steps {
            let at = egui::pos2(
                places[index].left() + 4.0,
                places[index].top() + 2.0 + step as f32 * 6.0,
            );
            harness.run(vec![egui::Event::PointerMoved(away.to_pos2())]);
            harness.run_after(5.0, Vec::new());
            harness.run(Vec::new());
            harness.run(vec![egui::Event::PointerMoved(at)]);
            for _ in 0..10 {
                harness.run(Vec::new());
            }
            harness.run_after(5.0, Vec::new());
            harness.run(Vec::new());
            let shown = previewed(&harness);
            if shown.is_empty() {
                seen_foot |= previews > 0;
                continue;
            }
            previews += 1;
            assert_eq!(
                shown,
                [index.to_string()],
                "the pointer at {at:?} on hand card {index}"
            );
        }
        assert!(previews > 0, "hand card {index} previewed somewhere");
    }
    assert!(seen_foot, "the probe reached below the cards");
    // The place a popped card rose from is its own only up to the next card: from card 5,
    // popped, slid sideways onto card 6's strip, top to bottom, card 5 shows while its popped
    // picture is over the pointer, then card 6 at its foot below that, then none (the review
    // of 2026-12-10: the whole place kept card 5 over card 6's foot).
    let mut sixes = 0;
    let mut past_five = false;
    for step in 0..steps {
        let y = places[5].top() + 2.0 + step as f32 * 6.0;
        harness.run(vec![egui::Event::PointerMoved(away.to_pos2())]);
        harness.run_after(5.0, Vec::new());
        harness.run(Vec::new());
        harness.run(vec![egui::Event::PointerMoved(egui::pos2(
            places[5].left() + 4.0,
            y,
        ))]);
        for _ in 0..10 {
            harness.run(Vec::new());
        }
        let at = egui::pos2(places[6].left() + 4.0, y);
        harness.run(vec![egui::Event::PointerMoved(at)]);
        for _ in 0..10 {
            harness.run(Vec::new());
        }
        harness.run_after(5.0, Vec::new());
        harness.run(Vec::new());
        let shown = previewed(&harness);
        past_five |= shown != ["5"];
        assert!(
            if past_five {
                shown.is_empty() || shown == ["6"]
            } else {
                shown == ["5"]
            },
            "from card 5 to {at:?} on card 6's strip: {shown:?}"
        );
        sixes += usize::from(shown == ["6"]);
    }
    assert!(sixes > 0, "card 6 previewed on its strip");
    // A drag begun at the popped card's foot, below its picture, moves that card along the
    // hand: the foot is a widget of its own, and the drag passes to the card.
    let name_x = |harness: &Harness, index: usize| {
        drawn_texts(harness)
            .into_iter()
            .find(|(_, text)| *text == format!("Hand card {index}"))
            .unwrap_or_else(|| panic!("hand card {index} drawn"))
            .0
            .left()
    };
    let foot = egui::pos2(places[5].left() + 4.0, places[5].top() + 2.0 + 14.0 * 6.0);
    harness.run(vec![egui::Event::PointerMoved(foot)]);
    for _ in 0..10 {
        harness.run(Vec::new());
    }
    assert_eq!(
        previewed(&harness),
        ["5"],
        "card 5 popped, the pointer at its foot"
    );
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.run(vec![button(foot, true)]);
    let mut at = foot;
    // The spacing grows with the available room. Drag far enough to pass card 7.
    let drag_steps = ((places[8].center().x - foot.x) / 10.0).ceil() as usize;
    for _ in 0..drag_steps.max(20) {
        at += egui::vec2(10.0, 0.0);
        harness.run(vec![egui::Event::PointerMoved(at)]);
    }
    harness.run(vec![button(at, false)]);
    harness.settle();
    assert!(
        name_x(&harness, 5) > name_x(&harness, 7),
        "card 5 moved past card 7: {} against {}",
        name_x(&harness, 5),
        name_x(&harness, 7)
    );
}

#[test]
fn a_card_turned_by_its_face_button_shows_that_face_enlarged() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let back = GameCard {
        id: Uuid::from_u128(501),
        name: "Insectile Aberration".into(),
        art_name: "Insectile Aberration".into(),
        types: "CREATURE".into(),
        type_line: "Creature — Human Insect".into(),
        rules: "Flying, the back face.".into(),
        stats: "3/2".into(),
        ..GameCard::default()
    };
    let delver = GameCard {
        id: Uuid::from_u128(500),
        name: "Delver of Secrets".into(),
        art_name: "Delver of Secrets".into(),
        types: "CREATURE".into(),
        type_line: "Creature — Human Wizard".into(),
        rules: "The front face.".into(),
        stats: "1/1".into(),
        controller: "You".into(),
        other_face: Some(Box::new(back)),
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
                player(me, "You", vec![delver]),
                player(other, "Them", Vec::new()),
            ],
            ..GameView::default()
        }),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    harness.settle();
    let shows = |harness: &Harness, rules: &str| {
        drawn_texts(harness)
            .iter()
            .any(|(_, text)| text.contains(rules))
    };
    let enlarged = |harness: &mut Harness, key: egui::Key, place: Rect| {
        harness.run(vec![egui::Event::PointerMoved(place.center())]);
        harness.modifiers = egui::Modifiers::ALT;
        harness.run(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        harness.run(Vec::new());
        let seen = (
            shows(harness, "The front face."),
            shows(harness, "Flying, the back face."),
        );
        harness.run(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        harness.modifiers = egui::Modifiers::NONE;
        harness.run(vec![egui::Event::PointerGone]);
        harness.settle();
        seen
    };
    let place = |harness: &Harness, name: &str| {
        drawn_texts(harness)
            .into_iter()
            .find(|(_, text)| text == name)
            .unwrap_or_else(|| panic!("{name} on the table"))
            .0
    };
    let front = place(&harness, "Delver of Secrets");
    assert_eq!(
        enlarged(&mut harness, egui::Key::E, front),
        (true, false),
        "as it lies, the card shows its front"
    );
    harness.click("Turn to the other face");
    let turned = place(&harness, "Insectile Aberration");
    assert_eq!(
        enlarged(&mut harness, egui::Key::E, turned),
        (false, true),
        "turned, the enlarged card is the face it was turned to, as in stock"
    );
    assert_eq!(
        enlarged(&mut harness, egui::Key::S, turned),
        (true, false),
        "and Alt+S shows the face it really lies on"
    );
    harness.click("Turn to the other face");
    let back_again = place(&harness, "Delver of Secrets");
    assert_eq!(
        enlarged(&mut harness, egui::Key::E, back_again),
        (true, false),
        "turned back, the front again"
    );
}

#[test]
fn the_card_hints_helper_opens_up_to_five_and_fits_every_window() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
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

/// The catalogue's pictures show their card while the pointer rests on one, as the rows do
/// (checked on Windows on 2026-12-09, at its window's size).
#[test]
fn a_catalogue_picture_shows_its_card_while_hovered() {
    let mut harness = Harness::new();
    harness.settle();
    harness.viewer.screen = Screen::Catalogue;
    harness.resize(egui::vec2(1104.0, 751.0));
    harness.settle();
    let rules = "Asmoranomardicadaistinaculdacar the 0th";
    let count = |harness: &Harness| {
        drawn_texts(harness)
            .into_iter()
            .filter(|(_, text)| text == rules)
            .count()
    };
    let number = drawn_texts(&harness)
        .into_iter()
        .find(|(_, text)| text == "0")
        .unwrap_or_else(|| panic!("no number: {:?}", drawn_texts(&harness)))
        .0;
    let before = count(&harness);
    let at = egui::pos2(number.center().x, number.top() - 60.0);
    harness.run(vec![egui::Event::PointerMoved(at)]);
    for _ in 0..10 {
        harness.run(Vec::new());
    }
    harness.run_after(5.0, Vec::new());
    harness.run(Vec::new());
    assert!(
        count(&harness) > before,
        "no pop-up over the picture at {at:?}: {:?}",
        drawn_texts(&harness)
    );
}

#[test]
fn the_catalogue_labels_stay_on_one_line() {
    // Seen on 2026-12-09 on Windows: under the small cards of a 4x4 book "draft rating: 80"
    // wrapped to two lines, three with the number, past the room left for two.
    let mut harness = Harness::new();
    harness.settle();
    harness.viewer.screen = Screen::Catalogue;
    harness.settle();
    // Magic 2010 from the set list, found by typing in its field: its Lightning Bolt has a
    // draft rating.
    harness.click("All (403)");
    harness.run(vec![egui::Event::Text("m10".into())]);
    harness.settle();
    harness.click("      M10  Magic 2010 with a long set name");
    assert!(
        harness.shows("M10 - Magic 2010 with a long set name"),
        "the set chosen: {:?}",
        harness.labels()
    );
    harness.click("4x4");
    let mut seen = 0;
    for &width in &WIDTHS {
        for &height in &HEIGHTS {
            harness.resize(egui::vec2(width, height));
            for (rect, text) in drawn_texts(&harness) {
                if text.starts_with("draft rating") {
                    seen += 1;
                    assert!(
                        rect.height() < 16.0,
                        "{text:?} at {width}x{height} takes {rect:?}"
                    );
                }
            }
        }
    }
    assert!(seen > 0, "no draft ratings drawn");
}

/// Seen live on 2026-12-28: the catalogue beside the deck editor drew two pixels narrower each
/// frame, down to its least width, whatever width it was given or dragged to.
#[test]
fn the_catalogue_beside_the_decks_keeps_its_width() {
    let mut harness = Harness::new();
    harness.settle();
    for (screen, query) in [
        (Screen::Decks, ""),
        (Screen::Catalogue, ""),
        (Screen::Decks, "no such card"),
    ] {
        harness.viewer.screen = screen;
        harness.viewer.query = query.into();
        harness.viewer.refresh_search().unwrap();
        harness.settle();
        assert_eq!(harness.viewer.results.is_empty(), !query.is_empty());
        for zoom in [1.0, 1.1, 1.25] {
            harness.context.set_zoom_factor(zoom);
            harness.settle();
            let width = |harness: &Harness| {
                let id = egui::Id::new("catalogue-results");
                let panel = egui::containers::panel::PanelState::load(&harness.context, id);
                panel.expect("the catalogue shows").rect.width()
            };
            let before = width(&harness);
            for _ in 0..60 {
                harness.run(Vec::new());
            }
            let after = width(&harness);
            assert!((before - 333.0).abs() < 1.0, "{before} at zoom {zoom}");
            assert!(
                (after - before).abs() < 0.1,
                "{before} became {after} at zoom {zoom}"
            );
        }
    }
    // Nor does it creep back from a width it was dragged to.
    harness.context.set_zoom_factor(1.0);
    harness.settle();
    let button = |x: f32, pressed: bool| egui::Event::PointerButton {
        pos: egui::pos2(x, 400.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let moved = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 400.0));
    harness.run(vec![moved(333.0)]);
    harness.run(vec![button(333.0, true)]);
    harness.run(vec![moved(400.0)]);
    harness.run(vec![button(400.0, false)]);
    for _ in 0..60 {
        harness.run(Vec::new());
    }
    let id = egui::Id::new("catalogue-results");
    let panel = egui::containers::panel::PanelState::load(&harness.context, id).unwrap();
    let width = panel.rect.width();
    assert!((width - 400.0).abs() < 1.0, "dragged to 400, now {width}");
}

/// A double-click on a card of the pack picks it, its two clicks in frames of their own or, as
/// on a slow computer that draws a frame while both come in, in one frame together.
#[test]
fn a_double_click_picks_a_draft_card() {
    use crate::tournament::{
        DraftCard, DraftPick, DraftProgress, DraftStart, PrintingRef, TournamentStart,
    };
    for together in [false, true] {
        let mut harness = Harness::new();
        harness.settle();
        harness.sign_in();
        let (id, table) = (Uuid::from_u128(900), Uuid::from_u128(901));
        harness.send(Event::OpenTournament {
            start: TournamentStart {
                table,
                id,
                player: Some(Uuid::from_u128(1)),
            },
            chat_enabled: true,
        });
        harness.send(Event::OpenDraft(DraftStart {
            table,
            id,
            player: Uuid::from_u128(1),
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
                position: (1, 1),
                packs: vec!["MH2 - Modern Horizons 2".into(); 3],
                players: vec!["You".into(), "Computer".into()],
                pick: Some(DraftPick {
                    booster: (0..3).map(printing).collect(),
                    picks: Vec::new(),
                    seconds: 60,
                    picking: true,
                    suggestions: Vec::new(),
                }),
            },
            deadline: None,
        });
        harness.settle();
        // Past the new pack's guard, which runs on the clock.
        std::thread::sleep(crate::tournament_ui::PICK_PROTECTION);
        let card = drawn_texts(&harness)
            .into_iter()
            .find(|(_, text)| text == "Asmoranomardicadaistinaculdacar the 1th")
            .unwrap_or_else(|| panic!("the card drawn: {:?}", drawn_texts(&harness)))
            .0;
        let at = card.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        harness.run(vec![egui::Event::PointerMoved(at)]);
        harness.run(Vec::new());
        if together {
            harness.run(vec![
                button(true),
                button(false),
                button(true),
                button(false),
            ]);
        } else {
            harness.run(vec![button(true)]);
            harness.run_after(0.05, vec![button(false)]);
            harness.run_after(0.1, vec![button(true)]);
            harness.run_after(0.05, vec![button(false)]);
        }
        harness.settle();
        let requests: Vec<Request> = harness
            ._requests
            .as_ref()
            .expect("signed in")
            .try_iter()
            .collect();
        assert!(
            requests.iter().any(|request| matches!(
                request,
                Request::PickDraft { card, .. } if *card == Uuid::from_u128(7001)
            )),
            "together {together}: {} requests, no pick",
            requests.len()
        );
    }
}

/// In the game's least room the chat keeps room for its lines under the tabs, the message box
/// and the hint: seen on Windows on 2026-12-09, a greeting showed as half a line.
#[test]
fn the_match_chat_shows_its_lines_in_the_least_room() {
    check_match_chat(false, &["Good luck, have fun.", "And to you."]);
}

#[test]
fn a_mute_does_not_push_the_latest_message_out_of_the_match_chat() {
    check_match_chat(true, &["One", "Two", "Three", "Four"]);
}

fn check_match_chat(mute: bool, lines: &[&str]) {
    use crate::game::{GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.resize(theme::GAME_ROOM);
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: mute
            .then(|| Box::new(crate::deck::Deck::parse("1 [DOM:262] Mountain", "Spark").unwrap())),
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let player = |id, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        ..GamePlayer::default()
    };
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view: std::sync::Arc::new(GameView {
            player: Some(me),
            turn: 1,
            step: "PRECOMBAT_MAIN".into(),
            players: vec![player(me, "You"), player(other, "Them")],
            ..GameView::default()
        }),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    if mute {
        harness.settle();
        harness.click("Emotes");
        harness.click("Mute opponents");
    }
    for (index, &line) in lines.iter().enumerate() {
        harness.send(Event::GameChat(
            game,
            ChatEvent {
                room: Uuid::nil(),
                message_id: index as i64,
                kind: "TALK".into(),
                sender: if mute { "You" } else { "Them" }.into(),
                message: line.into(),
                time: None,
                turn: None,
                colour: None,
                sound: None,
            },
        ));
    }
    harness.settle();
    for &line in &lines[if mute { lines.len() - 1 } else { 0 }..] {
        let mut found = false;
        for clipped in &harness.output.as_ref().expect("a frame").shapes {
            let mut texts = Vec::new();
            collect_text(&clipped.shape, &mut texts);
            for (rect, text) in texts {
                if text.contains(line) {
                    found = true;
                    assert!(
                        clipped.clip_rect.contains_rect(rect),
                        "{line:?} at {rect:?} is cut by {:?}",
                        clipped.clip_rect
                    );
                }
            }
        }
        assert!(found, "{line:?} drawn");
    }
}

#[test]
fn cancel_before_blocking_keeps_priority_and_only_confirmation_activates() {
    use crate::game::{
        Answer, GameCard, GameEvent, GamePlayer, GamePrompt, GameUpdate, GameView, PlayerAction,
        StartedGame,
    };
    use crate::lobby_session::Request;
    let mut h = Harness::new();
    h.settle();
    h.sign_in();
    let [game, me, arbor] = [80, 1, 501].map(Uuid::from_u128);
    h.send(Event::OpenGame {
        deck: None,
        start: StartedGame {
            table: Uuid::from_u128(1003),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    h.resize(egui::vec2(1120., 760.));
    let event = |message_id, step: &str, tapped, kind| {
        Event::Game(GameEvent {
            game,
            message_id,
            view: std::sync::Arc::new(GameView {
                player: Some(me),
                step: step.into(),
                rollback_allowed: true,
                players: vec![
                    GamePlayer {
                        id: me,
                        name: "You".into(),
                        life: 20,
                        priority: true,
                        undo_available: tapped,
                        battlefield: vec![GameCard {
                            id: arbor,
                            name: "Dryad Arbor".into(),
                            types: "LAND CREATURE".into(),
                            tapped,
                            ..GameCard::default()
                        }],
                        ..GamePlayer::default()
                    },
                    GamePlayer {
                        id: Uuid::from_u128(2),
                        name: "Them".into(),
                        life: 20,
                        active: true,
                        ..GamePlayer::default()
                    },
                ],
                playable: [arbor].into_iter().collect(),
                ..GameView::default()
            }),
            kind,
            links: Vec::new(),
        })
    };
    let priority = || {
        GameUpdate::Prompt(GamePrompt::Select {
            message: "Play instants and activated abilities".into(),
            combat: None,
            special: None,
        })
    };
    let click_creature = |h: &mut Harness| {
        let at = drawn_texts(h)
            .into_iter()
            .find(|(_, text)| text == "Dryad Arbor")
            .expect("creature drawn")
            .0
            .center();
        h.click_at(at);
    };
    let moves = |h: &Harness| {
        h._requests
            .as_ref()
            .unwrap()
            .try_iter()
            .filter(|r| {
                matches!(
                    r,
                    Request::Answer { .. }
                        | Request::GameActionThenAnswer { .. }
                        | Request::GameAction { .. }
                )
            })
            .collect::<Vec<_>>()
    };
    h.send(event(1, "DECLARE_ATTACKERS", false, GameUpdate::Init));
    h.send(event(2, "DECLARE_ATTACKERS", false, priority()));
    moves(&h);
    click_creature(&mut h);
    assert!(h.shows("Use ability"));
    h.key(egui::Key::Space);
    h.click("Cancel");
    assert!(!h.shows("Use ability"));
    click_creature(&mut h);
    h.key(egui::Key::Escape);
    assert!(!h.shows("Use ability"));
    assert!(
        moves(&h).is_empty(),
        "neither cancel nor Space sends a move"
    );
    click_creature(&mut h);
    h.click("Use ability");
    assert!(
        matches!(moves(&h).as_slice(), [Request::Answer { message_id: 2, answer: Answer::Choose(id), .. }] if *id == arbor)
    );
    h.send(Event::Answered(game, 2));
    h.send(event(3, "DECLARE_ATTACKERS", true, priority()));
    h.click("Undo");
    assert!(matches!(
        moves(&h).as_slice(),
        [Request::GameAction {
            action: PlayerAction::Undo,
            ..
        }]
    ));
    assert!(h.shows("Undo requested"));
    assert!(!h.shows("Request rollback"));
    // XMage 1.4.63-V2 can consume the bookmark but keep the creature tapped.
    let battlefield = |id, tapped, rollback, priority, card| {
        let Event::Game(mut e) = event(id, "DECLARE_ATTACKERS", tapped, GameUpdate::View) else {
            unreachable!()
        };
        let view = std::sync::Arc::make_mut(&mut e.view);
        view.rollback_allowed = rollback;
        let seat = &mut view.players[0];
        seat.priority = priority;
        seat.undo_available = false;
        seat.battlefield[0].id = card;
        Event::Game(e)
    };
    // A view can arrive before the worker acknowledges the action.
    h.send(battlefield(4, true, true, true, arbor));
    h.send(Event::ActionSent(game, PlayerAction::Undo));
    assert!(h.shows("Request rollback"));
    h.send(battlefield(5, true, true, true, Uuid::from_u128(502)));
    assert!(!h.shows("Request rollback"), "a different Arbor");
    h.send(battlefield(6, false, true, true, arbor));
    assert!(!h.shows("Request rollback"), "the creature untapped");
    h.send(battlefield(7, true, false, true, arbor));
    assert!(h.shows("Dryad Arbor is still tapped"));
    assert!(!h.shows("Request rollback"), "disabled by the table");
    h.send(battlefield(8, true, true, false, arbor));
    assert!(!h.shows("Request rollback"), "no priority");
    h.send(battlefield(9, true, true, true, arbor));
    h.key(egui::Key::Z);
    h.click("Request rollback…");
    assert!(h.shows("Ask the table to return"));
    h.click("Cancel");
    assert!(moves(&h).is_empty());
    h.click("Request rollback…");
    h.click("Confirm");
    assert!(matches!(
        moves(&h).as_slice(),
        [Request::GameAction {
            action: PlayerAction::Rollback(0),
            ..
        }]
    ));
    let denial = |message_id, kind: &str, name: &str| {
        Event::GameChat(
            game,
            ChatEvent {
                room: Uuid::nil(),
                message_id,
                kind: kind.into(),
                sender: String::new(),
                message: format!("Rollback request denied by <font color='#FF9933'>{name}</font>"),
                time: None,
                turn: None,
                colour: None,
                sound: None,
            },
        )
    };
    h.send(denial(8, "GAME", "Them"));
    h.send(denial(10, "TALK", "Them"));
    h.send(denial(11, "GAME", "You"));
    h.send(denial(12, "GAME", "Someone else"));
    assert!(h.shows("Rollback requested"));
    assert!(!h.shows("Request rollback"), "no duplicate shortcut");
    // A real denial can arrive before the send acknowledgement.
    h.send(denial(14, "GAME", "Them"));
    h.send(Event::ActionSent(game, PlayerAction::Rollback(0)));
    assert!(h.shows("Rollback denied by Them"));
    assert!(!h.shows("Rollback requested"));
    assert!(!h.shows("Request rollback"));
    assert!(h.shows("Dryad Arbor is still tapped"));
    assert!(h.shows("Pass"));
    assert!(moves(&h).is_empty());

    // Only an explicit retry from Game actions starts another vote.
    h.click("Game actions");
    h.click("Rollback · Current turn");
    h.click("Confirm");
    assert!(matches!(
        moves(&h).as_slice(),
        [Request::GameAction {
            action: PlayerAction::Rollback(0),
            ..
        }]
    ));
    h.send(denial(13, "GAME", "Them"));
    h.send(Event::ActionSent(game, PlayerAction::Rollback(0)));
    assert!(h.shows("Rollback requested"));
    assert!(!h.shows("Rollback denied"));
    h.send(event(15, "UPKEEP", false, GameUpdate::View));
    assert!(!h.shows("Request rollback"));
    assert!(!h.shows("Rollback requested"));
    assert!(!h.shows("Dryad Arbor is still tapped"));
    h.key(egui::Key::Space);
    assert!(
        moves(&h).is_empty(),
        "old priority cannot pass after rollback"
    );
    // A late completion of the previous Undo must never disable a new prompt.
    h.send(event(16, "DECLARE_ATTACKERS", true, priority()));
    h.click("Undo");
    h.send(event(17, "DECLARE_ATTACKERS", true, priority()));
    h.send(Event::ActionSent(game, PlayerAction::Undo));
    assert!(!h.shows("Undo requested"));
    assert!(h.shows("Undo"));
    assert_eq!(moves(&h).len(), 1);
    // A replacement question discards an open proposal. The real blocker click goes directly.
    h.send(event(18, "DECLARE_ATTACKERS", false, priority()));
    click_creature(&mut h);
    assert!(h.shows("Use ability"));
    h.send(event(
        19,
        "DECLARE_BLOCKERS",
        false,
        GameUpdate::Prompt(GamePrompt::Select {
            message: "Select blockers".into(),
            combat: Some(vec![arbor]),
            special: None,
        }),
    ));
    assert!(!h.shows("Use ability"));
    click_creature(&mut h);
    assert!(
        matches!(moves(&h).as_slice(), [Request::Answer { message_id: 19, answer: Answer::Choose(id), .. }] if *id == arbor)
    );
}

#[test]
fn identical_islands_can_be_picked_and_unpicked_separately() {
    use crate::game::{
        Answer, GameCard, GameEvent, GamePlayer, GamePrompt, GameUpdate, GameView, StartedGame,
    };
    use crate::lobby_session::Request;
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let me = Uuid::from_u128(1);
    let game = Uuid::from_u128(79);
    harness.send(Event::OpenGame {
        deck: None,
        start: StartedGame {
            table: Uuid::from_u128(1002),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let [a, b] = [Uuid::from_u128(501), Uuid::from_u128(502)];
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        players: vec![
            GamePlayer {
                id: me,
                name: "You".into(),
                life: 20,
                battlefield: [a, b]
                    .map(|id| GameCard {
                        id,
                        name: "Island".into(),
                        types: "LAND".into(),
                        tapped: true,
                        ..GameCard::default()
                    })
                    .to_vec(),
                ..GamePlayer::default()
            },
            GamePlayer {
                id: Uuid::from_u128(2),
                name: "Them".into(),
                life: 20,
                ..GamePlayer::default()
            },
        ],
        ..GameView::default()
    });
    let event = |message_id, kind| {
        Event::Game(GameEvent {
            game,
            message_id,
            view: view.clone(),
            kind,
            links: Vec::new(),
        })
    };
    harness.send(event(1, GameUpdate::Init));
    harness.resize(egui::vec2(1120., 760.));
    for (number, chosen, index, expect) in
        [(2, vec![], 0, a), (3, vec![a], 1, b), (4, vec![a, b], 0, a)]
    {
        harness.send(event(
            number,
            GameUpdate::Prompt(GamePrompt::Target {
                message: "Select lands to untap".into(),
                targets: [a, b]
                    .into_iter()
                    .filter(|id| !chosen.contains(id))
                    .collect(),
                chosen,
                cards: vec![],
                required: true,
            }),
        ));
        harness.run(vec![egui::Event::PointerMoved(egui::pos2(5., 5.))]);
        harness.settle();
        let mut spots: Vec<_> = drawn_texts(&harness)
            .into_iter()
            .filter(|(_, name)| name == "Island")
            .map(|(rect, _)| rect.center())
            .collect();
        spots.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(spots.len(), 2, "{spots:?}");
        assert!(
            spots[1].x - spots[0].x > 20.,
            "prompt {number} separate targets {spots:?}"
        );
        harness.click_at(spots[index]);
        let picked: Vec<_> = harness
            ._requests
            .as_ref()
            .unwrap()
            .try_iter()
            .filter_map(|request| match request {
                Request::Answer {
                    answer: Answer::Choose(id),
                    ..
                } => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(picked, [expect], "prompt {number} at {spots:?}");
        harness.send(Event::Answered(game, number));
    }
}

/// A press on a hand card that Escape or another button cancels plays nothing when the left
/// button is let go; a plain click plays it. Seen on 2026-12-09 on Windows: Escape mid-press
/// on Fire // Ice, and the release still cast it (egui's own click ignored the Escape).
#[test]
fn a_cancelled_press_on_a_hand_card_plays_nothing() {
    use crate::game::{Answer, GameCard, GameEvent, GamePlayer, GamePrompt, GameUpdate, GameView};
    use crate::lobby_session::Request;
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let card = |index: u128| GameCard {
        id: Uuid::from_u128(500 + index),
        name: format!("Hand card {index}"),
        art_name: format!("Hand card {index}"),
        types: "INSTANT".into(),
        type_line: "Instant".into(),
        controller: "You".into(),
        ..GameCard::default()
    };
    let player = |id, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        ..GamePlayer::default()
    };
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 1,
        step: "PRECOMBAT_MAIN".into(),
        hand: (0..5).map(card).collect(),
        playable: (0..5).map(|index| Uuid::from_u128(500 + index)).collect(),
        players: vec![player(me, "You"), player(other, "Them")],
        ..GameView::default()
    });
    for (message_id, kind) in [
        (1, GameUpdate::Init),
        (
            2,
            GameUpdate::Prompt(GamePrompt::Select {
                message: "Play spells and abilities".into(),
                combat: None,
                special: None,
            }),
        ),
    ] {
        harness.send(Event::Game(GameEvent {
            game,
            message_id,
            view: view.clone(),
            kind,
            links: Vec::new(),
        }));
    }
    harness.settle();
    let at = drawn_texts(&harness)
        .into_iter()
        .find(|(_, text)| text == "Hand card 2")
        .expect("hand card 2 drawn")
        .0
        .center();
    let button_at = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let button = |button, pressed| button_at(at, button, pressed);
    let escape = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let played = |harness: &Harness| {
        harness
            ._requests
            .as_ref()
            .expect("signed in")
            .try_iter()
            .filter(|request| {
                matches!(request, Request::Answer { answer: Answer::Choose(id), .. }
                    if *id == Uuid::from_u128(502))
            })
            .count()
    };
    harness.run(vec![egui::Event::PointerMoved(at)]);
    harness.settle();
    played(&harness);
    // Escape while the button is held.
    harness.run(vec![button(egui::PointerButton::Primary, true)]);
    harness.run(Vec::new());
    // Quick enough for egui to count the press and release as a click (under 0.8 s).
    harness.run(vec![escape(true)]);
    harness.run(vec![escape(false)]);
    harness.run(vec![button(egui::PointerButton::Primary, false)]);
    harness.settle();
    assert_eq!(played(&harness), 0, "Escape mid-press");
    // The right button pressed while the left is held.
    harness.run(vec![button(egui::PointerButton::Primary, true)]);
    harness.run(Vec::new());
    harness.run(vec![button(egui::PointerButton::Secondary, true)]);
    harness.run(vec![button(egui::PointerButton::Secondary, false)]);
    harness.run(vec![button(egui::PointerButton::Primary, false)]);
    harness.settle();
    assert_eq!(played(&harness), 0, "right button mid-press");
    // The right-click opened the card's inspector; closed, a plain click plays the card.
    harness.key(egui::Key::Escape);
    harness.run(vec![button(egui::PointerButton::Primary, true)]);
    harness.run(vec![button(egui::PointerButton::Primary, false)]);
    harness.settle();
    assert_eq!(played(&harness), 1, "a click in two frames");
    // The popped card's risen part, above the place it rose from: Escape mid-press there plays
    // nothing either, and a plain click there plays it.
    // The answer sent, XMage asks again, as it does after the spell is cast.
    harness.send(Event::Answered(game, 2));
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 3,
        view: view.clone(),
        kind: GameUpdate::Prompt(GamePrompt::Select {
            message: "Play spells and abilities".into(),
            combat: None,
            special: None,
        }),
        links: Vec::new(),
    }));
    harness.settle();
    let high = at - egui::vec2(0.0, 30.0);
    harness.run(vec![egui::Event::PointerMoved(high)]);
    harness.settle();
    harness.run(vec![button_at(high, egui::PointerButton::Primary, true)]);
    harness.run(Vec::new());
    harness.run(vec![escape(true)]);
    harness.run(vec![escape(false)]);
    harness.run(vec![button_at(high, egui::PointerButton::Primary, false)]);
    harness.settle();
    assert_eq!(played(&harness), 0, "Escape mid-press on the risen part");
    harness.run(vec![button_at(high, egui::PointerButton::Primary, true)]);
    harness.run(vec![button_at(high, egui::PointerButton::Primary, false)]);
    harness.settle();
    assert_eq!(played(&harness), 1, "a click on the risen part");
}

/// A game log link to a split card's half shows its card, on the stack and after it has
/// resolved. (On Windows on 2026-12-09 the card seemed not to show; it was the test kit: each
/// scheduled task it starts flashes a window that can take the pointer from the client.)
#[test]
fn a_log_link_to_a_split_half_shows_its_card() {
    let rules = "Fire deals 2 damage divided as you choose among one or two targets.";
    assert_eq!(log_link_card_shows(rules), [true, true]);
}

/// Whether hovering "Fire" in the game log shows its card while Fire is on the stack, and then
/// after it has resolved, with `rules` as Fire's rules.
fn log_link_card_shows(rules: &str) -> [bool; 2] {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    harness.resize(theme::GAME_ROOM);
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: Some("Table 0".into()),
    });
    let player = |id, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        ..GamePlayer::default()
    };
    let fire = GameCard {
        id: Uuid::from_u128(0xc92),
        name: "Fire".into(),
        art_name: "Fire // Ice".into(),
        types: "INSTANT".into(),
        type_line: "Instant".into(),
        rules: rules.into(),
        controller: "You".into(),
        rotate: true,
        set: "WC01".into(),
        ..GameCard::default()
    };
    let view = |stack: Vec<GameCard>, message_id| GameEvent {
        game,
        message_id,
        view: std::sync::Arc::new(GameView {
            player: Some(me),
            turn: 1,
            step: "PRECOMBAT_MAIN".into(),
            stack,
            players: vec![player(me, "You"), player(other, "Them")],
            ..GameView::default()
        }),
        kind: if message_id == 1 {
            GameUpdate::Init
        } else {
            GameUpdate::View
        },
        links: Vec::new(),
    };
    harness.send(Event::Game(view(vec![fire.clone()], 1)));
    harness.send(Event::GameChat(
        game,
        ChatEvent {
            room: Uuid::nil(),
            message_id: 1,
            kind: "GAME".into(),
            sender: String::new(),
            message: "Them loses 2 life from <font color='#FF9933' \
                      object_id='00000000-0000-0000-0000-000000000c92'>Fire</font> [c92]"
                .into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        },
    ));
    harness.settle();
    harness.click("Game log");
    let shown = |harness: &mut Harness| {
        let at = drawn_texts(harness)
            .into_iter()
            .filter(|(_, text)| text == "Fire")
            .map(|(rect, _)| rect)
            .find(|rect| rect.left() > harness.size.x / harness.context.zoom_factor() * 0.6)
            .unwrap_or_else(|| panic!("the log's Fire: {:?}", drawn_texts(harness)))
            .center();
        harness.run(vec![egui::Event::PointerMoved(at)]);
        for _ in 0..5 {
            harness.run(Vec::new());
        }
        harness.run_after(2.0, Vec::new());
        // Shown, and still shown a few frames on with the pointer resting on the name.
        let mut found = true;
        for _ in 0..4 {
            harness.run(Vec::new());
            found &= drawn_texts(harness)
                .iter()
                .any(|(_, text)| text.contains("Fire deals 2 damage"));
        }
        harness.run(vec![egui::Event::PointerGone]);
        harness.settle();
        found
    };
    let on_stack = shown(&mut harness);
    harness.send(Event::Game(view(Vec::new(), 2)));
    harness.settle();
    [on_stack, shown(&mut harness)]
}

/// A two-player game early on, in windows down to the least the client allows: the seats'
/// sidebars and fields scroll only up and down, so nothing is hidden sideways (seen on Windows,
/// 2026-12-12: at 760 × 570 the game's small zoom left content a point wider than the areas,
/// and each sidebar and the bottom field showed a right arrow that did nothing).
#[test]
fn a_game_in_a_small_window_scrolls_only_up_and_down() {
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(77));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let mountain = |id: u128| GameCard {
        id: Uuid::from_u128(id),
        name: "Mountain".into(),
        art_name: "Mountain".into(),
        set: "M10".into(),
        number: "230".into(),
        types: "LAND".into(),
        type_line: "Basic Land — Mountain".into(),
        controller: "You".into(),
        ..GameCard::default()
    };
    let player = |id: Uuid, name: &str, battlefield: Vec<GameCard>| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        library_count: 33,
        hand_count: 6,
        battlefield,
        clock: 1200,
        flag: "se".into(),
        ..GamePlayer::default()
    };
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 1,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "You".into(),
        priority_player: "You".into(),
        hand: (0..6).map(|index| mountain(5000 + index)).collect(),
        players: vec![
            player(me, "You", vec![mountain(100)]),
            player(other, "Computer 1", Vec::new()),
        ],
        ..GameView::default()
    });
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view,
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    for (width, height) in [
        (760.0, 560.0),
        (763.0, 570.0),
        (800.0, 600.0),
        (900.0, 650.0),
        (1120.0, 760.0),
    ] {
        harness.resize(egui::vec2(width, height));
        harness.run(Vec::new());
        let sideways: Vec<_> = theme::hidden_by_scrolling(&harness.context)
            .into_iter()
            .filter(|(_, side, ..)| matches!(side, theme::Side::Left | theme::Side::Right))
            .collect();
        assert!(
            sideways.is_empty(),
            "{width} × {height}: hidden sideways {sideways:?}"
        );
    }
}

/// The stack column with a spell on it and an empty exile section, as on archvillain on
/// 2026-12-13: the pile, sized from a guess at its headings, came out 4 points over the column,
/// which scrolled for those 4 points of space. It fits now.
#[test]
fn a_spell_on_the_stack_fits_its_column_without_scrolling() {
    use crate::game::{CardZone, GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(78));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1001),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let player = |id: Uuid, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        library_count: 52,
        hand_count: 7,
        clock: 1500,
        ..GamePlayer::default()
    };
    let nighthawk = GameCard {
        id: Uuid::from_u128(6000),
        name: "Vampire Nighthawk".into(),
        art_name: "Vampire Nighthawk".into(),
        set: "M13".into(),
        number: "112".into(),
        types: "CREATURE".into(),
        type_line: "Creature — Vampire Shaman".into(),
        controller: "You".into(),
        ..GameCard::default()
    };
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 2,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "You".into(),
        priority_player: "You".into(),
        players: vec![player(me, "You"), player(other, "Computer 1")],
        stack: vec![nighthawk],
        zones: vec![CardZone {
            label: "Permanent · exile".into(),
            cards: Vec::new(),
        }],
        ..GameView::default()
    });
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view,
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    // At 1280 × 720 the pile is at its smallest and the card is cut: that scroll is real.
    for (width, height) in [(1920.0, 1080.0), (1920.0, 1054.0), (1536.0, 864.0)] {
        harness.resize(egui::vec2(width, height));
        for _ in 0..4 {
            harness.run(Vec::new());
        }
        let column: Vec<_> = theme::hidden_by_scrolling(&harness.context)
            .into_iter()
            .filter(|(rect, ..)| rect.min.x > width - 360.0 && rect.min.y > height * 0.25)
            .collect();
        assert!(column.is_empty(), "{width} × {height}: scrolls {column:?}");
    }
}

/// The owner's sideboarding screen of 2026-12-13: a 60-card deck and an empty sideboard in a
/// window about 1536 × 1077. The empty sideboard kept 40 % of the height, cutting the deck's
/// columns by a few points, and the page overflowed by its own gaps: two arrows a scroll bar
/// apart, over nothing. Now the areas take what they hold and the page fits.
#[test]
fn a_sideboard_that_fits_does_not_scroll() {
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let game = Uuid::from_u128(77);
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(Uuid::from_u128(1)),
        },
        chat_enabled: true,
        title: None,
    });
    let mut lines = vec!["24 [M10:230] Mountain".to_owned()];
    for index in 0..9 {
        lines.push(format!(
            "4 [MH2:{index}] Asmoranomardicadaistinaculdacar the {index}th"
        ));
    }
    let deck =
        crate::deck::Deck::parse(&format!("NAME:Weenie\n{}\n", lines.join("\n")), "x").unwrap();
    assert_eq!(deck.section(crate::deck::Zone::Main).total(), 60);
    harness.send(Event::Sideboard {
        game,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(600),
        deck,
    });
    // His Windows window, a maximized one under a title bar on archvillain, full screens.
    for (width, height) in [
        (1536.0, 1077.0),
        (1920.0, 1054.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
    ] {
        harness.resize(egui::vec2(width, height));
        harness.run(Vec::new());
        harness.run(Vec::new());
        let hidden = theme::hidden_by_scrolling(&harness.context);
        assert!(hidden.is_empty(), "{width} × {height}: scrolls {hidden:?}");
        let bars = theme::slack_areas(&harness.context);
        assert!(
            bars.is_empty(),
            "{width} × {height}: needless bars {bars:?}"
        );
    }
    // The editor used to cover the lobby and every other game. Make sure
    // we can leave it, switch between identical titles and return without
    // putting the editor inside the lobby's own scrolling page.
    harness.click("Lobby");
    harness.settle();
    assert!(!harness.viewer.lobby.sideboarding());
    assert!(!harness.labels().iter().any(|label| label == "Empty."));
    let other = Uuid::from_u128(78);
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1001),
            parent_table: None,
            game: other,
            player: Some(Uuid::from_u128(2)),
        },
        chat_enabled: true,
        title: None,
    });
    let second =
        crate::deck::Deck::parse("60 [M10:230] Mountain\nSB: 1 [10E:368] Island\n", "Second")
            .unwrap();
    harness.send(Event::Sideboard {
        game: other,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(600),
        deck: second,
    });
    for index in [1, 2, 1] {
        let tab = harness
            .labels()
            .into_iter()
            .find(|label| {
                label.starts_with(&format!("{index} · ")) && label.ends_with(" · sideboard")
            })
            .expect("numbered match tab");
        harness.click(&tab);
        harness.settle();
        assert!(harness.viewer.lobby.sideboarding());
        assert_eq!(
            harness.labels().iter().any(|label| label == "Empty."),
            index == 1
        );
    }
    // Restoring between games can also give us an offer without a panel.
    harness.click("Lobby");
    harness.settle();
    harness.send(Event::Sideboard {
        game: Uuid::from_u128(1002),
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(600),
        deck: crate::deck::Deck::parse("60 [M10:230] Mountain", "Restored").unwrap(),
    });
    assert!(harness.viewer.lobby.sideboarding());
    for (width, height) in [(1920.0, 1054.0), (1920.0, 1080.0)] {
        harness.resize(egui::vec2(width, height));
        harness.run(Vec::new());
        harness.run(Vec::new());
        assert!(harness.labels().iter().any(|label| label == "Empty."));
        let hidden = theme::hidden_by_scrolling(&harness.context);
        assert!(
            hidden.is_empty(),
            "Lobby {width} × {height}: scrolls {hidden:?}"
        );
        let bars = theme::slack_areas(&harness.context);
        assert!(
            bars.is_empty(),
            "Lobby {width} × {height}: needless bars {bars:?}"
        );
    }
}

/// The table's right-click menu, the longest of the client, in a game's least room: egui draws a
/// menu whole, so its foot (Leave match, Mute opponents, Keyboard shortcuts) was out of reach
/// below the window. It scrolls to its end now.
#[test]
fn a_hand_card_does_not_rise_through_a_window_over_it() {
    // Seen on macOS, 2026-12-15: with a card's details open over the opening hand, the hand's
    // cards still rose under the pointer, drawn over the details.
    use crate::game::{GameCard, GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(80));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1003),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let player = |id: Uuid, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        ..GamePlayer::default()
    };
    let card = |id: u128, name: &str| GameCard {
        id: Uuid::from_u128(id),
        name: name.into(),
        ..GameCard::default()
    };
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 1,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "You".into(),
        priority_player: "You".into(),
        players: vec![player(me, "You"), player(other, "Computer 1")],
        hand: vec![card(31, "Grizzly Bears"), card(32, "Giant Growth")],
        ..GameView::default()
    });
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view,
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    harness.resize(egui::vec2(1280.0, 800.0));
    let at = |harness: &Harness, name: &str| {
        drawn_texts(harness)
            .into_iter()
            .find(|(_, text)| text == name)
            .map(|(rect, _)| rect.center())
            .unwrap_or_else(|| panic!("{name} shows in the hand"))
    };
    let (bears, growth) = (at(&harness, "Grizzly Bears"), at(&harness, "Giant Growth"));
    // The hand keeps the card that rose, and nothing else keeps a value of this type.
    let risen = |harness: &Harness| {
        harness
            .context
            .data(|data| data.count::<(Uuid, egui::Rect)>())
    };
    let point = |harness: &mut Harness, at: Pos2| {
        for _ in 0..3 {
            harness.run(vec![egui::Event::PointerMoved(at)]);
        }
    };
    point(&mut harness, growth);
    assert_eq!(risen(&harness), 1, "a card rises under the pointer");
    harness.right_click_at(bears);
    point(&mut harness, growth);
    assert_eq!(risen(&harness), 0, "a card rose under the card details");
}

#[test]
fn the_tables_menu_is_reached_whole_in_a_small_window() {
    use crate::game::{GameEvent, GamePlayer, GameUpdate, GameView};
    let mut harness = Harness::new();
    harness.settle();
    harness.sign_in();
    let (me, other, game) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(79));
    harness.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1002),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let player = |id: Uuid, name: &str| GamePlayer {
        id,
        name: name.into(),
        human: true,
        life: 20,
        library_count: 53,
        ..GamePlayer::default()
    };
    let view = std::sync::Arc::new(GameView {
        player: Some(me),
        turn: 1,
        step: "PRECOMBAT_MAIN".into(),
        active_player: "You".into(),
        priority_player: "You".into(),
        players: vec![player(me, "You"), player(other, "Opponent")],
        ..GameView::default()
    });
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 1,
        view: view.clone(),
        kind: GameUpdate::Init,
        links: Vec::new(),
    }));
    const LAST: &str = "Keyboard shortcuts F1";
    for (width, height, tall) in [(1120.0, 560.0, true), (1920.0, 1440.0, false)] {
        harness.resize(egui::vec2(width, height));
        harness.settle();
        // A 560 pixel window at a smaller zoom can hold the whole menu. Give
        // the scroll check the same logical height as at the default game zoom.
        if tall && height / harness.context.zoom_factor() > theme::GAME_ROOM.y + 1.0 {
            harness.resize(egui::vec2(
                width,
                theme::GAME_ROOM.y * harness.context.zoom_factor(),
            ));
            harness.settle();
        }
        let screen = harness.context.input(|input| input.content_rect());
        harness.right_click_at(screen.center() - egui::vec2(screen.width() * 0.15, 20.0));
        harness.settle();
        assert!(
            harness.labels().iter().any(|label| label == LAST),
            "the menu is open: {:?}",
            harness.labels()
        );
        let found = harness.problems();
        assert!(found.is_empty(), "{width} × {height}: {found:#?}");
        assert_eq!(
            screen.contains_rect(harness.rect_of(LAST)),
            !tall,
            "its foot"
        );
        if tall {
            let inside = harness.rect_of("Hold priority").center();
            harness.run(vec![
                egui::Event::PointerMoved(inside),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -2_000.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            harness.settle();
            assert!(screen.contains_rect(harness.rect_of(LAST)), "reached");
            let found = harness.problems();
            assert!(found.is_empty(), "at its end: {found:#?}");
            // A click at the top of its bar scrolls it back, the menu still open in its place
            // (the review of 0.2.0-rc.17: egui closes a menu on any click, its bar's too).
            let menu = crate::theme::hidden_by_scrolling(&harness.context)
                .into_iter()
                .find(|(_, side, _, layer)| {
                    *side == crate::theme::Side::Top && layer.order == egui::Order::Foreground
                })
                .expect("the menu scrolled")
                .3;
            let place = |harness: &Harness| {
                harness
                    .context
                    .memory(|memory| memory.area_rect(menu.id))
                    .expect("the menu is open")
            };
            let before = place(&harness);
            harness.click_at(egui::pos2(before.right() - 9.0, before.top() + 12.0));
            harness.settle();
            assert!(harness.labels().iter().any(|label| label == LAST), "open");
            assert_eq!(place(&harness), before, "in its place");
            assert!(!screen.contains_rect(harness.rect_of(LAST)), "at its top");
        }
        harness.key(egui::Key::Escape);
        assert!(!harness.labels().iter().any(|label| label == LAST));
    }

    // Out of a multiplayer game, the same menus keep viewing and leaving available.
    harness.resize(egui::vec2(1120.0, 560.0));
    let mut out = (*view).clone();
    out.players[0].left = true;
    out.players.push(player(Uuid::from_u128(3), "Third"));
    out.active_player = "Opponent".into();
    out.priority_player = "Opponent".into();
    harness.send(Event::Game(GameEvent {
        game,
        message_id: 2,
        view: std::sync::Arc::new(out),
        kind: GameUpdate::View,
        links: Vec::new(),
    }));
    harness.settle();
    let screen = harness.context.input(|input| input.content_rect());
    for context_menu in [false, true] {
        if context_menu {
            harness.right_click_at(screen.center() - egui::vec2(screen.width() * 0.15, 20.0));
        } else {
            harness.click("Game actions");
        }
        harness.settle();
        let labels = harness.labels();
        assert!(screen.contains_rect(harness.rect_of(LAST)));
        let found = harness.problems();
        assert!(found.is_empty(), "eliminated player menu: {found:#?}");
        for label in ["Leave match…", "Mute opponents", "You are out of the game."] {
            assert!(
                labels.iter().any(|text| text == label),
                "missing {label} in {labels:?}"
            );
        }
        for label in ["Hold priority", "Auto-pass", "Full control", "Concede"] {
            assert!(
                !labels.iter().any(|text| text == label),
                "unexpected {label}"
            );
        }
        harness.key(egui::Key::Escape);
    }
}

#[test]
fn server_replay_opens_steps_and_stops_without_leaving_a_match() {
    use crate::server_replay::Command;
    let mut h = Harness::new();
    h.settle();
    h.sign_in();
    let game = Uuid::from_u128(710);
    h.send(Event::History(vec![crate::lobby::FinishedMatch {
        tournament: None,
        replays: vec![game],
        name: "Saved match".into(),
        mode: "Duel".into(),
        format: "Modern".into(),
        players: "One, Two".into(),
        result: "1-0".into(),
        rated: false,
        start: None,
        end: None,
    }]));
    h.click("Match history");
    h.click("Replay");
    let requested =
        |h: &Harness, expected| {
            assert!(
                h._requests.as_ref().unwrap().try_iter().any(
                    |r| matches!(r, Request::Replay(id, cmd) if id == game && cmd == expected)
                ),
                "{expected:?}"
            );
        };
    requested(&h, Command::Open);
    let frame = crowded_view(Uuid::from_u128(1), Uuid::from_u128(2));
    h.send(Event::ReplayFrame(game, frame.clone()));
    h.settle();
    assert!(
        h.nodes()
            .iter()
            .any(|(label, _, _, disabled)| label == "Previous" && *disabled)
    );
    h.click("Next");
    requested(&h, Command::Next);
    for (name, align, step) in [
        ("Previous", Command::Previous, Command::Previous),
        ("Skip forward 10", Command::Next, Command::Skip),
    ] {
        h.send(Event::ReplayFrame(game, frame.clone()));
        h.click(name);
        requested(&h, align);
        h.send(Event::ReplayFrame(game, frame.clone()));
        h.settle();
        requested(&h, step);
    }
    h.click("Close replay");
    requested(&h, Command::Stop);
    h.send(Event::ReplayFrame(game, frame));
    assert!(!h.viewer.lobby.in_game());
}

#[test]
fn a_long_yes_no_question_leaves_its_answers_in_sight() {
    use crate::game::{GameEvent, GamePrompt, GameUpdate};
    let mut h = Harness::new();
    h.settle();
    h.sign_in();
    h.resize(theme::GAME_ROOM);
    let me = Uuid::from_u128(1);
    let game = Uuid::from_u128(77);
    h.send(Event::OpenGame {
        deck: None,
        start: crate::game::StartedGame {
            table: Uuid::from_u128(1000),
            parent_table: None,
            game,
            player: Some(me),
        },
        chat_enabled: true,
        title: None,
    });
    let view = crowded_view(me, Uuid::from_u128(2));
    let question = GamePrompt::Question {
        message: "Whenever Myr Battlesphere attacks, you may tap X untapped Myr you control. If you do, Myr Battlesphere gets +X/+0 until end of turn and deals X damage to the player or planeswalker it’s attacking.".into(),
        yes: "Yes".into(), no: "No".into(), auto_answer: Some("Myr Battlesphere".into()),
        original_id: Some(Uuid::from_u128(9)),
    };
    for (message_id, kind) in [(1, GameUpdate::Init), (2, GameUpdate::Prompt(question))] {
        h.send(Event::Game(GameEvent {
            game,
            message_id,
            view: view.clone(),
            kind,
            links: Vec::new(),
        }));
    }
    h.settle();
    h.click("No");
    assert!(
        h._requests
            .as_ref()
            .unwrap()
            .try_iter()
            .any(|r| matches!(r, Request::Answer { .. }))
    );
}
