use crate::theme::ShowScroll;
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, RichText};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::card_images::CardImages;
use crate::catalogue::{DeckSummary, ServerProfile, Store};
use crate::client::{AccountAction, perform_account_action, validate_login_name};
use crate::deck::{Deck, Zone};
use crate::game::{GamePreferences, plain_text};
use crate::game_ui::{MatchAction, MatchPanel, MatchSession, StackSkip};
use crate::ignore::IgnoreList;
use crate::keys::Keymap;
use crate::lobby::{
    Attack, CLOCK_BUFFER, CLOCK_MINUTES, ComputerKind, ComputerSeat, FinishedMatch, LobbySnapshot,
    MULLIGANS, MatchDraft, MatchOptions, MatchRules, Range, RoomRoster, SKILL_LEVELS,
    TABLE_FILTERS, Table, TableFilter, WaitingTable,
};
use crate::lobby_session::{ChatRoom, Event, Request, Session};
use crate::native_file::{self, Answer, DECK_FILES, Filter, Pending, TEXT_FILES};
use crate::notice::Held;
use crate::theme;
use crate::tournament::{
    CUSTOM_CUBE, DraftTiming, JumpstartPacks, TOURNAMENT_DRAFT, TournamentComputer,
    TournamentDraft, TournamentOptions, validate_cube_deck,
};
use crate::tournament_ui::{DraftScreen, LimitedEditor, TournamentScreen};
use crate::wire::{ChatEvent, JoinedTable};

/// Said beside a password: XMage servers take sign-ins over plain TCP (JBoss Remoting's
/// bisocket, with no encryption to offer), so the client can't encrypt them either.
const UNENCRYPTED: &str = "XMage servers don't encrypt the connection: use a password you use \
                           nowhere else, or a guest name.";
const UNENCRYPTED_WHY: &str = "The XMage server protocol sends passwords and reset codes as \
                               plain text, as the stock client does too; anyone who can see the \
                               traffic between you and the server could read them.";

const BETA: &str = "beta.xmage.today:17171";
/// A server on this computer, as the XMage launcher starts one.
const LOCAL: &str = "localhost:17171";

/// The servers the connection screen offers, as the stock client's connect dialog offers its BETA
/// and LOCAL buttons (its xmage.de, US, EU and Other buttons are off in 1.4.63-V2, and those
/// servers didn't answer on 2026-11-29): name, address, and what it is.
const STANDARD_SERVERS: [(&str, &str, &str); 2] = [
    (
        "XMage Beta",
        BETA,
        "The public XMage server: play with anyone, as a guest under any name.",
    ),
    (
        "This computer",
        LOCAL,
        "An XMage server running on this computer, such as one the XMage launcher starts; it has \
         computer opponents.",
    ),
];

/// Which of the standard servers an address is, if any.
fn standard_server(address: &str) -> Option<usize> {
    let address = address.trim();
    let local = ["localhost:17171", "127.0.0.1:17171", "[::1]:17171"];
    STANDARD_SERVERS.iter().position(|(_, standard, _)| {
        address.eq_ignore_ascii_case(standard)
            || (*standard == LOCAL
                && local
                    .iter()
                    .any(|alias| address.eq_ignore_ascii_case(alias)))
    })
}

pub struct Lobby {
    /// Another server chosen on the connection screen, its address still to be typed.
    other_server: bool,
    server: String,
    guest: String,
    password: String,
    profiles: Vec<ServerProfile>,
    account: Option<AccountDialog>,
    account_job: Option<Receiver<Result<&'static str>>>,
    reconnect: Option<Reconnect>,
    session: Option<Session>,
    snapshot: Option<LobbySnapshot>,
    /// Every table you wait at, each with its own waiting room, as the stock client opens a
    /// waiting window for each.
    waiting: Vec<Waiting>,
    /// The waiting room on screen, by table; none for the lobby.
    shown_table: Option<Uuid>,
    /// Every open game, played or watched, in the order they opened.
    games: Vec<MatchPanel>,
    /// The F6 auto-passes running as the session ended, for the same games after a reconnect.
    stack_skips: Vec<StackSkip>,
    /// Your record on this device by format, deck and opponents, read when Match history opens.
    record: Option<[Vec<(String, crate::catalogue::Tally)>; 3]>,
    /// The replay file being chosen with Open replay…, while its dialog is open.
    replay_file: Option<crate::native_file::Pending>,
    /// The game on screen, or the lobby when none.
    current: Option<Uuid>,
    tournaments: Vec<TournamentScreen>,
    selected_tournament: Option<Uuid>,
    show_tournament: bool,
    /// The stock tray message of a waiting room's last change, to show while the window
    /// is not in front.
    seat_message: Option<&'static str>,
    /// The tournament screen was closed (the stock Close Window): the lobby shows while the
    /// tournament goes on, with a tab to bring it back.
    tournament_closed: bool,
    preferences: GamePreferences,
    /// MTG Arena's full control: every stop on until it's turned off, never saved.
    full_control: bool,
    keymap: Keymap,
    /// Whether lands are tapped for payments without Auto-pay (setting "auto-tap").
    auto_tap: bool,
    /// The chat filter's level, kept on this device as the stock client keeps it.
    profanity: crate::profanity::Level,
    /// Passing by yourself when nothing can be played (setting "smart-stops").
    smart_stops: bool,
    /// The recap of the other players' turns when yours starts (setting "turn-recap", on
    /// unless turned off).
    turn_recap: bool,
    /// The auto-passes as buttons over a game's buttons instead of in its Auto-pass menu
    /// (setting "auto-pass-buttons", off unless turned on).
    auto_pass_buttons: bool,
    /// The deck Play vs computer uses, by id (setting "play-deck"); none for the deck open in
    /// Decks.
    play_deck: Option<String>,
    /// The saved decks for that choice, read again while the choice is open.
    play_decks: Vec<DeckSummary>,
    /// The deck open in Decks while it is saved (`Editor::saved_deck_id`), which Play vs
    /// computer plays when no deck is chosen beside it.
    open_deck: Option<String>,
    /// One editor per game, including tables restored between games without a panel.
    sideboards: Vec<Sideboard>,
    leave_match: Option<LeaveMatch>,
    /// What the create form's Settings menu did, and whether it failed.
    form_notice: Held<(String, bool)>,
    /// A quick match against the computer waits to start once its table is ready.
    quick_start: bool,
    /// The table Play vs computer opened, started once it is ready.
    quick_table: Option<Uuid>,
    dialog: Option<Dialog>,
    submitted: Option<Dialog>,
    notice: Held<(String, bool)>,
    /// Messages from the server, each shown in a dialog until closed, oldest first.
    server_messages: std::collections::VecDeque<(String, String)>,
    busy: bool,
    disconnecting: bool,
    close_after_disconnect: bool,
    /// Disconnect once the matches and tournament you quit are left, staying open.
    disconnect_after_quit: bool,
    /// The stock exit or disconnect confirm, while it is open.
    leaving: Option<Leaving>,
    /// The sessions XMage may restore, by `restore_key`: kept on connecting, forgotten on a
    /// full disconnect, as stock MagePreferences keeps them.
    restore_sessions: std::collections::BTreeMap<String, String>,
    /// Forget this session's restore once it ends: you quit your tables.
    forget_session: bool,
    /// The stock "Automatically connect to this server next time".
    auto_connect: bool,
    /// Auto-connect is still to be tried on this start.
    auto_connect_due: bool,
    only_open: bool,
    /// The stock lobby's table filters, saved on this device.
    table_filter: TableFilter,
    table_sort: TableSort,
    /// The table list's order the other way round.
    table_sort_reversed: bool,
    /// The stock client's ignore list, per server, and whether it needs saving.
    ignore: IgnoreList,
    ignore_changed: bool,
    filters_open: bool,
    /// An invite to a table, kept until the lobby lists the tables of its server.
    invite: Option<crate::invite::Invite>,
    /// Join from invite's link field, while it is open.
    invite_entry: Option<String>,
    /// When the invited table was first missing from the list: a table made a moment ago shows
    /// after a refresh, so the invite waits a few seconds for one before giving up.
    invite_missed: Option<std::time::Instant>,
    query: String,
    page: LobbyPage,
    roster: Option<RoomRoster>,
    history: Option<Vec<FinishedMatch>>,
    player_search: String,
    history_search: String,
    /// The players list's order (a stock column) and whether it is reversed.
    player_sort: (usize, bool),
    /// The finished matches' order (a stock column) and whether it is reversed.
    history_sort: (usize, bool),
    /// When the players list and the finished matches were last asked for, to ask again
    /// every 10 and 30 s while they show, as the stock lobby does.
    players_at: Option<Instant>,
    history_at: Option<Instant>,
    /// A list asked for by its Refresh button, whose answer ends the wait; a timed one
    /// leaves the lobby as it is.
    list_asked: bool,
    lobby_chat: RoomChat,
}

/// The table list's order: any of the stock lobby's columns, each either way, as a click on
/// its header sorts it; or the server's order, as the third click leaves it.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
enum TableSort {
    /// The order the server lists them in.
    #[default]
    Server,
    /// Tables you can join first, then those you can watch.
    Open,
    /// Matches, then tournaments (the stock M/T column).
    Kind,
    Name,
    Format,
    Mode,
    /// Most open seats first.
    Seats,
    Owner,
    Info,
    Status,
    Password,
    /// The stock Created / Started column, newest first.
    Created,
    Skill,
    Rated,
    QuitRatio,
    MinimumRating,
}

impl TableSort {
    const ALL: [Self; 16] = [
        Self::Server,
        Self::Open,
        Self::Kind,
        Self::Name,
        Self::Format,
        Self::Mode,
        Self::Seats,
        Self::Owner,
        Self::Info,
        Self::Status,
        Self::Password,
        Self::Created,
        Self::Skill,
        Self::Rated,
        Self::QuitRatio,
        Self::MinimumRating,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Server => "Server order",
            Self::Open => "Open first",
            Self::Kind => "Match or tournament",
            Self::Name => "Name",
            Self::Format => "Deck type",
            Self::Mode => "Game type",
            Self::Seats => "Open seats",
            Self::Owner => "Owner / players",
            Self::Info => "Info",
            Self::Status => "Status",
            Self::Password => "Password",
            Self::Created => "Created / started",
            Self::Skill => "Skill level",
            Self::Rated => "Rated",
            Self::QuitRatio => "Quit %",
            Self::MinimumRating => "Minimum rating",
        }
    }

    /// Puts `tables` in this order, the other way round with `reversed`.
    fn apply(self, tables: &mut [&Table], reversed: bool) {
        let skill = |table: &Table| match table.skill.as_str() {
            "BEGINNER" => 0,
            "CASUAL" => 1,
            "SERIOUS" => 2,
            _ => 3,
        };
        let number = |text: &str| {
            text.trim_end_matches('%')
                .trim()
                .parse::<i64>()
                .unwrap_or(0)
        };
        match self {
            Self::Server => return,
            Self::Open => tables.sort_by_key(|table| (!table.can_join(), !table.can_watch())),
            Self::Kind => tables.sort_by_key(|table| table.tournament),
            Self::Name => tables.sort_by_key(|table| table.display_name().to_lowercase()),
            Self::Format => tables.sort_by(|a, b| a.deck_format.cmp(&b.deck_format)),
            Self::Mode => tables.sort_by(|a, b| a.game_mode.cmp(&b.game_mode)),
            Self::Seats => tables.sort_by_key(|table| {
                std::cmp::Reverse(table.total_seats.saturating_sub(table.occupied_seats))
            }),
            Self::Owner => tables.sort_by_key(|table| table.controller.to_lowercase()),
            Self::Info => tables.sort_by(|a, b| a.info.cmp(&b.info)),
            Self::Status => tables.sort_by(|a, b| a.state_text.cmp(&b.state_text)),
            Self::Password => tables.sort_by_key(|table| !table.passworded),
            Self::Created => {
                tables.sort_by_key(|table| std::cmp::Reverse(table.created.unwrap_or(i64::MIN)))
            }
            Self::Skill => tables.sort_by_key(|table| skill(table)),
            Self::Rated => tables.sort_by_key(|table| !table.rated),
            Self::QuitRatio => tables.sort_by_key(|table| number(&table.quit_ratio)),
            Self::MinimumRating => tables.sort_by_key(|table| number(&table.minimum_rating)),
        }
        if reversed {
            tables.reverse();
        }
    }
}

/// The setting key of the table list's order and its direction.
const TABLE_SORT_SETTING: &str = "table-sort";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LobbyPage {
    #[default]
    Tables,
    Chat,
    History,
}

struct AccountDialog {
    register: bool,
    username: String,
    email: String,
    code: String,
    password: String,
    confirmation: String,
    message: Held<(String, bool)>,
}

struct Reconnect {
    message: String,
    connecting: bool,
    /// Failed tries since the connection was lost, and when the next automatic one starts,
    /// as MTG Arena reconnects by itself; none once the delays are used up.
    attempts: usize,
    next_at: Option<Instant>,
}

/// Seconds before each automatic reconnect: soon at first, then less often, within the time
/// XMage keeps a lost session.
const RECONNECT_DELAYS: [u64; 5] = [1, 3, 10, 30, 60];

struct Waiting {
    joined: JoinedTable,
    owner: bool,
    details: Option<WaitingTable>,
    chat: RoomChat,
    /// The player you are asked to confirm opening the table again without.
    removing: Option<String>,
}

#[derive(Default)]
pub(crate) struct RoomChat {
    ready: bool,
    messages: VecDeque<ChatEvent>,
    outbox: crate::chat_text::Outbox,
    show_status: bool,
}

impl RoomChat {
    fn connection_lost(&mut self) {
        self.outbox.interrupted();
        crate::chat_text::archive(&mut self.messages);
    }

    /// A reply from this device, such as to /ignore, shown without the server.
    fn reply(&mut self, text: String) {
        self.outbox.sent();
        let id = crate::chat_text::local_id(&self.messages);
        self.receive(ChatEvent {
            room: Uuid::nil(),
            message_id: id,
            kind: "USER_INFO".into(),
            sender: String::new(),
            message: text,
            time: None,
            turn: None,
            colour: None,
            sound: None,
        });
    }

    fn receive(&mut self, mut event: ChatEvent) {
        if self
            .messages
            .iter()
            .any(|entry| entry.room == event.room && entry.message_id == event.message_id)
        {
            return;
        }
        if self.messages.len() >= 300 {
            self.messages.pop_front();
        }
        if let Some(sound) = event
            .sound
            .as_deref()
            .and_then(crate::sounds::Sound::of_chat)
        {
            crate::sounds::play(sound);
        }
        event.message = plain_text(&event.message);
        self.messages.push_back(event);
    }

    /// The messages and the box to write in. `fill` stretches them over the space given, as in
    /// a frame of their own; otherwise the messages take a moderate height.
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        placeholder: &str,
        busy: bool,
        fill: bool,
        (store, images, me): (&Store, &mut CardImages, &str),
    ) -> Option<String> {
        if !self.ready {
            ui.weak("Chat is unavailable.");
            return None;
        }
        ui.checkbox(&mut self.show_status, "Show connection notices");
        // The box to write in, with the spacing above it, and the hint under it.
        let input_row = ui.spacing().interact_size.y
            + ui.text_style_height(&egui::TextStyle::Small)
            + 2.0 * ui.spacing().item_spacing.y;
        let height = if fill {
            (ui.available_height() - input_row - ui.spacing().item_spacing.y).max(120.0)
        } else {
            (ui.available_height() - 70.0).clamp(160.0, 470.0)
        };
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt(id)
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_scroll(ui, |ui| {
                crate::sizes::use_chat_font(ui);
                for entry in self
                    .messages
                    .iter()
                    .filter(|entry| self.show_status || entry.kind != "STATUS")
                {
                    // The time and speaker first, in the stock chat's colours.
                    let lead = crate::chat_text::lead(ui, entry, entry.sender == me);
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
        self.outbox.show_failure(ui);
        let send = ui
            .horizontal(|ui| {
                // Never turned off and always under the same id, so the keyboard stays in
                // the box while requests come and go.
                let mut field = crate::theme::singleline(ui, &mut self.outbox.draft)
                    .id(egui::Id::new((id, "input")))
                    .char_limit(500)
                    .hint_text(placeholder);
                if fill {
                    // Across the frame, leaving room for Send.
                    field = field.desired_width(ui.available_width() - 84.0);
                }
                let input = ui.add(field);
                let enabled = !self.outbox.draft.trim().is_empty();
                let submit = ui.add_enabled(enabled, egui::Button::new("Send")).clicked()
                    || (enabled
                        && input.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                if submit {
                    input.request_focus();
                }
                submit
            })
            .inner;
        ui.label(
            RichText::new(crate::chat_text::HINT)
                .small()
                .color(theme::palette().muted),
        );
        if send {
            self.outbox.submit();
        }
        // Sent now, or once the server has answered a request still out.
        if busy {
            return None;
        }
        self.outbox.take_next()
    }
}

/// The least height the sideboard's two picture areas share, and its lists get: a smaller
/// window scrolls the page instead, with the areas whole in it.
const PICTURES_LEAST: f32 = 340.0;
const LIST_LEAST: f32 = 200.0;

struct Sideboard {
    game: Uuid,
    original: Deck,
    deck: Deck,
    deadline: Instant,
    submitted: bool,
    attention: bool,
    /// Whether the deck and sideboard show as card pictures, as MTG Arena shows them, or as
    /// the stock lists.
    pictures: bool,
    details: crate::tournament_ui::CardDetails,
    /// How tall the deck's and the sideboard's pictures were last frame, so the two areas
    /// share the room by what they hold: an empty sideboard keeps no room the deck needs.
    needs: [f32; 2],
}

impl Sideboard {
    fn pending(&self) -> bool {
        !self.submitted && self.deadline > Instant::now()
    }

    /// The page scrolls as a whole when the window is too small for its parts, each area
    /// keeping a usable height.
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        store: &Store,
        images: &mut CardImages,
    ) -> Result<Option<Request>> {
        let view = ui.available_height();
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("match-sideboard-page")
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| self.show_page(ui, view, busy, store, images))
            .inner
    }

    fn show_page(
        &mut self,
        ui: &mut egui::Ui,
        view: f32,
        busy: bool,
        store: &Store,
        images: &mut CardImages,
    ) -> Result<Option<Request>> {
        let top = ui.cursor().top();
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let editing = !busy && !self.submitted && !remaining.is_zero();
        ui.heading("Sideboard");
        if self.submitted {
            ui.label("Deck submitted. Waiting for the next game.");
        } else if remaining.is_zero() {
            ui.label("Sideboarding time has ended. Waiting for XMage.");
        } else {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
            ui.label(format!(
                "{} remaining",
                crate::theme::counted(seconds, "second", "seconds")
            ));
        }
        let action = ui
            .horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(editing, egui::Button::new("Submit deck"))
                    .clicked()
                {
                    Some(Request::SubmitSideboard {
                        game: self.game,
                        deck: self.deck.clone(),
                    })
                } else if ui
                    .add_enabled(!busy, egui::Button::new("Leave match"))
                    .clicked()
                {
                    Some(Request::QuitMatch(self.game))
                } else {
                    if ui
                        .add_enabled(
                            editing && self.deck != self.original,
                            egui::Button::new("Reset changes"),
                        )
                        .clicked()
                    {
                        self.deck = self.original.clone();
                    }
                    None
                }
            })
            .inner;
        let mut move_card = None;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.pictures, true, "Pictures");
            ui.selectable_value(&mut self.pictures, false, "List");
        });
        crate::tournament_ui::deck_curve(
            ui,
            "sideboard-curve",
            &self.deck,
            store,
            &mut self.details,
        );
        if self.pictures {
            // As MTG Arena lays it out: the deck on top and the sideboard below, each in its
            // own area of fixed height; a click moves a copy across.
            // What is left of the window under the two titles, shared out; a small window
            // gives each area less, its pictures scrolling, never areas past the window. Each
            // zone takes its title, a gap, its area and, between the two, a gap and 4 points
            // (egui counts the gap before a space as the page's): counted exactly, the page
            // fits the window and doesn't scroll over its empty foot (the owner, 2026-12-13).
            let gap = ui.spacing().item_spacing.y;
            let title = ui.text_style_height(&egui::TextStyle::Body) + gap;
            let used = ui.cursor().top() - top;
            let room = view - used - 2.0 * title - gap - 4.0;
            let least = ui.text_style_height(&egui::TextStyle::Body);
            let [deck, side] = self.needs.map(|need| need.max(least));
            // Each takes what it holds when both fit; otherwise the one that holds less keeps
            // all of it up to its share, and the other scrolls in the rest. A window too small
            // for even that scrolls the page alone, the areas whole in it, not one scroll
            // inside another (the owner, 2026-12-13).
            let whole = room < PICTURES_LEAST;
            let heights = if deck + side <= room {
                [deck, side]
            } else if side <= room * 0.4 {
                [room - side, side]
            } else if deck <= room * 0.6 {
                [deck, room - deck]
            } else {
                [room * 0.6, room * 0.4]
            };
            for (place, (zone, title, hint)) in [
                (
                    Zone::Main,
                    "Main deck",
                    "Click to move a copy to the sideboard.",
                ),
                (
                    Zone::Sideboard,
                    "Sideboard",
                    "Click to move a copy to the main deck.",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                ui.strong(format!("{title} · {}", self.deck.section(zone).total()));
                // The pictures keep the bar's room whether it shows or not: laid out narrower
                // when it showed, they measured a row taller and kept an area short of them,
                // its bar and arrow up for nothing once the window grew (review, 2026-12-13).
                let width = ui.available_width() - ui.spacing().scroll.allocated_width();
                let pictures = |ui: &mut egui::Ui| {
                    ui.set_max_width(width);
                    let chosen = crate::tournament_ui::picture_columns(
                        ui,
                        ("match-sideboard-card", zone),
                        &self.deck.section(zone).entries,
                        |_| true,
                        editing,
                        |_| Some(((), hint)),
                        store,
                        &mut self.details,
                        images,
                    );
                    if let Some((index, ())) = chosen {
                        move_card = Some((zone, index));
                    }
                };
                // A window too small for the two areas scrolls the page alone, the areas whole
                // in it, not one scroll inside another (the owner, 2026-12-13). Down only: the
                // columns wrap into rows to the area's width.
                let need = if whole {
                    ui.scope(pictures).response.rect.height()
                } else {
                    egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .id_salt(("match-sideboard-pictures", zone))
                        .auto_shrink([false, false])
                        .max_height(heights[place])
                        .show_scroll(ui, pictures)
                        .content_size
                        .y
                };
                // To the whole point above: at a zoom between steps the pictures come out a
                // fraction over what was kept, and an area that much short showed a bar for
                // nothing (seen in the sweep at 100 % fitted to the window, 2026-12-13).
                let need = need.ceil();
                if (need - self.needs[place]).abs() > 0.5 {
                    self.needs[place] = need;
                    ui.ctx().request_repaint();
                }
                if place == 0 {
                    ui.add_space(4.0);
                }
            }
            if let Some((zone, index)) = move_card {
                self.deck.move_copy(zone, index)?;
            }
            return Ok(action);
        }
        let title = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let used = ui.cursor().top() - top;
        // Too small a window scrolls the page alone, the lists whole in it, as the pictures.
        let room = view - used - title;
        let whole = room < LIST_LEAST;
        ui.columns(2, |columns| {
            for (column, (zone, name, action)) in columns.iter_mut().zip([
                (Zone::Main, "Main deck", "To sideboard"),
                (Zone::Sideboard, "Sideboard", "To main deck"),
            ]) {
                let section = self.deck.section(zone);
                column.strong(format!("{name} · {}", section.total()));
                let mut lines = |ui: &mut egui::Ui| {
                    for (index, entry) in section.entries.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("{} × {}", entry.quantity, entry.name))
                                .on_hover_text(format!("[{}:{}]", entry.set_code, entry.number));
                            if ui.add_enabled(editing, egui::Button::new(action)).clicked() {
                                move_card = Some((zone, index));
                            }
                        });
                    }
                };
                if whole {
                    lines(column);
                } else {
                    egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .id_salt(("match-sideboard", zone))
                        .max_height(room)
                        .show_scroll(column, lines);
                }
            }
        });
        if let Some((zone, index)) = move_card {
            self.deck.move_copy(zone, index)?;
        }
        Ok(action)
    }
}

enum LeaveMatch {
    /// Leave one match, or stop watching one game.
    Game(Uuid),
}

/// The setting key of the sessions XMage may restore, by server and user name.
const RESTORE_SESSIONS: &str = "restore-sessions";
/// The server restores a game without resending the deck. This local copy is
/// only for the player's tracker, choice ordering and record. The session worker
/// still takes deck submissions and sideboarding information from XMage.
#[derive(serde::Serialize, serde::Deserialize)]
struct GameDeck {
    game: Uuid,
    table: Uuid,
    player: Uuid,
    deck: Deck,
}

/// The setting key of the stock "Automatically connect to this server next time".
const AUTO_CONNECT: &str = "auto-connect";
/// The port XMage servers listen on, used when an address names none (stock ConnectDialog).
pub const DEFAULT_PORT: u16 = 17171;

/// Where the session XMage may restore is kept: one per server and user name.
fn restore_key(server: &str, user: &str) -> String {
    format!(
        "{}\n{}",
        server.trim().to_ascii_lowercase(),
        user.trim().to_ascii_lowercase()
    )
}

/// The server address as connected to: the address with XMage's port added when it names
/// none, as stock fills in 17171.
pub fn server_address(server: &str) -> Result<String> {
    let server = server.trim();
    ensure!(!server.is_empty(), "Please provide a server address");
    // An IPv6 address in brackets, or a host name or IPv4 address, with or without a port.
    let (host, port) = match server.rsplit_once(':') {
        Some((host, port))
            if !host.ends_with(':') && (!host.contains(':') || host.ends_with(']')) =>
        {
            (host, Some(port))
        }
        _ => (server, None),
    };
    ensure!(!host.is_empty(), "Please provide a server address");
    match port {
        None => Ok(format!("{server}:{DEFAULT_PORT}")),
        Some(port) => {
            ensure!(!port.trim().is_empty(), "Please provide a port number");
            ensure!(
                port.parse::<u16>().is_ok_and(|port| port >= 1),
                "Invalid port number"
            );
            Ok(server.to_owned())
        }
    }
}

/// Leaving the server with tables open: the stock exit and disconnect confirm.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Leaving {
    Exit,
    Disconnect,
}

enum Dialog {
    Create {
        options: MatchOptions,
        decks: DeckPicker,
        computers: Vec<ComputerDraft>,
    },
    CreateTournament {
        options: Box<TournamentOptions>,
        decks: DeckPicker,
        sets: Vec<(String, String)>,
        set_search: String,
        imports: TournamentFiles,
    },
    Join {
        table: Table,
        password: String,
        decks: DeckPicker,
    },
}

#[derive(Default)]
struct TournamentFiles {
    cube: TournamentFile,
    jumpstart: TournamentFile,
}

#[derive(Default)]
struct TournamentFile {
    /// The chosen file's name, once it loaded.
    name: Option<String>,
    status: String,
    pending: Option<Pending>,
}

impl TournamentFile {
    fn show<T>(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        filter: Filter,
        loaded: &mut Option<T>,
        read: impl FnOnce(&Path) -> Result<(T, String)>,
    ) {
        if let Some(pending) = &self.pending {
            match pending.answer() {
                Answer::Waiting => {}
                Answer::Cancelled => self.pending = None,
                Answer::Chosen(path) => {
                    self.pending = None;
                    (*loaded, self.name, self.status) = match read(&path) {
                        Ok((value, status)) => (
                            Some(value),
                            path.file_name()
                                .map(|name| name.to_string_lossy().into_owned()),
                            status,
                        ),
                        Err(error) => (None, None, format!("{error:#}")),
                    };
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            let label = if loaded.is_some() {
                "Choose another file…"
            } else {
                "Choose a file…"
            };
            if ui
                .add_enabled(self.pending.is_none(), egui::Button::new(label))
                .clicked()
            {
                self.pending = Some(native_file::open(ui.ctx(), title, &[filter]));
            }
            if self.pending.is_some() {
                ui.weak("Waiting for the file dialog…");
            } else if let Some(name) = self.name.as_ref().filter(|_| loaded.is_some()) {
                ui.label(name);
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

#[derive(Clone, Copy)]
struct ComputerDraft {
    kind: ComputerKind,
    skill: i32,
    deck_index: usize,
}

struct DeckPicker {
    decks: Vec<DeckSummary>,
    selected: usize,
    /// The chosen deck's legality in the table's format, kept until either changes.
    checked: Option<(usize, String, crate::legality::Check)>,
    /// The chosen deck's printings XMage's card list lacks, kept until the choice changes.
    xmage: Option<(usize, Option<Vec<crate::catalogue::MissingPrinting>>)>,
    /// Why fixing the chosen deck's printings failed, shown until closed.
    fix_error: Held<String>,
    /// The stock player panel's Generate: the colours chosen while it is open, and why the
    /// last try failed.
    generate: Option<Vec<char>>,
    generate_error: Option<String>,
}

// The setting key of the deck last chosen for a table, by its saved deck's ID.
use crate::catalogue::TABLE_DECK_SETTING as TABLE_DECK;

impl DeckPicker {
    /// Starts at the deck chosen for a table last time, else the deck open in Decks, else the
    /// newest.
    fn new(store: &Store) -> Result<Self> {
        let decks = store.decks()?;
        let position = |id: &str| decks.iter().position(|item| item.id == id);
        let last: Option<String> = store.setting(TABLE_DECK)?.flatten();
        let selected = match last.as_deref().and_then(position) {
            Some(index) => index,
            None => store
                .active_deck()?
                .and_then(|(deck, _)| position(&deck.id))
                .unwrap_or_default(),
        };
        Ok(Self {
            decks,
            selected,
            checked: None,
            xmage: None,
            fix_error: Held::default(),
            generate: None,
            generate_error: None,
        })
    }

    /// Leaves out a deck deleted in Decks, each choice (yours and the computers') staying on
    /// its deck, or going to the first deck when it was the deleted one.
    fn forget(&mut self, id: &str, computers: &mut [ComputerDraft]) {
        let Some(gone) = self.decks.iter().position(|deck| deck.id == id) else {
            return;
        };
        self.decks.remove(gone);
        let follow = |index: &mut usize| {
            if *index > gone {
                *index -= 1;
            } else if *index == gone {
                *index = 0;
            }
        };
        follow(&mut self.selected);
        for computer in computers {
            follow(&mut computer.deck_index);
        }
        self.checked = None;
        self.xmage = None;
    }

    /// The stock player panel's Generate: a random deck of the table's format in the colours
    /// chosen, saved to your decks and chosen for the table. A Commander or Brawl table's deck
    /// has its commander, in the sideboard as XMage keeps it.
    fn generate_fields(&mut self, ui: &mut egui::Ui, store: &Store, deck_format: &str) {
        let Some(colours) = &mut self.generate else {
            // The generator's commander is a legendary creature, as stock's Commander box picks
            // one; an Oathbreaker deck needs a planeswalker and its signature spell, and a Tiny
            // Leaders deck 50 cards of mana value 3 or less, which it doesn't make.
            let unmade = ["Oathbreaker", "Tiny Leaders"]
                .iter()
                .any(|kind| deck_format.contains(kind));
            if ui
                .add_enabled(!unmade, egui::Button::new("Generate deck…").small())
                .on_hover_text(
                    "Make a random deck for this table's format, as the stock client's \
                     Generate does; it is saved to your decks.",
                )
                .on_disabled_hover_text(
                    "The generator makes a legendary creature the commander, so XMage would \
                     refuse its deck in this format.",
                )
                .clicked()
            {
                self.generate = Some(crate::deck_generator::Options::default().colours);
                self.generate_error = None;
            }
            return;
        };
        let mut generate = false;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Colours");
            // The mana symbols as toggles, as the Decks tab's generator shows them.
            for colour in crate::lands::COLOURS {
                let on = colours.contains(&colour);
                let response = ui.add(
                    egui::Button::new("")
                        .selected(on)
                        .min_size(egui::vec2(30.0, 28.0)),
                );
                crate::mana::paint(
                    ui.painter(),
                    response.rect.center(),
                    20.0,
                    &colour.to_string(),
                );
                if response.clicked() {
                    if on {
                        colours.retain(|chosen| *chosen != colour);
                    } else {
                        colours.push(colour);
                    }
                }
            }
            generate = ui
                .add_enabled(!colours.is_empty(), egui::Button::new("Generate"))
                .on_disabled_hover_text("Choose at least one colour.")
                .clicked();
            cancel = ui.button("Cancel").clicked();
        });
        if let Some(error) = &self.generate_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if cancel {
            self.generate = None;
            return;
        }
        if !generate {
            return;
        }
        // A format the catalogue's legality data covers; any other takes cards of every format.
        let legality = crate::legality::FORMATS
            .iter()
            .find(|format| format.xmage == deck_format && format.searchable())
            .map_or("vintage", |format| format.legality);
        let options = table_generator_options(colours, deck_format);
        let letters: String = crate::lands::COLOURS
            .iter()
            .filter(|colour| options.colours.contains(colour))
            .collect();
        let name = {
            let base = format!("Generated deck {letters}");
            let taken = |candidate: &str| self.decks.iter().any(|deck| deck.name == candidate);
            if taken(&base) {
                (2..)
                    .map(|number| format!("{base} ({number})"))
                    .find(|candidate| !taken(candidate))
                    .unwrap_or(base)
            } else {
                base
            }
        };
        let saved = crate::deck_editor::generate_deck(
            store,
            &options,
            (Some(legality), &[]),
            name,
            &mut crate::deck_generator::Random::from_clock(),
        )
        .and_then(|deck| store.save_deck(&deck, None))
        .and_then(|(id, _)| Ok((id, store.decks()?)));
        match saved {
            Ok((id, decks)) => {
                self.decks = decks;
                self.selected = self
                    .decks
                    .iter()
                    .position(|deck| deck.id == id)
                    .unwrap_or_default();
                let _ = store.save_setting(TABLE_DECK, &Some(&id));
                self.checked = None;
                self.xmage = None;
                self.generate = None;
            }
            Err(error) => self.generate_error = Some(format!("{error:#}")),
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, store: &Store) {
        let before = self.selected;
        deck_choice(ui, &self.decks, &mut self.selected);
        if self.decks.is_empty() {
            ui.weak("Save a deck in the Decks tab first.");
        }
        // Kept for the next table; a failed save only means the choice isn't remembered.
        if self.selected != before
            && let Some(deck) = self.decks.get(self.selected)
        {
            let _ = store.save_setting(TABLE_DECK, &Some(&deck.id));
        }
    }

    /// The deck choice with the chosen deck's legality in the table's format, as MTG Arena
    /// marks a deck that can't enter a queue: XMage checks the deck again when you sit down.
    fn show_for_format(&mut self, ui: &mut egui::Ui, store: &Store, deck_format: &str) {
        self.show(ui, store);
        self.generate_fields(ui, store, deck_format);
        // Whether the server will find every printing, before you sit down with the deck.
        if self
            .xmage
            .as_ref()
            .is_none_or(|(index, _)| *index != self.selected)
        {
            let missing = self
                .load(store)
                .ok()
                .and_then(|deck| store.xmage_missing(&deck).ok().flatten());
            self.xmage = Some((self.selected, missing));
        }
        if let Some((_, missing)) = &self.xmage
            && crate::deck_editor::xmage_line(ui, missing.as_deref())
            && let Some(missing) = missing.clone()
            && let Some(saved) = self.decks.get(self.selected)
        {
            let fixed = store.load_deck(&saved.id).and_then(|(mut deck, revision)| {
                crate::deck_editor::fix_printings(&mut deck, &missing)?;
                store.save_deck(&deck, Some(revision))
            });
            self.fix_error
                .put(fixed.err().map(|error| format!("{error:#}")));
            self.xmage = None;
            self.checked = None;
        }
        // The strip keeps its space with no error, so the checks under it never move.
        let fix_error = self.fix_error.get().map(|error| {
            crate::notice::Shown::new(error, theme::palette().danger, true)
                .given(self.fix_error.given())
        });
        if crate::notice::strip(ui, "deck-fix-notice", fix_error).over {
            self.fix_error.clear();
        }
        let Some(format) = crate::legality::FORMATS
            .iter()
            .find(|format| format.xmage == deck_format)
        else {
            return;
        };
        let stale = self
            .checked
            .as_ref()
            .is_none_or(|(index, name, _)| *index != self.selected || name != deck_format);
        if stale {
            self.checked = self.load(store).ok().map(|deck| {
                let rules = crate::legality::deck_rules(store, &deck);
                (
                    self.selected,
                    deck_format.to_owned(),
                    crate::legality::check(&deck, format, rules.as_ref()),
                )
            });
        }
        let Some((_, _, check)) = &self.checked else {
            return;
        };
        let palette = theme::palette();
        let (text, colour) = match check.verdict {
            crate::legality::Verdict::Legal => {
                (format!("Legal in {}", format.name), palette.accent)
            }
            crate::legality::Verdict::Incomplete => (
                format!("Not the right size for {}", format.name),
                palette.warning,
            ),
            crate::legality::Verdict::NotLegal => (
                format!(
                    "Not legal in {}: {} problem{}",
                    format.name,
                    check.problems.len(),
                    if check.problems.len() == 1 { "" } else { "s" }
                ),
                palette.danger,
            ),
            crate::legality::Verdict::Unknown => (
                format!("{} legality needs a catalogue refresh", format.name),
                palette.muted,
            ),
        };
        let label = ui.label(RichText::new(text).small().color(colour));
        if !check.problems.is_empty() || !check.missing.is_empty() {
            label.on_hover_ui(|ui| {
                for detail in check.details() {
                    ui.label(detail);
                }
            });
        }
    }

    fn load(&self, store: &Store) -> Result<crate::deck::Deck> {
        self.load_index(store, self.selected)
    }

    fn load_index(&self, store: &Store, selected: usize) -> Result<Deck> {
        let deck = self.decks.get(selected).context("choose a saved deck")?;
        Ok(store.load_deck(&deck.id)?.0)
    }
}

/// The setting key of the last match form.
const MATCH_DRAFT: &str = "last-match";
/// The setting key of the lobby's table filters.
const TABLE_FILTERS_SETTING: &str = "table-filters";
/// The saved keymap for games, as `keys::Keymap`.
pub const KEYMAP: &str = "keymap";
/// The setting key of tapping lands for payments without Auto-pay.
const AUTO_TAP: &str = "auto-tap";
/// The setting key of passing by yourself when nothing can be played.
const SMART_STOPS: &str = "smart-stops";
const TURN_RECAP: &str = "turn-recap";
const AUTO_PASS_BUTTONS: &str = "auto-pass-buttons";
/// The setting key of the chat filter's level.
const PROFANITY: &str = "profanity-filter";

/// The setting key of the deck Play vs computer uses.
const PLAY_DECK: &str = "play-deck";

/// A deck format list with a search field, since servers offer dozens of formats.
fn format_choice(ui: &mut egui::Ui, id: &str, selected: &mut String, formats: &[String]) {
    let search_id = ui.make_persistent_id((id, "search"));
    let list = crate::combo_box::ComboBox::from_id_salt(id)
        .selected_text(selected.as_str())
        .width(300.0)
        .height(340.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let mut search = ui
                .data_mut(|data| data.get_temp::<String>(search_id))
                .unwrap_or_default();
            let field = ui.add(
                crate::theme::singleline(ui, &mut search)
                    .hint_text("Find a format")
                    .desired_width(280.0),
            );
            if !field.has_focus() && search.is_empty() {
                field.request_focus();
            }
            let needle = search.trim().to_lowercase();
            for format in formats
                .iter()
                .filter(|format| needle.is_empty() || format.to_lowercase().contains(&needle))
            {
                if ui
                    .selectable_value(selected, format.clone(), format)
                    .clicked()
                {
                    ui.close();
                }
            }
            ui.data_mut(|data| data.insert_temp(search_id, search));
        });
    if list.inner.is_none() {
        ui.data_mut(|data| data.remove::<String>(search_id));
    }
}

/// Whether a seat's name is one of the computers a table of this client seats, "Computer 1"
/// and on.
fn is_computer_name(name: &str) -> bool {
    name.strip_prefix("Computer ")
        .is_some_and(|number| number.parse::<u32>().is_ok())
}

fn deck_choice(ui: &mut egui::Ui, decks: &[DeckSummary], selected: &mut usize) {
    let name = decks
        .get(*selected)
        .map_or("No saved decks", |deck| &deck.name);
    crate::combo_box::ComboBox::from_id_salt("lobby-deck")
        .selected_text(name)
        .width(235.0)
        .show_ui(ui, |ui| {
            for (index, deck) in decks.iter().enumerate() {
                ui.selectable_value(selected, index, &deck.name);
            }
        });
}

impl Lobby {
    /// After a catalogue refresh, the Limited editor reads what it took from the catalogue
    /// again.
    pub fn catalogue_refreshed(&mut self, store: &Store) {
        for limited in self
            .tournaments
            .iter_mut()
            .filter_map(|event| event.limited.as_mut())
        {
            limited.catalogue_refreshed(store);
        }
    }

    pub fn new(store: &Store) -> Result<Self> {
        let profiles = store.server_profiles()?;
        let last = profiles.first();
        let has_profile = last.is_some();
        Ok(Self {
            server: last.map_or_else(|| BETA.into(), |profile| profile.server.clone()),
            other_server: false,
            guest: last.map_or_else(String::new, |profile| profile.username.clone()),
            password: String::new(),
            profiles,
            account: None,
            account_job: None,
            reconnect: None,
            session: None,
            snapshot: None,
            waiting: Vec::new(),
            shown_table: None,
            games: Vec::new(),
            stack_skips: Vec::new(),
            replay_file: None,
            record: None,
            current: None,
            tournaments: Vec::new(),
            selected_tournament: None,
            show_tournament: false,
            seat_message: None,
            tournament_closed: false,
            preferences: store.game_preferences()?,
            full_control: false,
            keymap: store.setting(KEYMAP)?.unwrap_or_default(),
            auto_tap: store.setting(AUTO_TAP)?.unwrap_or(false),
            smart_stops: store.setting(SMART_STOPS)?.unwrap_or(false),
            turn_recap: store.setting(TURN_RECAP)?.unwrap_or(true),
            auto_pass_buttons: store.setting(AUTO_PASS_BUTTONS)?.unwrap_or(false),
            profanity: {
                let level = store.setting(PROFANITY)?.unwrap_or_default();
                crate::profanity::configure(level);
                level
            },
            play_deck: store.setting(PLAY_DECK)?.unwrap_or(None),
            play_decks: store.decks()?,
            open_deck: None,
            sideboards: Vec::new(),
            leave_match: None,
            form_notice: Held::default(),
            quick_start: false,
            quick_table: None,
            dialog: None,
            submitted: None,
            notice: Held::default(),
            server_messages: std::collections::VecDeque::new(),
            busy: false,
            disconnecting: false,
            close_after_disconnect: false,
            disconnect_after_quit: false,
            leaving: None,
            // Settings that don't read (another build wrote them) fall back to the default,
            // rather than keep the client from starting.
            restore_sessions: store
                .setting(RESTORE_SESSIONS)
                .ok()
                .flatten()
                .unwrap_or_default(),
            forget_session: false,
            auto_connect: store.setting(AUTO_CONNECT).ok().flatten().unwrap_or(false),
            auto_connect_due: store.setting(AUTO_CONNECT).ok().flatten().unwrap_or(false)
                && !cfg!(test)
                && has_profile,
            only_open: false,
            table_filter: store
                .setting(TABLE_FILTERS_SETTING)
                .ok()
                .flatten()
                .unwrap_or_default(),
            table_sort: store
                .setting::<(TableSort, bool)>(TABLE_SORT_SETTING)
                .ok()
                .flatten()
                .unwrap_or_default()
                .0,
            table_sort_reversed: store
                .setting::<(TableSort, bool)>(TABLE_SORT_SETTING)
                .ok()
                .flatten()
                .unwrap_or_default()
                .1,
            ignore: store.setting(crate::ignore::SETTING)?.unwrap_or_default(),
            ignore_changed: false,
            filters_open: false,
            invite: None,
            invite_entry: None,
            invite_missed: None,
            query: String::new(),
            page: LobbyPage::Tables,
            roster: None,
            history: None,
            player_search: String::new(),
            history_search: String::new(),
            player_sort: (0, false),
            history_sort: HISTORY_SORT_DEFAULT,
            players_at: None,
            history_at: None,
            list_asked: false,
            lobby_chat: RoomChat::default(),
        })
    }

    /// Plays the stock "feedback needed" sound for a game that asks you something while it
    /// isn't in front of you: another tab, another screen, or another window. When the window
    /// isn't in front, its taskbar entry also asks for attention, as MTG Arena's does.
    pub fn sound_attention(&mut self, context: &egui::Context, in_front: bool, focused: bool) {
        let attention = || {
            context.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        };
        // The stock tray's blinks and messages while the window is not in front: your game
        // started, a pick is due, or a player joined or left your table or it can start
        // (those last ones stock shows always). The taskbar takes the tray's place and the
        // message shows in the lobby's notice.
        let mut message = self.seat_message.take().map(str::to_owned);
        if self.games.iter_mut().any(MatchPanel::take_started) {
            message = message.or(Some("Your game has started!".into()));
        }
        if self
            .tournaments
            .iter_mut()
            .filter_map(|e| e.draft.as_mut())
            .any(DraftScreen::take_pick_due)
        {
            message = message.or(Some("Pick the next card.".into()));
        }
        if let Some(message) = message
            && !focused
        {
            attention();
            self.notice.set((message, false));
        }
        let mut feedback = self.take_sideboard_attention(in_front);
        for panel in &mut self.games {
            feedback |= panel.take_attention() && !(in_front && self.current == Some(panel.game()));
        }
        if feedback {
            crate::sounds::play(crate::sounds::Sound::FeedbackNeeded);
            if !focused {
                attention();
            }
        }
    }

    /// One alert per batch of fresh background offers. A reconnect replaying
    /// the same split only refreshes its deadline.
    fn take_sideboard_attention(&mut self, in_front: bool) -> bool {
        let visible = self.current.filter(|_| in_front && self.sideboarding());
        let mut feedback = false;
        for board in &mut self.sideboards {
            feedback |= std::mem::take(&mut board.attention)
                && board.pending()
                && visible != Some(board.game);
        }
        feedback
    }

    pub fn game_preferences(&self) -> GamePreferences {
        self.preferences
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// Saves changed game preferences and sends them to the server when connected.
    pub fn set_game_preferences(
        &mut self,
        store: &Store,
        preferences: GamePreferences,
    ) -> Result<()> {
        store.save_game_preferences(preferences)?;
        self.preferences = preferences;
        if self.session.is_some() {
            self.run_action(Request::GamePreferences(self.sent_preferences()));
        }
        Ok(())
    }

    pub fn auto_tap(&self) -> bool {
        self.auto_tap
    }

    pub fn set_auto_tap(&mut self, store: &Store, on: bool) -> Result<()> {
        store.save_setting(AUTO_TAP, &on)?;
        self.auto_tap = on;
        Ok(())
    }

    pub fn smart_stops(&self) -> bool {
        self.smart_stops
    }

    pub fn set_smart_stops(&mut self, store: &Store, on: bool) -> Result<()> {
        store.save_setting(SMART_STOPS, &on)?;
        self.smart_stops = on;
        Ok(())
    }

    pub fn turn_recap(&self) -> bool {
        self.turn_recap
    }

    pub fn set_turn_recap(&mut self, store: &Store, on: bool) -> Result<()> {
        store.save_setting(TURN_RECAP, &on)?;
        self.turn_recap = on;
        Ok(())
    }

    pub fn auto_pass_buttons(&self) -> bool {
        self.auto_pass_buttons
    }

    pub fn set_auto_pass_buttons(&mut self, store: &Store, on: bool) -> Result<()> {
        store.save_setting(AUTO_PASS_BUTTONS, &on)?;
        self.auto_pass_buttons = on;
        Ok(())
    }

    /// The deck Play vs computer plays: the one chosen beside it, else the one open in Decks
    /// while it is saved.
    fn quick_deck(&self) -> Option<&str> {
        self.play_deck.as_deref().or(self.open_deck.as_deref())
    }

    /// Told each frame which deck is open in Decks, while it is saved.
    pub fn set_open_deck(&mut self, id: Option<&str>) {
        if self.open_deck.as_deref() != id {
            self.open_deck = id.map(str::to_owned);
        }
    }

    /// A deck deleted in Decks, by its id and name: no longer the deck to play (the store
    /// forgets it too), in its list (read again as it opens), in an open or sent form, nor an
    /// emblem deck.
    pub fn forget_deck(&mut self, store: &Store, id: &str, name: &str) {
        if self.play_deck.as_deref() == Some(id) {
            self.play_deck = None;
        }
        self.play_decks.retain(|deck| deck.id != id);
        // A form open, or sent and kept to show again if the server says no, lists it too.
        for dialog in [&mut self.dialog, &mut self.submitted]
            .into_iter()
            .flatten()
        {
            match dialog {
                Dialog::Create {
                    decks, computers, ..
                } => decks.forget(id, computers),
                Dialog::CreateTournament { decks, .. } | Dialog::Join { decks, .. } => {
                    decks.forget(id, &mut [])
                }
            }
        }
        // Emblem decks are kept by name: one no saved deck has any more is no longer chosen,
        // in these forms nor in the matches and tournaments remembered for next time.
        let still_saved = store
            .decks()
            .map_or(true, |decks| decks.iter().any(|deck| deck.name == name));
        if still_saved {
            return;
        }
        for dialog in [&mut self.dialog, &mut self.submitted]
            .into_iter()
            .flatten()
        {
            let emblems = match dialog {
                Dialog::Create { options, .. } => &mut options.rules.emblem_decks,
                Dialog::CreateTournament { options, .. } => {
                    &mut options.match_rules.rules.emblem_decks
                }
                Dialog::Join { .. } => continue,
            };
            for emblem in emblems.iter_mut().filter(|emblem| *emblem == name) {
                emblem.clear();
            }
        }
        let keys = [MATCH_DRAFT, TOURNAMENT_DRAFT]
            .into_iter()
            .chain(MATCH_CONFIGS)
            .chain(TOURNAMENT_CONFIGS);
        for key in keys {
            let forgotten = store.setting::<serde_json::Value>(key).and_then(|saved| {
                let Some(mut saved) = saved else {
                    return Ok(());
                };
                if forget_emblem(&mut saved, name) {
                    store.save_setting(key, &saved)?;
                }
                Ok(())
            });
            if let Err(error) = forgotten {
                self.report(error);
            }
        }
    }

    pub fn profanity(&self) -> crate::profanity::Level {
        self.profanity
    }

    pub fn set_profanity(&mut self, store: &Store, level: crate::profanity::Level) -> Result<()> {
        store.save_setting(PROFANITY, &level)?;
        crate::profanity::configure(level);
        self.profanity = level;
        Ok(())
    }

    /// Whether a chat line is shown, not being from someone you ignore. A whisper to yourself
    /// that starts "profanity 0", "profanity 1" or "profanity 2" sets the chat filter, as in
    /// the stock client.
    fn heard(&mut self, store: &Store, event: &ChatEvent) -> bool {
        if event.kind == "WHISPER_FROM"
            && event.sender.eq_ignore_ascii_case(self.guest.trim())
            && let Some(level) = crate::profanity::command(&event.message)
            && let Err(error) = self.set_profanity(store, level)
        {
            self.notice.set((format!("{error:#}"), true));
        }
        !self
            .ignore
            .hides(self.server.trim(), &event.kind, &event.sender)
    }

    pub fn set_keymap(&mut self, store: &Store, keymap: Keymap) -> Result<()> {
        store.save_setting(KEYMAP, &keymap)?;
        self.keymap = keymap;
        Ok(())
    }

    /// The stops XMage gets: your saved ones, or every stop while full control is on.
    fn sent_preferences(&self) -> GamePreferences {
        if self.full_control {
            self.preferences.full_control()
        } else {
            self.preferences
        }
    }

    /// The players you ignore on this server, whom the stock client bans from your tables.
    fn banned(&self) -> Vec<String> {
        self.ignore.names(self.server.trim()).cloned().collect()
    }

    fn report(&mut self, error: anyhow::Error) {
        self.notice.set((format!("{error:#}"), true));
    }

    /// The lobby's notice in its strip, or the strip's space kept empty while `shown` is
    /// false; cleared once it has had its time or is closed. `salt` names the strip, so a
    /// dialog's strip keeps its own time beside the emptied one under it.
    fn notice_strip(notice: &mut Held<(String, bool)>, ui: &mut egui::Ui, shown: bool, salt: &str) {
        let visuals = ui.visuals();
        let (error_colour, text_colour) = (visuals.error_fg_color, visuals.text_color());
        let over = crate::notice::strip(
            ui,
            salt,
            notice.shown(error_colour, text_colour).filter(|_| shown),
        )
        .over;
        if over {
            notice.clear();
        }
    }

    /// Takes an invite to a table: while not connected, its server fills the Server field;
    /// once the lobby lists that server's tables, the table's Join opens.
    pub fn invite(&mut self, invite: crate::invite::Invite) {
        if self.session.is_none() && !invite.is_on(&self.server) {
            self.server.clone_from(&invite.server);
            self.password.clear();
        }
        self.page = LobbyPage::Tables;
        self.invite = Some(invite);
        self.invite_missed = None;
    }

    fn connect(&mut self, context: &egui::Context) -> Result<()> {
        let server = server_address(&self.server)?;
        let guest = self.guest.trim().to_owned();
        ensure!(!guest.is_empty(), "Please provide a user name");
        validate_login_name(&guest)?;
        let restore = self
            .restore_sessions
            .get(&restore_key(&server, &guest))
            .cloned()
            .unwrap_or_default();
        self.session = Some(Session::start(
            context.clone(),
            server.clone(),
            guest,
            std::mem::take(&mut self.password),
            restore,
            self.preferences,
        )?);
        self.server = server;
        self.forget_session = false;
        self.full_control = false;
        self.guest = self.guest.trim().to_owned();
        self.notice.clear();
        Ok(())
    }

    fn request(&self, request: Request) -> Result<()> {
        self.session
            .as_ref()
            .context("connect to an XMage server first")?
            .send(request)
    }

    fn end_session(&mut self, context: &egui::Context, error: Option<String>) {
        self.session = None;
        self.reconnect = None;
        self.snapshot = None;
        self.roster = None;
        self.history = None;
        self.list_asked = false;
        self.lobby_chat = RoomChat::default();
        self.page = LobbyPage::Tables;
        self.waiting.clear();
        self.shown_table = None;
        // XMage keeps a game waiting for you, and the auto-pass with it.
        self.stack_skips
            .extend(self.games.iter().filter_map(MatchPanel::stack_skip));
        self.games.clear();
        self.current = None;
        self.tournaments.clear();
        self.selected_tournament = None;
        self.tournament_closed = false;
        self.show_tournament = false;
        self.sideboards.clear();
        self.leave_match = None;
        self.dialog = None;
        self.submitted = None;
        self.busy = false;
        self.disconnecting = false;
        self.disconnect_after_quit = false;
        self.leaving = None;
        // A Play vs computer asked for in this session doesn't start a table in the next.
        self.quick_start = false;
        self.quick_table = None;
        self.notice.put(error.map(|message| (message, true)));
        if self.close_after_disconnect {
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub fn intercept_close(&mut self, context: &egui::Context) {
        if self.session.is_some() && context.input(|input| input.viewport().close_requested()) {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask_leave(context, Leaving::Exit);
        }
    }

    fn sideboard(&self, game: Uuid) -> Option<&Sideboard> {
        self.sideboards.iter().find(|board| board.game == game)
    }

    fn selected_sideboard(&self) -> Option<&Sideboard> {
        self.sideboard(self.current?)
    }

    /// After "Wait for me" XMage may restore only an offer, with the table ID
    /// standing in for a game. These tables still need tabs and leave requests.
    fn sideboarding_only(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.sideboards
            .iter()
            .map(|board| board.game)
            .filter(|game| !self.games.iter().any(|panel| panel.game() == *game))
    }

    /// History, completed matches and replays have no live table to keep or concede.
    fn active_tables(&self) -> usize {
        self.waiting.len()
            + self.games.iter().filter(|p| p.has_live_table()).count()
            + self.sideboarding_only().count()
            + self
                .tournaments
                .iter()
                .filter(|e| !e.finished(&self.guest))
                .count()
    }

    /// Exit or Disconnect: with tables open the stock confirm asks Cancel, Wait for me or
    /// Quit; with none, or while the connection is lost, there is nothing to keep or quit.
    fn ask_leave(&mut self, context: &egui::Context, leaving: Leaving) {
        // Closing the window while Wait for me is in flight must not ask again
        // or change the disconnect that is already on its way.
        if self.disconnecting {
            self.close_after_disconnect |= leaving == Leaving::Exit;
            return;
        }
        if self.active_tables() == 0 || self.reconnect.is_some() {
            self.close_after_disconnect = leaving == Leaving::Exit;
            self.disconnect(context);
        } else {
            self.leaving = Some(leaving);
        }
    }

    /// Quit from every table, then disconnect: a tournament you play is withdrawn from,
    /// each open match left, and waiting tables are left as the connection ends.
    fn quit_all(&mut self, context: &egui::Context, leaving: Leaving) {
        let playing: Vec<_> = self
            .tournaments
            .iter()
            .filter(|e| e.start.player.is_some() && !e.finished(&self.guest))
            .collect();
        let requests: Vec<_> = self
            .games
            .iter()
            .filter(|p| {
                p.has_live_table()
                    && !playing
                        .iter()
                        .any(|e| Some(e.start.table) == p.parent_table())
            })
            .map(MatchPanel::game)
            .chain(self.sideboarding_only())
            .map(Request::QuitMatch)
            .chain(playing.iter().map(|e| Request::QuitTournament(e.start.id)))
            .collect();
        if requests.is_empty() {
            self.close_after_disconnect = leaving == Leaving::Exit;
            self.disconnect(context);
            return;
        }
        let mut sent = true;
        for request in requests {
            sent &= self.run_action(request);
        }
        if sent {
            self.close_after_disconnect = leaving == Leaving::Exit;
            self.disconnect_after_quit = leaving == Leaving::Disconnect;
        }
    }

    fn disconnect(&mut self, context: &egui::Context) {
        self.end_connection(context, false);
    }

    /// Ends the connection; with `keep_games`, the stock "Wait for me".
    fn end_connection(&mut self, context: &egui::Context, keep_games: bool) {
        if self.disconnecting {
            return;
        }
        self.dialog = None;
        self.disconnecting = true;
        self.forget_session = !keep_games;
        if let Err(error) = self.request(Request::Disconnect { keep_games }) {
            self.end_session(context, Some(format!("{error:#}")));
        }
    }

    /// The stock exit and disconnect confirm (MageFrame.tryDisconnectOrExit).
    pub fn show_leaving(&mut self, context: &egui::Context) {
        let Some(leaving) = self.leaving else {
            return;
        };
        let tables = self.active_tables();
        let action = match leaving {
            Leaving::Exit => "exit",
            Leaving::Disconnect => "disconnect",
        };
        let shown = crate::theme::modal(context, egui::Id::new("confirm-leaving"), |ui| {
            ui.set_max_width(crate::theme::dialog_width(ui, 460.0));
            crate::theme::dialog_heading(ui, format!("Confirm {action}"));
            ui.add(
                egui::Label::new(format!(
                    "You are connected and have {tables} active table{}. You can quit all \
                     your tables (concede) or ask the server to wait a few minutes for you to \
                     reconnect. What to do?",
                    if tables == 1 { "" } else { "s" }
                ))
                .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Cancel").clicked() {
                    return Some(None);
                }
                if ui
                    .button("Wait for me")
                    .on_hover_text(
                        "Leave your tables and games as they are. XMage keeps them a few \
                         minutes; connect again as the same user to get them back, after a \
                         restart too.",
                    )
                    .clicked()
                {
                    return Some(Some(true));
                }
                if ui
                    .button(format!(
                        "Quit from {tables} table{}",
                        if tables == 1 { "" } else { "s" }
                    ))
                    .clicked()
                {
                    return Some(Some(false));
                }
                None
            })
            .inner
        });
        let choice = match shown.inner {
            Some(choice) => choice,
            None if shown.should_close() => None,
            None => return,
        };
        self.leaving = None;
        match choice {
            None => {}
            Some(true) => {
                self.close_after_disconnect = leaving == Leaving::Exit;
                self.end_connection(context, true);
            }
            Some(false) => self.quit_all(context, leaving),
        }
    }

    /// Signs in on a session with no server behind it, as the layout tests drive the lobby.
    #[cfg(test)]
    pub(crate) fn sign_in_detached(&mut self, session: Session, server: &str, guest: &str) {
        self.server = server.into();
        self.guest = guest.into();
        self.session = Some(session);
    }

    pub fn poll(&mut self, context: &egui::Context, store: &Store) {
        self.poll_account();
        while let Some(session) = &self.session {
            match session.next() {
                Ok(Some(event)) => self.on_event(context, store, event),
                Ok(None) => break,
                Err(error) => self.end_session(context, Some(format!("{error:#}"))),
            }
        }
        if self.is_connected() && !self.busy {
            for index in 0..self.tournaments.len() {
                let Some(editor) = &mut self.tournaments[index].limited else {
                    continue;
                };
                match editor.timed_request(context) {
                    Ok(Some(request @ Request::SaveLimitedDeck { .. })) => {
                        if let Err(error) = self.request(request) {
                            self.report(error);
                        }
                    }
                    Ok(Some(request)) => {
                        self.run_action(request);
                        break;
                    }
                    Ok(None) => {}
                    Err(error) => self.report(error),
                }
            }
        }
    }

    /// The answer to a Create account or Reset password, once it comes.
    fn poll_account(&mut self) {
        let Some(job) = &self.account_job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("The account request ended unexpectedly."))
            }
            Err(TryRecvError::Empty) => return,
        };
        self.account_job = None;
        if let Some(dialog) = &mut self.account {
            dialog.message.set(match result {
                Ok(message) => (message.into(), false),
                Err(error) => (format!("{error:#}"), true),
            });
        }
    }

    /// One event from the connection: the connection and lobby's own here, a tournament's and
    /// a game's in their handlers.
    fn on_event(&mut self, context: &egui::Context, store: &Store, event: Event) {
        match event {
            Event::Connected(snapshot) => self.connected(store, snapshot),
            Event::Session(id) => {
                // Kept for a restore after a restart, as stock saves it on connecting.
                self.restore_sessions
                    .insert(restore_key(&self.server, &self.guest), id);
                if let Err(error) = store.save_setting(RESTORE_SESSIONS, &self.restore_sessions) {
                    eprintln!("Could not keep the session for a restore: {error:#}");
                }
            }
            Event::ConnectionLost(message) => self.connection_lost(message),
            Event::Reconnected => {
                for editor in self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.limited.as_mut())
                {
                    editor.resume_sideboard_save();
                }
                self.reconnect = None;
                self.busy = false;
            }
            Event::Tables(tables) => {
                if let Some(snapshot) = &mut self.snapshot {
                    snapshot.tables = tables;
                }
            }
            Event::LobbyChatReady(ready) => self.lobby_chat.ready = ready,
            Event::LobbyChat(event) => {
                if self.heard(store, &event) {
                    self.lobby_chat.receive(event);
                }
            }
            Event::ChatFailed(room, message) => {
                self.busy = false;
                self.chat_failed(room);
                self.notice.set((message, true));
            }
            Event::LobbyChatSent => {
                self.busy = false;
                self.lobby_chat.outbox.sent();
            }
            Event::TableChat(table, event) => {
                if self.heard(store, &event)
                    && let Some(waiting) = self.waiting_at(table)
                {
                    waiting.chat.receive(event);
                }
            }
            Event::TableChatSent(table) => {
                self.busy = false;
                if let Some(waiting) = self.waiting_at(table) {
                    waiting.chat.outbox.sent();
                }
            }
            Event::LeftTable { table, message } => {
                self.waiting.retain(|waiting| waiting.joined.table != table);
                if self.shown_table == Some(table) {
                    self.shown_table = None;
                }
                self.busy = false;
                if let Some(message) = message {
                    self.notice.set((message, false));
                }
            }
            Event::SeatsReordered => self.busy = false,
            Event::Players(roster) => {
                self.roster = Some(roster);
                if std::mem::take(&mut self.list_asked) {
                    self.busy = false;
                }
            }
            Event::ReplayFrame(game, view) => {
                if let Some(panel) = self.games.iter_mut().find(|p| {
                    p.server_replay
                        .as_ref()
                        .is_some_and(|r| r.game == game && r.done.is_none())
                }) {
                    panel.replay_frame(view);
                }
            }
            Event::ReplayDone(game, message) => {
                if let Some(replay) = self
                    .games
                    .iter_mut()
                    .filter_map(|p| p.server_replay.as_mut())
                    .find(|r| r.game == game && r.done.is_none())
                {
                    replay.done = Some(message);
                }
            }
            Event::History(history) => {
                self.history = Some(history);
                if std::mem::take(&mut self.list_asked) {
                    self.busy = false;
                }
            }
            Event::Joined {
                seat,
                owner,
                chat_enabled,
            } => self.joined(seat, owner, chat_enabled),
            Event::Seats(details) => self.seats(details),
            Event::LimitedInterrupted(table, state) => {
                if let Some(editor) = self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.limited.as_mut())
                    .find(|e| e.table == table)
                {
                    editor.interrupted(state);
                }
            }
            Event::LimitedSaved(save) => {
                for editor in self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.limited.as_mut())
                {
                    editor.saved(save);
                }
            }
            Event::LimitedClosed(table) => {
                for event in &mut self.tournaments {
                    if event
                        .limited
                        .as_ref()
                        .is_some_and(|editor| editor.table == table)
                    {
                        event.limited = None;
                    }
                }
            }
            Event::VerifiedDeck(start, mut deck) => {
                crate::tournament_ui::name_printings(&mut deck, store);
                let deck = self.game_deck(store, start, Some(*deck));
                if let Some(panel) = self.panel(start.game) {
                    panel.set_deck(deck);
                }
            }
            event @ (Event::OpenTournament { .. }
            | Event::TournamentView(_)
            | Event::TournamentChat(..)
            | Event::TournamentChatSent(_)
            | Event::TournamentOver(..)
            | Event::TournamentClosed(_)
            | Event::OpenDraft(_)
            | Event::DraftProgress { .. }
            | Event::DraftPicked { .. }
            | Event::DraftOver(_)
            | Event::LimitedBuild { .. }
            | Event::LimitedSubmitted(_)) => self.on_tournament_event(store, event),
            event @ (Event::GameClosed { .. }
            | Event::OpenGame { .. }
            | Event::Game(_)
            | Event::GameError(..)
            | Event::GameResult(_)
            | Event::CardList(..)
            | Event::Answered(..)
            | Event::ActionSent(..)
            | Event::Request(_)
            | Event::RequestReplied(..)
            | Event::ChatSent(_)
            | Event::GameChat(..)
            | Event::Sideboard { .. }
            | Event::SideboardSubmitted(_)) => self.on_game_event(context, store, event),
            Event::TextActionSent => self.busy = false,
            Event::PreferencesSent => {
                self.busy = false;
            }
            Event::Returned {
                message,
                tournament_gone,
            } => {
                // Back in the lobby from a tournament or a spectator view; open games and
                // the tables you wait at stay, and so does your tournament when only a
                // spectator view ended.
                if tournament_gone {
                    self.tournaments.clear();
                    self.selected_tournament = None;
                    self.tournament_closed = false;
                }
                self.show_tournament = false;
                // Returned can be for an unrelated spectator view or tournament.
                // GameClosed retires the corresponding editor, even without a panel.
                self.leave_match = None;
                self.busy = false;
                self.notice.put(message.map(|message| (message, false)));
                if self.close_after_disconnect || self.disconnect_after_quit {
                    self.disconnect(context);
                }
            }
            Event::Rejected(message) => {
                self.busy = false;
                // A refused list refresh: a later quiet answer mustn't end another wait.
                self.list_asked = false;
                self.close_after_disconnect = false;
                self.disconnect_after_quit = false;
                // A Play vs computer refused: a table made later isn't its own.
                self.quick_start = false;
                // The form sent comes back to be put right, the refusal in its strip; a
                // dialog open meanwhile stays.
                if !self.disconnecting
                    && let Some(dialog) = self.submitted.take()
                {
                    self.dialog = Some(dialog);
                }
                self.notice.set((message, true));
            }
            Event::Notice(message) => {
                if !self.notice.get().is_some_and(|(_, error)| *error) {
                    self.notice.set((message, false));
                }
            }
            Event::ServerMessage { title, message } => {
                if self.server_messages.len() < 16 {
                    self.server_messages
                        .push_back((title, crate::game::plain_text(&message)));
                }
            }
            Event::Ended(error) => {
                // A full disconnect quit your tables: nothing is left to restore.
                if self.forget_session {
                    self.forget_game_deck(store, None);
                }
                if self.forget_session
                    && self
                        .restore_sessions
                        .remove(&restore_key(&self.server, &self.guest))
                        .is_some()
                    && let Err(error) = store.save_setting(RESTORE_SESSIONS, &self.restore_sessions)
                {
                    eprintln!("Could not forget the restored session: {error:#}");
                }
                self.end_session(context, error);
            }
        }
    }

    /// Connected: the lobby's tables, and the server and name kept for next time.
    fn connected(&mut self, store: &Store, snapshot: crate::lobby::LobbySnapshot) {
        self.snapshot = Some(snapshot);
        match store
            .save_server_profile(self.server.trim(), &self.guest)
            .and_then(|()| store.server_profiles())
        {
            Ok(profiles) => self.profiles = profiles,
            Err(error) => self.report(error.context("saving the server profile")),
        }
    }

    /// The connection was lost: a reconnect is offered, tried by itself after a delay that
    /// grows with each failed try.
    fn connection_lost(&mut self, message: String) {
        self.lobby_chat.connection_lost();
        for table in &mut self.waiting {
            table.chat.connection_lost();
        }
        for event in &mut self.tournaments {
            event.chat.connection_lost();
        }
        for game in &mut self.games {
            game.outbox.interrupted();
        }
        for replay in self
            .games
            .iter_mut()
            .filter_map(|p| p.server_replay.as_mut())
        {
            replay.done.get_or_insert_with(|| {
                "Connection lost. Reopen this replay from Match history.".to_owned()
            });
        }
        self.busy = false;
        // A Play vs computer lost with the connection doesn't start a later table.
        self.quick_start = false;
        self.dialog = None;
        self.submitted = None;
        // A loss reported while reconnecting is a failed try.
        let attempts = match &self.reconnect {
            Some(previous) if previous.connecting => previous.attempts + 1,
            Some(previous) => previous.attempts,
            None => 0,
        };
        self.reconnect = Some(Reconnect {
            message,
            connecting: false,
            attempts,
            next_at: RECONNECT_DELAYS
                .get(attempts)
                .map(|seconds| Instant::now() + Duration::from_secs(*seconds)),
        });
    }

    /// Seated at a table: its waiting room opens in front.
    fn joined(&mut self, seat: crate::wire::JoinedTable, owner: bool, chat_enabled: bool) {
        self.busy = false;
        self.dialog = None;
        self.submitted = None;
        self.notice.clear();
        let table = seat.table;
        // The table Play vs computer asked for is the next one you own.
        if self.quick_start && owner {
            self.quick_start = false;
            self.quick_table = Some(table);
        }
        let mut waiting = Waiting {
            joined: seat,
            owner,
            removing: None,
            details: None,
            chat: RoomChat {
                ready: chat_enabled,
                ..RoomChat::default()
            },
        };
        match self
            .waiting
            .iter()
            .position(|known| known.joined.table == table)
        {
            Some(index) => {
                // A reconnect rebuilds the seats, but this is still the same chat.
                waiting.chat = std::mem::take(&mut self.waiting[index].chat);
                waiting.chat.ready = chat_enabled;
                self.waiting[index] = waiting;
            }
            None => self.waiting.push(waiting),
        }
        // The new waiting room comes to the front.
        self.shown_table = Some(table);
        self.current = None;
        self.show_tournament = false;
    }

    /// A waiting room's seats: a sound when someone sits down or leaves, and a quick start
    /// once the table is ready.
    fn seats(&mut self, details: WaitingTable) {
        let quick_start = self.quick_table == Some(details.table.id);
        let Some(waiting) = self.waiting_at(details.table.id) else {
            return;
        };
        // The stock waiting room counts human players only, so a computer seat added or
        // removed makes no sound; the table can start once every seat is taken.
        let humans = |table: &WaitingTable| {
            table
                .players
                .iter()
                .enumerate()
                .filter(|(index, seat)| {
                    seat.is_some()
                        && table
                            .seats
                            .get(*index)
                            .is_none_or(|facts| facts.kind.is_empty() || facts.kind == "Human")
                })
                .count()
        };
        let taken =
            |table: &WaitingTable| table.players.iter().filter(|seat| seat.is_some()).count();
        let before = waiting.details.as_ref().map_or(0, humans);
        let after = humans(&details);
        let sound = if before > 0 && before != after && taken(&details) == details.players.len() {
            Some(crate::sounds::Sound::GameCanStart)
        } else {
            crate::sounds::Sound::of_seats(before, after, usize::MAX)
        };
        if let Some(sound) = sound {
            crate::sounds::play(sound);
        }
        let message = sound.and_then(crate::sounds::Sound::seat_message);
        let ready = details.table.state == "READY TO START";
        let table = details.table.id;
        waiting.details = Some(details);
        let start = quick_start && waiting.owner && ready;
        if message.is_some() {
            self.seat_message = message;
        }
        if start {
            self.quick_table = None;
            self.run_action(Request::StartMatch(table));
        }
    }

    /// A tournament's events: its screen, chat, draft and deck building.
    fn on_tournament_event(&mut self, store: &Store, event: Event) {
        match event {
            Event::OpenTournament {
                start,
                chat_enabled,
            } => {
                crate::sounds::play(crate::sounds::Sound::TournamentStarted);
                self.waiting
                    .retain(|waiting| waiting.joined.table != start.table);
                if self.shown_table == Some(start.table) {
                    self.shown_table = None;
                }
                let event = if let Some(event) =
                    self.tournaments.iter_mut().find(|e| e.start.id == start.id)
                {
                    event.start = start;
                    event
                } else {
                    self.selected_tournament = Some(start.id);
                    self.tournament_closed = false;
                    self.tournaments.push(TournamentScreen::new(start));
                    self.tournaments.last_mut().unwrap()
                };
                event.from_history |= self
                    .history
                    .iter()
                    .flatten()
                    .any(|entry| entry.tournament == Some(start.table));
                event.chat.ready = chat_enabled;
                self.show_tournament = self.current.is_none() || self.restoring_limited_editor();
                self.busy = false;
                self.notice.clear();
            }
            Event::TournamentView(view) => {
                if let Some(event) = self.tournaments.iter_mut().find(|e| e.start.id == view.id) {
                    if view.finished() && event.in_activity() {
                        event.draft = None;
                        event.limited = None;
                        self.busy = false;
                    }
                    event.view = Some(view);
                }
            }
            Event::TournamentChat(id, message) => {
                if self.heard(store, &message)
                    && let Some(event) = self.tournaments.iter_mut().find(|e| e.start.id == id)
                {
                    event.chat.receive(message);
                }
            }
            Event::TournamentChatSent(id) => {
                self.busy = false;
                if let Some(event) = self.tournaments.iter_mut().find(|e| e.start.id == id) {
                    event.chat.outbox.sent();
                }
            }
            Event::TournamentClosed(id) => {
                self.tournaments.retain(|e| e.start.id != id);
                if self.selected_tournament == Some(id) {
                    self.selected_tournament = self.tournaments.last().map(|e| e.start.id);
                    self.tournament_closed = self.selected_tournament.is_some();
                    self.show_tournament = false;
                }
                self.busy = false;
            }
            Event::TournamentOver(id, result) => {
                if let Some(event) = self.tournaments.iter_mut().find(|e| e.start.id == id) {
                    event.result = Some(result);
                    event.draft = None;
                    event.limited = None;
                    self.busy = false;
                }
            }
            Event::OpenDraft(start) => self.open_draft(store, start),
            Event::DraftProgress { view, deadline } => {
                let id = view.id;
                if let Some(draft) = self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.draft.as_mut())
                    .find(|d| d.start.id == id)
                {
                    draft.update(view, deadline, store);
                }
            }
            Event::DraftPicked {
                draft: id,
                position,
                picks,
            } => {
                if let Some(draft) = self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.draft.as_mut())
                    .find(|d| d.start.id == id)
                {
                    draft.picked(position, picks);
                }
                self.busy = false;
            }
            Event::DraftOver(id) => {
                if let Some(event) = self
                    .tournaments
                    .iter_mut()
                    .find(|e| e.draft.as_ref().is_some_and(|d| d.start.id == id))
                {
                    event.draft = None;
                }
                self.busy = false;
            }
            Event::LimitedBuild {
                tournament,
                table,
                deadline,
                deck,
                sideboarding,
            } => {
                if let Some(event) = self
                    .tournaments
                    .iter_mut()
                    .find(|e| e.start.id == tournament)
                {
                    if sideboarding
                        && event
                            .limited
                            .as_mut()
                            .is_some_and(|editor| editor.refresh_sideboard(table, deadline, &deck))
                    {
                        self.busy = false;
                        return;
                    }
                    self.selected_tournament = Some(tournament);
                    event.draft = None;
                    event.limited = Some(LimitedEditor::new(
                        table,
                        deadline,
                        deck,
                        sideboarding,
                        store,
                    ));
                    self.show_tournament = true;
                    self.tournament_closed = false;
                    self.busy = false;
                }
            }
            Event::LimitedSubmitted(table) => {
                if let Some(editor) = self
                    .tournaments
                    .iter_mut()
                    .filter_map(|e| e.limited.as_mut())
                    .find(|editor| editor.table == table)
                {
                    editor.submitted = true;
                }
                self.busy = false;
            }
            // The other events are handled in on_event.
            _ => {}
        }
    }

    /// A draft starts: its screen opens, with the stock client's draft log unless that is
    /// turned off in Preferences.
    fn open_draft(&mut self, store: &Store, start: crate::tournament::DraftStart) {
        let Some(event) = self
            .tournaments
            .iter_mut()
            .find(|e| e.start.table == start.table)
        else {
            return;
        };
        let log = store
            .setting::<bool>(crate::draft_log::SETTING)
            .ok()
            .flatten()
            .unwrap_or(true)
            .then(|| store.folder(crate::locations::Place::Logs).ok())
            .flatten()
            .map(|folder| {
                crate::draft_log::DraftLog::new(&folder, start.id, std::time::SystemTime::now())
            });
        let mut draft = DraftScreen::new(start, log);
        draft.set_test_mode(
            self.snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.test_mode),
        );
        self.selected_tournament = Some(event.start.id);
        event.draft = Some(draft);
        self.show_tournament = true;
        self.tournament_closed = false;
        self.busy = false;
    }

    fn deck_cache_key(&self) -> String {
        format!("game-decks/{}", restore_key(&self.server, &self.guest))
    }

    fn game_deck(
        &self,
        store: &Store,
        start: crate::game::StartedGame,
        accepted: Option<Deck>,
    ) -> Option<Deck> {
        let player = start.player?;
        let key = self.deck_cache_key();
        let mut saved: Vec<GameDeck> = store.setting(&key).ok().flatten().unwrap_or_default();
        let Some(deck) = accepted else {
            return saved
                .into_iter()
                .find(|entry| {
                    entry.game == start.game && entry.table == start.table && entry.player == player
                })
                .map(|entry| entry.deck);
        };
        // One deck per table. Bound stale entries left behind by a server that
        // never sent a final result or a client that never reconnected.
        saved.retain(|entry| entry.table != start.table);
        saved.truncate(31);
        saved.insert(
            0,
            GameDeck {
                game: start.game,
                table: start.table,
                player,
                deck: deck.clone(),
            },
        );
        if let Err(error) = store.save_setting(&key, &saved) {
            eprintln!("Could not keep the deck for a restore: {error:#}");
        }
        Some(deck)
    }

    fn forget_game_deck(&self, store: &Store, game: Option<Uuid>) {
        let key = self.deck_cache_key();
        let Ok(Some(mut saved)) = store.setting::<Vec<GameDeck>>(&key) else {
            return;
        };
        let before = saved.len();
        saved.retain(|entry| game.is_some_and(|id| id != entry.game && id != entry.table));
        if saved.len() != before
            && let Err(error) = store.save_setting(&key, &saved)
        {
            eprintln!("Could not forget the game's deck: {error:#}");
        }
    }

    /// A game's events: it opens and closes, its views, answers, chat, result and
    /// sideboarding.
    fn on_game_event(&mut self, context: &egui::Context, store: &Store, event: Event) {
        match event {
            Event::GameClosed {
                game,
                to_tournament,
            } => {
                // After a restart between games the worker closes its stand-in
                // (identified by the table ID) *after* opening the next game.
                // Keep the new game's deck when retiring that stand-in.
                if !self
                    .games
                    .iter()
                    .any(|panel| panel.table() == game && !panel.watching())
                {
                    self.forget_game_deck(store, Some(game));
                }
                self.game_closed(context, game, to_tournament);
            }
            Event::OpenGame {
                start,
                chat_enabled,
                title,
                deck,
            } => {
                let deck = self.game_deck(store, start, deck.map(|deck| *deck));
                self.open_game(start, chat_enabled, title, deck);
            }
            Event::Game(event) => {
                if let Some(panel) = self.panel(event.game) {
                    panel.update(event);
                }
            }
            Event::GameError(game, message) => {
                if let Some(panel) = self.panel(game) {
                    panel.receive_error(message);
                }
            }
            Event::GameResult(result) => {
                let game = result.game;
                if let Some(panel) = self.panel(game) {
                    // Every game you play is kept for your record on this device.
                    let record = panel.game_record(&result);
                    // The game's log, saved as stock saves it when the game ends.
                    let log_error = panel.save_log(&result);
                    panel.receive_result(result);
                    if panel.match_over() {
                        self.forget_game_deck(store, Some(game));
                    }
                    if let Some(error) = log_error {
                        self.report(anyhow::anyhow!(error));
                    }
                    if let Some(record) = record
                        && let Err(error) = store.record_game(&record)
                    {
                        self.report(error);
                    }
                    self.record = None;
                }
            }
            Event::CardList(game, list) => {
                if let Some(panel) = self.panel(game) {
                    panel.show_cards(list);
                }
            }
            Event::Answered(game, id) => {
                self.busy = false;
                if let Some(panel) = self.panel(game) {
                    panel.answered(id);
                }
            }
            Event::ActionSent(game, action) => {
                self.busy = false;
                if let Some(panel) = self.panel(game) {
                    panel.action_sent(action);
                }
            }
            Event::Request(request) => {
                if let Some(panel) = self.panel(request.game) {
                    panel.receive_request(request);
                }
            }
            Event::RequestReplied(game, message_id) => {
                self.busy = false;
                if let Some(panel) = self.panel(game) {
                    panel.request_replied(message_id);
                }
            }
            Event::ChatSent(game) => {
                self.busy = false;
                if let Some(panel) = self.panel(game) {
                    panel.outbox.sent();
                }
            }
            Event::GameChat(game, event) => {
                if self.heard(store, &event)
                    && let Some(panel) = self.panel(game)
                {
                    panel.receive_chat(event);
                }
            }
            Event::Sideboard {
                game,
                deadline,
                mut deck,
            } => {
                // A reconnect repeats the offer, not the swaps still being edited.
                // Keep those edits only while the original split is still current.
                let slot = self.sideboards.iter().position(|board| board.game == game);
                if let Some(board) = slot.map(|index| &mut self.sideboards[index])
                    && !board.submitted
                    && board.original.same_allocation(&deck)
                {
                    board.deadline = deadline;
                    return;
                }
                // A restored match may have only set and number in the offer.
                // Keep XMage's allocation, filling labels from our original deck.
                if let Some(panel) = self.panel(game) {
                    panel.name_sideboard_cards(&mut deck);
                } else if let Ok(Some(saved)) =
                    store.setting::<Vec<GameDeck>>(&self.deck_cache_key())
                    && let Some(previous) = saved.iter().find(|entry| entry.table == game)
                {
                    // Restored between games, the worker uses the table ID in
                    // place of the game ID. Use only labels from a matching pool.
                    deck.fill_missing_names(&previous.deck);
                }
                crate::tournament_ui::name_printings(&mut deck, store);
                let board = Sideboard {
                    game,
                    original: deck.clone(),
                    deck,
                    deadline,
                    submitted: false,
                    attention: true,
                    pictures: true,
                    needs: [f32::INFINITY; 2],
                    details: Default::default(),
                };
                if let Some(index) = slot {
                    self.sideboards[index] = board;
                } else {
                    self.sideboards.push(board);
                    // Don't interrupt another match, or change tabs as offers replay.
                    if self.current.is_none() && !self.waiting() {
                        self.current = Some(game);
                    }
                }
            }
            Event::SideboardSubmitted(game) => {
                self.busy = false;
                if let Some(sideboard) = self.sideboards.iter_mut().find(|board| board.game == game)
                {
                    sideboard.submitted = true;
                }
            }
            // The other events are handled in on_event.
            _ => {}
        }
    }

    /// A game closed: the next open game comes to the front, or the tournament when the game
    /// was one of its rounds.
    fn game_closed(&mut self, context: &egui::Context, game: Uuid, to_tournament: Option<Uuid>) {
        let was_current = self.current == Some(game) && !self.tournament_in_front();
        self.games.retain(|panel| panel.game() != game);
        self.sideboards.retain(|board| board.game != game);
        if self.current == Some(game) {
            self.current = self
                .sideboards
                .iter()
                .find(|board| board.pending())
                .map(|board| board.game)
                .or_else(|| self.games.last().map(MatchPanel::game))
                .or_else(|| self.sideboards.last().map(|board| board.game));
        }
        if matches!(self.leave_match, Some(LeaveMatch::Game(leaving)) if leaving == game) {
            self.leave_match = None;
        }
        if was_current
            && let Some(id) = to_tournament
            && self.tournaments.iter().any(|e| e.start.id == id)
        {
            self.selected_tournament = Some(id);
            self.tournament_closed = false;
            self.show_tournament = true;
        }
        self.busy = false;
        if (self.close_after_disconnect || self.disconnect_after_quit)
            && !self.games.iter().any(MatchPanel::has_live_table)
            && self.sideboards.is_empty()
        {
            self.disconnect(context);
        }
    }

    // Rejoining a tournament can replay both START_TOURNAMENT and another
    // table's START_GAME. Neither should hide a timed editor behind a game.
    fn restoring_limited_editor(&self) -> bool {
        self.reconnect.is_some()
            && self.show_tournament
            && self.tournaments.iter().any(|e| {
                Some(e.start.id) == self.selected_tournament
                    && e.limited.as_ref().is_some_and(|editor| !editor.submitted)
            })
    }

    /// A game opens in front, taking the place of its match's finished game, with its table's
    /// format and name and the deck you joined with.
    fn open_game(
        &mut self,
        start: crate::game::StartedGame,
        chat_enabled: bool,
        title: Option<String>,
        deck: Option<Deck>,
    ) {
        // A match's next game takes the place of its finished one.
        let previous = self.games.iter().position(|panel| {
            panel.table() == start.table && panel.watching() == start.player.is_none()
        });
        let left = self
            .waiting
            .iter()
            .position(|waiting| waiting.joined.table == start.table)
            .map(|index| self.waiting.remove(index));
        if self.shown_table == Some(start.table) {
            self.shown_table = None;
        }
        // The table's format for your record: from its waiting room, the match's
        // earlier game, or the lobby's list, whichever knows it.
        let format = left
            .as_ref()
            .and_then(|waiting| waiting.details.as_ref())
            .map(|details| details.table.deck_format.clone())
            .or_else(|| {
                previous
                    .map(|index| self.games[index].format().to_owned())
                    .filter(|format| !format.is_empty())
            })
            .or_else(|| {
                self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .tables
                        .iter()
                        .find(|table| {
                            table.id == start.table || Some(table.id) == start.parent_table
                        })
                        .map(|table| table.deck_format.clone())
                })
            });
        let title = left
            .and_then(|waiting| waiting.details)
            .map(|details| details.table.display_name().to_owned())
            .or(title)
            .or_else(|| previous.map(|index| self.games[index].title().to_owned()))
            .unwrap_or_else(|| {
                self.tournaments
                    .iter()
                    .find(|e| Some(e.start.table) == start.parent_table)
                    .map_or("Match", TournamentScreen::title)
                    .to_owned()
            });
        let mut panel = MatchPanel::new(start, title, chat_enabled);
        panel.set_format(format.unwrap_or_default());
        if start.player.is_some() {
            panel.set_deck(deck);
        }
        // Only this table advances. A panel-less restore uses the table ID
        // until the worker opens the first real game for that seat.
        let replaced = previous.map(|index| self.games[index].game());
        if start.player.is_some() {
            self.sideboards.retain(|board| {
                Some(board.game) != replaced
                    && board.game != start.table
                    && board.game != start.game
            });
        }
        match previous {
            Some(index) => {
                panel.restore_chat(&mut self.games[index]);
                self.games[index] = panel;
            }
            None => {
                // The game's own from here on, so one cancelled later doesn't come back.
                for skip in self
                    .stack_skips
                    .extract_if(.., |skip| skip.game == start.game)
                {
                    panel.resume_stack_skip(&skip);
                }
                self.games.push(panel);
            }
        }
        let rejoined = replaced == Some(start.game) && self.restoring_limited_editor();
        if !rejoined && !self.selected_sideboard().is_some_and(Sideboard::pending) {
            self.current = Some(start.game);
            self.show_tournament = false;
        }
        // The tournament's own match ends its draft and deck building; another table's leaves
        // them as they are.
        if start.player.is_some()
            && let Some(event) = self
                .tournaments
                .iter_mut()
                .find(|e| Some(e.start.table) == start.parent_table)
        {
            // A new round can start at a different pairing table.
            event.limited = None;
            event.draft = None;
        }
        self.busy = false;
        self.notice.clear();
    }

    /// Whether a waiting room is on screen.
    pub fn waiting(&self) -> bool {
        self.shown_waiting().is_some()
    }

    /// The waiting room on screen, by its place in the list.
    fn shown_waiting(&self) -> Option<usize> {
        let table = self.shown_table?;
        self.waiting
            .iter()
            .position(|waiting| waiting.joined.table == table)
    }

    fn waiting_at(&mut self, table: Uuid) -> Option<&mut Waiting> {
        self.waiting
            .iter_mut()
            .find(|waiting| waiting.joined.table == table)
    }

    pub fn in_game(&self) -> bool {
        self.current.is_some() && !self.show_tournament
    }

    /// Whether the Lobby shows the sideboard, a page that scrolls by itself: inside the
    /// Lobby's own page it filled that page, a fraction over, and gave it a bar for nothing
    /// (seen on archvillain after a reconnect at 70 % fitted, 2026-12-13).
    pub fn sideboarding(&self) -> bool {
        self.reconnect.is_none()
            && self.selected_sideboard().is_some()
            && !self.tournament_in_front()
    }

    fn panel(&mut self, game: Uuid) -> Option<&mut MatchPanel> {
        self.games.iter_mut().find(|panel| panel.game() == game)
    }

    /// A tournament match links to its own standings even when another event was
    /// selected last. Standalone games keep the shortcut to the selected event.
    fn standings_for(&self, parent: Option<Uuid>) -> Option<Uuid> {
        match parent {
            Some(table) => self
                .tournaments
                .iter()
                .find(|e| e.start.table == table)
                .map(|e| e.start.id),
            None => self.selected_tournament,
        }
    }

    /// Whether the tournament takes the screen: unless a waiting room or game beside it is
    /// chosen. A match's sideboarding comes first, except over the tournament's own draft or
    /// deck building, whose clock runs (the match's tab shows its sideboard).
    fn tournament_in_front(&self) -> bool {
        let room_chosen = self.current.is_none() && !self.show_tournament && self.waiting();
        self.tournaments
            .iter()
            .find(|e| Some(e.start.id) == self.selected_tournament)
            .is_some_and(|event| {
                !self.tournament_closed
                    && (self.show_tournament || (self.current.is_none() && !room_chosen))
                    && (self.selected_sideboard().is_none()
                        || (self.show_tournament && event.in_activity()))
            })
    }

    /// The lobby (or tournament) and every open game, as tabs. A game waiting for your answer
    /// is marked, so a prompt in a game you aren't looking at isn't missed.
    fn game_tabs(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let mut room = None;
        let mut reopen = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let shown_room = self.current.is_none() && !self.show_tournament && self.waiting();
            let lobby = self.current.is_none() && !shown_room && !self.tournament_in_front();
            if ui
                .add(egui::Button::new("Lobby").selected(lobby).corner_radius(99))
                .clicked()
            {
                chosen = Some(None);
            }
            for (index, event) in self.tournaments.iter().enumerate() {
                let active =
                    self.tournament_in_front() && self.selected_tournament == Some(event.start.id);
                let label = if self.tournaments.len() == 1 {
                    "🏆 Tournament".into()
                } else {
                    format!(
                        "🏆 {} · {}",
                        index + 1,
                        event.title().chars().take(24).collect::<String>()
                    )
                };
                let label = if event
                    .limited
                    .as_ref()
                    .is_some_and(LimitedEditor::needs_attention)
                {
                    RichText::new(format!("{label} · check deck")).color(theme::palette().warning)
                } else {
                    RichText::new(label)
                };
                if ui
                    .add(egui::Button::new(label).selected(active).corner_radius(99))
                    .on_hover_text(event.title())
                    .clicked()
                {
                    reopen = Some(event.start.id);
                }
            }
            // A tab for each table you wait at.
            for waiting in &self.waiting {
                let table = waiting.joined.table;
                let label = waiting.details.as_ref().map_or_else(
                    || "Table".to_owned(),
                    |details| {
                        format!(
                            "{} · {}/{}",
                            details.table.display_name(),
                            details.table.occupied_seats,
                            details.table.total_seats
                        )
                    },
                );
                let selected = shown_room && self.shown_table == Some(table);
                if ui
                    .add(
                        egui::Button::new(format!("⏳ {label}"))
                            .selected(selected)
                            .corner_radius(99),
                    )
                    .on_hover_text("The waiting room of a table you sit at")
                    .clicked()
                {
                    room = Some(table);
                }
            }
            let mut match_tab = |game, mut label: String, mut waiting| {
                if let Some(board) = self.sideboard(game) {
                    label.push_str(if board.submitted {
                        " · submitted"
                    } else {
                        " · sideboard"
                    });
                    waiting = board.pending();
                }
                let mut text = RichText::new(label);
                if waiting {
                    text = text.color(theme::palette().warning);
                }
                let selected = !self.tournament_in_front() && self.current == Some(game);
                let tab = ui.add(egui::Button::new(text).selected(selected).corner_radius(99));
                let tab = if waiting {
                    tab.on_hover_text("XMage is waiting for your answer")
                } else {
                    tab
                };
                if tab.clicked() {
                    chosen = Some(Some(game));
                }
            };
            for (index, panel) in self.games.iter().enumerate() {
                let mut label = panel.title().to_owned();
                if self
                    .games
                    .iter()
                    .any(|other| other.game() != panel.game() && other.title() == panel.title())
                {
                    label = format!("{} · {label}", index + 1);
                }
                if panel.finished_tab() {
                    label.push_str(" · finished");
                } else if panel.watching() {
                    label.push_str(" · watching");
                }
                match_tab(panel.game(), label, panel.waiting_for_you());
            }
            for (index, game) in self.sideboarding_only().enumerate() {
                let title = self
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.tables.iter().find(|table| table.id == game))
                    .map_or("Match", Table::display_name);
                match_tab(
                    game,
                    format!("{} · {title}", self.games.len() + index + 1),
                    false,
                );
            }
        });
        ui.add_space(6.0);
        if let Some(id) = reopen {
            self.selected_tournament = Some(id);
            self.tournament_closed = false;
            self.current = None;
            self.shown_table = None;
            self.show_tournament = true;
        }
        if let Some(table) = room {
            self.current = None;
            self.show_tournament = false;
            self.shown_table = Some(table);
        }
        match chosen {
            Some(None) => {
                self.current = None;
                self.shown_table = None;
                self.tournament_closed = !self.tournaments.is_empty();
                self.show_tournament = false;
            }
            Some(Some(game)) => {
                self.current = Some(game);
                self.show_tournament = false;
            }
            None => {}
        }
    }

    /// Whether a server is connected and its lobby read, as the stock title counts it.
    pub fn is_connected(&self) -> bool {
        self.session.is_some() && self.snapshot.is_some() && self.reconnect.is_none()
    }

    pub fn in_tournament(&self) -> bool {
        !self.tournaments.is_empty()
    }

    /// The tournament page on screen, for its own scroll offset: the tournament's draft, deck
    /// building or standings, or a match's sideboarding in front of them.
    pub fn tournament_page(&self) -> &'static str {
        match self
            .tournaments
            .iter()
            .find(|e| Some(e.start.id) == self.selected_tournament)
        {
            Some(event) if self.tournament_in_front() => event.page(),
            Some(_) if self.selected_sideboard().is_some() => "tournament-sideboard",
            _ => "tournament-screen",
        }
    }

    fn chat_failed(&mut self, room: ChatRoom) {
        let outbox = match room {
            ChatRoom::Lobby => Some(&mut self.lobby_chat.outbox),
            ChatRoom::Table(id) => self.waiting_at(id).map(|w| &mut w.chat.outbox),
            ChatRoom::Tournament(id) => self
                .tournaments
                .iter_mut()
                .find(|t| t.start.id == id)
                .map(|t| &mut t.chat.outbox),
            ChatRoom::Game(id) => self.panel(id).map(|p| &mut p.outbox),
        };
        if let Some(outbox) = outbox {
            outbox.interrupted();
        }
    }

    fn run_action(&mut self, request: Request) -> bool {
        let room = request.chat_room();
        match self.request(request) {
            Ok(()) => {
                self.busy = true;
                self.notice.clear();
                true
            }
            Err(error) => {
                if let Some(room) = room {
                    self.chat_failed(room);
                }
                self.report(error);
                false
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        if std::mem::take(&mut self.ignore_changed)
            && let Err(error) = store.save_setting(crate::ignore::SETTING, &self.ignore)
        {
            self.report(error);
        }
        if let Some(reconnect) = &mut self.reconnect {
            ui.heading("Connection lost");
            ui.label(&reconnect.message);
            let now = Instant::now();
            let due = !reconnect.connecting
                && !self.disconnecting
                && reconnect.next_at.is_some_and(|at| now >= at);
            if reconnect.connecting {
                ui.label("Reconnecting…");
            } else if let Some(at) = reconnect.next_at {
                let left = at.saturating_duration_since(now).as_secs() + 1;
                ui.label(format!(
                    "Reconnecting in {left} s (try {} of {}).",
                    reconnect.attempts + 1,
                    RECONNECT_DELAYS.len()
                ));
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            } else {
                ui.label(format!(
                    "Stopped reconnecting by itself after {} tries.",
                    RECONNECT_DELAYS.len()
                ));
            }
            let (retry, disconnect) = ui
                .horizontal(|ui| {
                    let retry = ui
                        .add_enabled(
                            !reconnect.connecting && !self.disconnecting,
                            egui::Button::new("Reconnect now"),
                        )
                        .clicked();
                    if reconnect.connecting || self.disconnecting {
                        ui.spinner();
                    }
                    let disconnect = ui
                        .add_enabled(!self.disconnecting, egui::Button::new("Disconnect"))
                        .clicked();
                    (retry, disconnect)
                })
                .inner;
            if retry || due {
                match self.request(Request::Reconnect) {
                    Ok(()) => {
                        if let Some(reconnect) = &mut self.reconnect {
                            reconnect.connecting = true;
                            reconnect.next_at = None;
                        }
                    }
                    Err(error) => self.end_session(ui.ctx(), Some(format!("{error:#}"))),
                }
            } else if disconnect {
                self.disconnect(ui.ctx());
            }
            return;
        }
        if !self.games.is_empty()
            || !self.sideboards.is_empty()
            || !self.waiting.is_empty()
            || !self.tournaments.is_empty()
        {
            self.game_tabs(ui);
        }
        if self.tournament_in_front() {
            self.show_tournament_panel(ui, store, images);
            return;
        }
        if let Some(sideboard) = self
            .sideboards
            .iter_mut()
            .find(|board| Some(board.game) == self.current)
        {
            Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
            let action = ui
                .push_id(sideboard.game, |ui| {
                    sideboard.show(ui, self.busy, store, images)
                })
                .inner;
            // The result of the game just ended stays in front until it is closed.
            if let Some(panel) = self
                .games
                .iter_mut()
                .find(|panel| panel.game() == sideboard.game)
            {
                panel.show_result(ui.ctx(), false);
            }
            match action {
                Ok(Some(Request::QuitMatch(game))) => {
                    self.leave_match = Some(LeaveMatch::Game(game));
                }
                Ok(Some(request)) => {
                    self.run_action(request);
                }
                Ok(None) => {}
                Err(error) => self.report(error),
            }
            return;
        }
        if let Some(id) = self.current
            && let Some(index) = self.games.iter().position(|panel| panel.game() == id)
        {
            if let Some(tournament) = self.standings_for(self.games[index].parent_table())
                && ui.button("Tournament standings").clicked()
            {
                self.selected_tournament = Some(tournament);
                self.show_tournament = true;
                self.tournament_closed = false;
                ui.ctx().request_repaint();
            }
            Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
            let ignored = self.banned();
            let panel = &mut self.games[index];
            let watching = panel.watching();
            let replay = panel.is_replay();
            let remote = panel
                .server_replay
                .as_mut()
                .and_then(|r| r.show(ui).map(|cmd| Request::Replay(r.game, cmd)));
            let action = panel.show(
                ui,
                MatchSession {
                    busy: self.busy,
                    preferences: self.preferences,
                    full_control: self.full_control,
                    keymap: &self.keymap,
                    auto_tap: self.auto_tap,
                    smart_stops: self.smart_stops,
                    turn_recap: self.turn_recap,
                    auto_pass_buttons: self.auto_pass_buttons,
                    ignored,
                    test_mode: self
                        .snapshot
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.test_mode),
                },
                store,
                images,
            );
            if replay {
                let request = if matches!(action, Some(MatchAction::Leave)) {
                    self.current = None;
                    self.games
                        .remove(index)
                        .server_replay
                        .filter(|r| r.done.is_none())
                        .map(|r| Request::Replay(r.game, crate::server_replay::Command::Stop))
                } else {
                    remote
                };
                if let Some(request) = request
                    && let Err(error) = self.request(request)
                {
                    self.report(error);
                }
                return;
            }
            match action {
                Some(MatchAction::Close) => {
                    if watching && let Err(error) = self.request(Request::CloseFinishedWatch(id)) {
                        self.report(error);
                    }
                    self.games.remove(index);
                    self.current = None;
                }
                Some(MatchAction::Leave) if watching => {
                    self.run_action(Request::QuitMatch(id));
                }
                Some(MatchAction::Leave) => self.leave_match = Some(LeaveMatch::Game(id)),
                Some(MatchAction::Answer { message_id, answer }) => {
                    self.run_action(Request::Answer {
                        game: id,
                        message_id,
                        answer,
                    });
                }
                Some(MatchAction::Player(action)) => {
                    if self.run_action(Request::GameAction { game: id, action }) {
                        self.games[index].action_queued(action);
                    }
                }
                Some(MatchAction::Request { message_id, button }) => {
                    self.run_action(Request::AnswerDialog {
                        game: id,
                        message_id,
                        button,
                    });
                }
                Some(MatchAction::Text {
                    action,
                    text,
                    answer,
                }) => {
                    self.run_action(Request::GameTextAction {
                        game: id,
                        action,
                        text,
                        answer,
                    });
                }
                Some(MatchAction::ActionThenAnswer {
                    action,
                    message_id,
                    answer,
                }) => {
                    self.run_action(Request::GameActionThenAnswer {
                        game: id,
                        action,
                        message_id,
                        answer,
                    });
                }
                Some(MatchAction::Preferences(preferences)) => {
                    match store.save_game_preferences(preferences) {
                        Ok(()) => {
                            self.preferences = preferences;
                            self.run_action(Request::GamePreferences(self.sent_preferences()));
                        }
                        Err(error) => self.report(error),
                    }
                }
                Some(MatchAction::Cheat) => {
                    self.run_action(Request::Cheat { game: id });
                }
                Some(MatchAction::FullControl(on)) => {
                    self.full_control = on;
                    self.run_action(Request::GamePreferences(self.sent_preferences()));
                }
                Some(MatchAction::Ignore(name, on)) => {
                    let server = self.server.trim();
                    let reply = if on {
                        self.ignore.add(server, &name)
                    } else {
                        self.ignore.remove(server, &name)
                    };
                    self.ignore_changed = true;
                    self.games[index].chat_reply(reply);
                }
                Some(MatchAction::Chat(message)) => {
                    let server = self.server.trim().to_owned();
                    if let Some(reply) = self.ignore.command(&server, &message) {
                        self.ignore_changed = true;
                        self.games[index].outbox.sent();
                        self.games[index].chat_reply(reply);
                        return;
                    }
                    self.run_action(Request::GameChat { game: id, message });
                }
                None => {}
            }
            return;
        }

        let title = if self.waiting() {
            "Waiting room"
        } else {
            "Lobby"
        };
        ui.label(RichText::new(title).size(29.0).strong());
        ui.add_space(9.0);
        // A dialog shows the lobby's notice itself.
        let shown = self.dialog.is_none();
        Self::notice_strip(&mut self.notice, ui, shown, "lobby-notice");
        ui.add_space(4.0);
        if self.disconnecting {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Disconnecting…");
            });
            return;
        }
        if self.snapshot.is_none() {
            self.show_connection(ui, store);
            return;
        }
        let mut disconnect = false;
        ui.horizontal_wrapped(|ui| {
            let weak = ui.visuals().weak_text_color();
            theme::joined_label(
                ui,
                [
                    RichText::new(format!("{}  ", self.guest)).strong(),
                    RichText::new(format!("connected to {}", self.server.trim())).color(weak),
                ],
            );
            disconnect = ui
                .add_enabled(!self.busy, egui::Button::new("Disconnect"))
                .clicked();
            self.replay_button(ui);
            if self.busy {
                ui.spinner();
                ui.weak("Waiting for XMage…");
            }
        });
        if disconnect {
            self.ask_leave(ui.ctx(), Leaving::Disconnect);
            return;
        }
        ui.add_space(15.0);
        if let Some(index) = self.shown_waiting() {
            self.show_waiting(ui, index, store, images);
        } else {
            let previous = self.page;
            ui.horizontal_wrapped(|ui| {
                for (page, label) in [
                    (LobbyPage::Tables, "Tables"),
                    (LobbyPage::Chat, "Chat and players"),
                    (LobbyPage::History, "Match history"),
                ] {
                    ui.selectable_value(&mut self.page, page, label);
                }
            });
            ui.add_space(6.0);
            match self.page {
                LobbyPage::Tables => self.show_tables(ui, store),
                LobbyPage::Chat => {
                    self.show_chat_and_players(ui, previous != self.page, store, images)
                }
                LobbyPage::History => self.show_history(ui, store, previous != self.page),
            }
        }
    }

    fn show_tournament_panel(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        let event = self
            .tournaments
            .iter_mut()
            .find(|e| Some(e.start.id) == self.selected_tournament)
            .expect("tournament screen has a session");
        let id = event.start.id;
        if (!self.games.is_empty() || !self.sideboards.is_empty())
            && !event.in_activity()
            && ui.button("Back to match").clicked()
        {
            self.show_tournament = false;
            if self.current.is_none() {
                self.current = self
                    .games
                    .last()
                    .map(MatchPanel::game)
                    .or_else(|| self.sideboards.last().map(|board| board.game));
            }
            ui.ctx().request_repaint();
        }
        Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
        let activity = event.in_activity();
        let request = ui
            .push_id(id, |ui| {
                event.show(
                    ui,
                    self.busy,
                    store,
                    images,
                    self.games.is_empty() && self.sideboards.is_empty(),
                    &self.guest,
                )
            })
            .inner;
        if std::mem::take(&mut event.close_window) {
            self.tournament_closed = true;
            self.show_tournament = false;
            self.current = None;
            ui.ctx().request_repaint();
        }
        // Between the games of a tournament match, the result of the game just ended stays in
        // front of the sideboard until it is closed, as in a match outside a tournament.
        if activity
            && let Some(panel) = self
                .games
                .iter_mut()
                .rev()
                .find(|p| p.parent_table() == Some(event.start.table))
        {
            panel.show_result(ui.ctx(), false);
        }
        let mark = event.take_mark();
        let chat = if !activity && event.chat.ready {
            ui.separator();
            ui.strong("Tournament chat");
            let server = self.server.trim().to_owned();
            let message = event.chat.show(
                ui,
                &format!("tournament-chat-{id}"),
                "Message to this tournament",
                self.busy || !matches!(request, Ok(None)),
                false,
                (store, images, &self.guest),
            );
            match message.map(|text| (self.ignore.command(&server, &text), text)) {
                Some((Some(reply), _)) => {
                    self.ignore_changed = true;
                    event.chat.reply(reply);
                    None
                }
                Some((None, text)) => Some(Request::TournamentChat(id, text)),
                None => None,
            }
        } else {
            None
        };
        if let Some(mark) = mark
            && let Err(error) = self.request(mark)
        {
            self.report(error);
        }
        match request.map(|request| request.or(chat)) {
            Ok(Some(
                request @ (Request::SaveLimitedDeck { .. } | Request::RefreshTournament(_)),
            )) => {
                if let Err(error) = self.request(request) {
                    self.report(error);
                }
            }
            Ok(Some(request)) => {
                self.run_action(request);
            }
            Ok(None) => {}
            Err(error) => self.report(error),
        }
    }

    /// The lobby chat with the players online beside it, as the stock lobby keeps its user
    /// list with the chat: the players on the left in about a third of the width, the chat on
    /// the right, both in the same frame and height.
    fn show_chat_and_players(
        &mut self,
        ui: &mut egui::Ui,
        opened: bool,
        store: &Store,
        images: &mut CardImages,
    ) {
        const GAP: f32 = 12.0;
        let width = ui.available_width();
        // The window's height, so a taller window shows more of both.
        let height = (ui.available_height() - 8.0).max(320.0);
        // A third of the width for the list, as the stock lobby keeps it, within what its rows
        // read at: the least holds a player's widest figures whole, "Disconnected" for the ping
        // too. The chat takes the rest.
        const LIST: (f32, f32) = (344.0, 460.0);
        let left = ((width - GAP) / 3.0).clamp(LIST.0, LIST.1);
        let right = width - GAP - left;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let panel = |ui: &mut egui::Ui,
                         size: egui::Vec2,
                         add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        // Filled to the size given, so both frames line up whatever they hold.
                        let inner = ui.available_size();
                        ui.set_min_size(inner);
                        ui.set_max_size(inner);
                        add(ui);
                    });
                });
            };
            panel(ui, egui::vec2(left, height), &mut |ui| {
                self.show_players(ui, opened);
            });
            panel(ui, egui::vec2(right, height), &mut |ui| {
                ui.strong("Lobby chat");
                self.show_lobby_chat(ui, store, images);
            });
        });
    }

    fn show_lobby_chat(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        if let Some(message) = self.lobby_chat.show(
            ui,
            "lobby-chat",
            "Lobby message",
            self.busy,
            true,
            (store, images, &self.guest),
        ) {
            let server = self.server.trim().to_owned();
            match self.ignore.command(&server, &message) {
                Some(reply) => {
                    self.ignore_changed = true;
                    self.lobby_chat.reply(reply);
                }
                None => {
                    self.run_action(Request::LobbyChat(message));
                }
            }
        }
    }

    /// The players online beside the chat: name and flag, what they are doing, the two
    /// ratings, and Whisper and Ignore.
    fn show_players(&mut self, ui: &mut egui::Ui, opened: bool) {
        ui.strong("Players");
        let refresh = ui
            .horizontal_wrapped(|ui| {
                ui.add(
                    crate::theme::singleline(ui, &mut self.player_search)
                        .hint_text("Find a player")
                        .desired_width(ui.available_width().min(200.0))
                        .char_limit(100),
                );
                ui.add_enabled(!self.busy, egui::Button::new("Refresh players"))
                    .clicked()
            })
            .inner;
        if (refresh || (opened && self.roster.is_none())) && !self.busy {
            self.list_asked = self.run_action(Request::RefreshPlayers);
            self.players_at = Some(Instant::now());
        }
        // Asked again every 10 s while it shows, as the stock lobby does.
        self.players_at = quiet_refresh(
            ui,
            self.players_at,
            Duration::from_secs(10),
            !self.busy,
            || self.request(Request::RefreshPlayers),
        );
        let Some(roster) = &self.roster else {
            ui.weak("Asking the server who is online…");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.weak(theme::counted(
                roster.players.len() as u64,
                "player",
                "players",
            ));
            sort_choice(ui, "players-sort", &PLAYER_SORTS, &mut self.player_sort);
        });
        let query = self.player_search.trim().to_lowercase();
        let server = self.server.trim().to_owned();
        let me = self.guest.trim().to_owned();
        let mut whisper = None;
        let mut toggle_ignore = None;
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("room-players-scroll")
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| {
                // A card a player, two lines high (the owner, 2026-12-15, of the four-line card:
                // too big, its space wasted): flag, name and what they play, with Whisper and
                // Ignore; then both ratings and the stock MQP, TQP and Ping columns, their names
                // short in a narrow list. Every place is fixed and nothing wraps, so a figure
                // changing every 10 s moves nothing (the owner, 2026-12-12).
                let mut players: Vec<&crate::lobby::RoomPlayer> = roster
                    .players
                    .iter()
                    .filter(|player| player.name.to_lowercase().contains(&query))
                    .collect();
                sort_players(&mut players, self.player_sort);
                let muted = theme::palette().muted;
                let (places, constructed, limited) = player_places(ui);
                ui.spacing_mut().item_spacing.y = 3.0;
                // Rows as high as their text, not as a full-size button.
                ui.spacing_mut().interact_size.y = 16.0;
                for (index, player) in players.into_iter().enumerate() {
                    if index > 0 {
                        ui.add(egui::Separator::default().spacing(7.0));
                    }
                    let activity = player.activity.trim();
                    // XMage's words for somebody in no game, which say nothing beside a name.
                    let idle = activity.is_empty() || activity == "not active";
                    let small = |text: &str| {
                        egui::Label::new(RichText::new(text).small().color(muted)).truncate()
                    };
                    egui::Sides::new().shrink_left().show(
                        ui,
                        |ui| {
                            crate::flags::show(ui, &player.flag);
                            ui.add(
                                egui::Label::new(RichText::new(&player.name).strong()).truncate(),
                            )
                            .on_hover_text(format!(
                                "{}{}\nMatches · {}\nTournaments · {}",
                                player.name,
                                if idle {
                                    String::new()
                                } else {
                                    format!("\n{activity}")
                                },
                                player.match_history,
                                player.tournament_history
                            ));
                            // In what the name leaves, so it moves nothing; a long name leaves
                            // too little to read, and its hover says it.
                            if !idle && ui.available_width() > 50.0 {
                                ui.add(small(activity)).on_hover_text(activity);
                            }
                        },
                        |ui| {
                            // Whisper through the server's \w command, or ignore, as the
                            // stock chat commands do.
                            if !player.name.eq_ignore_ascii_case(&me) {
                                let ignored = self.ignore.is_ignored(&server, &player.name);
                                if ui
                                    .small_button(if ignored { "Unignore" } else { "Ignore" })
                                    .clicked()
                                {
                                    toggle_ignore = Some((player.name.clone(), ignored));
                                }
                                if ui.small_button("Whisper").clicked() {
                                    whisper = Some(player.name.clone());
                                }
                            }
                        },
                    );
                    let (ping, ping_detail) = ping_cell(&player.ping);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = PLAYER_GAP;
                        for place in 0..=places.len() {
                            // The last, the ping, has the rest of the line.
                            let width = places
                                .get(place)
                                .copied()
                                .unwrap_or_else(|| ui.available_width());
                            let size =
                                egui::vec2(width, ui.text_style_height(&egui::TextStyle::Small));
                            let layout = egui::Layout::left_to_right(egui::Align::Center);
                            ui.allocate_ui_with_layout(size, layout, |ui| {
                                ui.set_min_width(width);
                                match place {
                                    0 => rating_cell(
                                        ui,
                                        (constructed, "Constructed"),
                                        player.constructed_rating,
                                    ),
                                    1 => {
                                        rating_cell(ui, (limited, "Limited"), player.limited_rating)
                                    }
                                    2 => {
                                        ui.add(small(&format!("MQP {}%", player.match_quit_ratio)))
                                            .on_hover_text(
                                                "MQP: the share of their matches this player quit.",
                                            );
                                    }
                                    3 => {
                                        ui.add(small(&format!(
                                            "TQP {}%",
                                            player.tournament_quit_ratio
                                        )))
                                        .on_hover_text(
                                            "TQP: the share of their tournaments this player quit.",
                                        );
                                    }
                                    _ => {
                                        ui.add(small(&ping)).on_hover_text(&ping_detail);
                                    }
                                }
                            });
                        }
                    });
                }
            });
        if let Some(name) = whisper {
            self.lobby_chat.outbox.draft = format!("\\w {name} ");
            // The chat is beside the list: the keyboard goes straight to it.
            ui.memory_mut(|memory| {
                memory.request_focus(egui::Id::new(("lobby-chat", "input")));
            });
        }
        if let Some((name, ignored)) = toggle_ignore {
            let reply = if ignored {
                self.ignore.remove(&server, &name)
            } else {
                self.ignore.add(&server, &name)
            };
            self.ignore_changed = true;
            self.notice.set((reply, false));
        }
    }

    fn show_history(&mut self, ui: &mut egui::Ui, store: &Store, opened: bool) {
        // Your record on this device, as XMage Nexus keeps it: every game you finished.
        if opened || self.record.is_none() {
            use crate::catalogue::RecordBy;
            self.record = Some(
                [RecordBy::Format, RecordBy::Deck, RecordBy::Opponents]
                    .map(|by| store.game_tallies(by).unwrap_or_default()),
            );
        }
        if let Some(record) = &self.record
            && !record[0].is_empty()
        {
            egui::CollapsingHeader::new(RichText::new("Your record on this device").strong())
                .default_open(true)
                .show(ui, |ui| {
                    // Three columns side by side, narrower in a narrow window; a long name
                    // shortens before its tally.
                    const HEADINGS: [&str; 3] = ["By format", "By deck", "By opponent"];
                    theme::tile_grid(
                        ui,
                        260.0,
                        14.0,
                        HEADINGS.len(),
                        HEADINGS.len(),
                        |ui, index, _| {
                            ui.label(RichText::new(HEADINGS[index]).small().strong());
                            for (name, tally) in record[index].iter().take(8) {
                                egui::Sides::new().shrink_left().show(
                                    ui,
                                    |ui| {
                                        ui.add(egui::Label::new(name).truncate())
                                            .on_hover_text(name);
                                    },
                                    |ui| {
                                        ui.weak(tally.text());
                                    },
                                );
                            }
                        },
                    );
                });
            ui.add_space(8.0);
        }
        let refresh = ui
            .horizontal_wrapped(|ui| {
                ui.add(
                    crate::theme::singleline(ui, &mut self.history_search)
                        .hint_text("Find a match or player")
                        .char_limit(100),
                );
                ui.add_enabled(!self.busy, egui::Button::new("Refresh history"))
                    .clicked()
            })
            .inner;
        if (refresh || (opened && self.history.is_none())) && !self.busy {
            self.list_asked = self.run_action(Request::RefreshHistory);
            self.history_at = Some(Instant::now());
        }
        // Asked again every 30 s while it shows, as the stock lobby's finished matches.
        self.history_at = quiet_refresh(
            ui,
            self.history_at,
            Duration::from_secs(30),
            !self.busy,
            || self.request(Request::RefreshHistory),
        );
        let Some(history) = &self.history else { return };
        sort_choice(ui, "history-sort", &HISTORY_SORTS, &mut self.history_sort);
        let query = self.history_search.trim().to_lowercase();
        let mut matches: Vec<&crate::lobby::FinishedMatch> = history
            .iter()
            .filter(|entry| {
                [&entry.name, &entry.players, &entry.format, &entry.mode]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect();
        sort_history(&mut matches, self.history_sort);
        if matches.is_empty() {
            ui.weak("No finished matches found.");
        }
        let width = ui.available_width();
        let mut replay = None;
        let mut show = None;
        let has_actions = matches
            .iter()
            .any(|entry| entry.tournament.is_some() || !entry.replays.is_empty());
        let width = if has_actions { width - 95.0 } else { width };
        egui::Grid::new("match-history")
            .striped(true)
            .show(ui, |ui| {
                if has_actions {
                    ui.strong("Action");
                }
                for heading in ["Match", "Format and mode", "Result", "Duration"] {
                    ui.strong(heading);
                }
                ui.end_row();
                for entry in matches {
                    if has_actions {
                        match entry.replays.as_slice() {
                            [] => {
                                if let Some(table) = entry.tournament {
                                    if ui
                                        .add_enabled(!self.busy, egui::Button::new("Show"))
                                        .clicked()
                                    {
                                        show = Some(table);
                                    }
                                } else {
                                    ui.label("–");
                                }
                            }
                            [game] => {
                                if ui.button("Replay").clicked() {
                                    replay = Some((*game, entry.name.clone()));
                                }
                            }
                            games => {
                                ui.menu_button("Replay", |ui| {
                                    for (i, game) in games.iter().enumerate() {
                                        if ui.button(format!("Game {}", i + 1)).clicked() {
                                            replay = Some((
                                                *game,
                                                format!("{} · Game {}", entry.name, i + 1),
                                            ));
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        }
                    }
                    grid_label(
                        ui,
                        if entry.name.is_empty() {
                            "Unnamed match"
                        } else {
                            &entry.name
                        },
                        (width * 0.22).max(100.0),
                    )
                    .on_hover_text(format!("Players: {}", entry.players));
                    grid_label(
                        ui,
                        &format!(
                            "{} · {}{}",
                            entry.format,
                            entry.mode,
                            if entry.rated { " · Rated" } else { "" }
                        ),
                        (width * 0.28).max(115.0),
                    )
                    .on_hover_text(format!("{} · {}", entry.format, entry.mode));
                    grid_label(ui, &entry.result, (width * 0.28).max(115.0))
                        .on_hover_text(&entry.result);
                    // The stock Duration, Start Time and End Time columns.
                    let times = [("Started", entry.start), ("Ended", entry.end)]
                        .into_iter()
                        .filter_map(|(label, at)| {
                            Some(format!("{label} {}", crate::clock::local_date_time(at?)?))
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    let duration = grid_label(
                        ui,
                        &entry.duration().unwrap_or_else(|| "–".into()),
                        (width * 0.12).max(70.0),
                    );
                    if !times.is_empty() {
                        duration.on_hover_text(times);
                    }
                    ui.end_row();
                }
            });
        if let Some(table) = show {
            if let Some(event) = self.tournaments.iter().find(|e| e.start.table == table) {
                self.selected_tournament = Some(event.start.id);
                self.tournament_closed = false;
                self.show_tournament = true;
            } else {
                self.run_action(Request::ShowFinishedTournament(table));
            }
        }
        if let Some((game, title)) = replay {
            self.open_server_replay(game, &title);
        }
    }

    fn open_server_replay(&mut self, game: Uuid, title: &str) {
        if let Some(panel) = self.games.iter().find(|p| {
            p.server_replay
                .as_ref()
                .is_some_and(|r| r.game == game && r.done.is_none())
        }) {
            self.current = Some(panel.game());
        } else {
            if let Err(error) =
                self.request(Request::Replay(game, crate::server_replay::Command::Open))
            {
                self.report(error);
                return;
            }
            let panel = MatchPanel::from_server_replay(game, title);
            self.current = Some(panel.game());
            self.games.push(panel);
        }
        self.show_tournament = false;
    }

    /// Open replay…: a replay file saved from a game opens as a tab of its own, with no server.
    fn replay_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.replay_file.is_none(),
                egui::Button::new("Open replay…"),
            )
            .on_hover_text("Look through a game saved with Save replay…; no server is needed.")
            .clicked()
        {
            let filters = [("XMage Rust replay", &[crate::replay::EXTENSION][..])];
            self.replay_file = Some(
                match crate::locations::remembered(crate::locations::Place::Replays)
                    .filter(|folder| folder.is_dir())
                {
                    Some(folder) => {
                        crate::native_file::open_in(ui.ctx(), "Open a replay", &filters, &folder)
                    }
                    None => crate::native_file::open(ui.ctx(), "Open a replay", &filters),
                },
            );
        }
        let Some(pending) = &self.replay_file else {
            return;
        };
        match pending.answer() {
            crate::native_file::Answer::Waiting => {}
            crate::native_file::Answer::Cancelled => self.replay_file = None,
            crate::native_file::Answer::Chosen(path) => {
                self.replay_file = None;
                match crate::replay::Recording::open(&path) {
                    Ok(recording) => {
                        let panel = MatchPanel::from_replay(recording);
                        self.current = Some(panel.game());
                        self.show_tournament = false;
                        self.games.push(panel);
                    }
                    Err(error) => self.report(error),
                }
            }
        }
    }

    fn show_connection(&mut self, ui: &mut egui::Ui, store: &Store) {
        // The stock auto-connect: once at start, to the last server and name, as a guest.
        if std::mem::take(&mut self.auto_connect_due)
            && self.session.is_none()
            && self.invite.is_none()
            && let Err(error) = self.connect(ui.ctx())
        {
            self.report(error);
        }
        ui.horizontal(|ui| {
            ui.weak(format!(
                "Connect to an XMage {} server.",
                crate::client::VERSION
            ));
            self.replay_button(ui);
        });
        if let Some(invite) = &self.invite {
            ui.add_space(8.0);
            ui.colored_label(
                theme::palette().accent,
                format!(
                    "You're invited to a table on {}. Connect to join it.",
                    invite.server
                ),
            );
        }
        ui.add_space(12.0);
        let mut connect = false;
        let mut connect_by_enter = false;
        const INPUT_WIDTH: f32 = 320.0;
        ui.add_enabled_ui(self.session.is_none(), |ui| {
            if !self.profiles.is_empty() {
                crate::combo_box::ComboBox::from_id_salt("recent-servers")
                    .selected_text("Recent servers")
                    .width(INPUT_WIDTH)
                    .show_ui(ui, |ui| {
                        for profile in &self.profiles {
                            if ui
                                .selectable_label(
                                    profile.server.eq_ignore_ascii_case(&self.server),
                                    &profile.server,
                                )
                                .clicked()
                            {
                                self.server.clone_from(&profile.server);
                                self.guest.clone_from(&profile.username);
                                self.password.clear();
                            }
                        }
                    });
            }
            ui.label("Server");
            // The standard servers in one click, or any other by its address.
            let chosen = standard_server(&self.server);
            for (index, (name, address, about)) in STANDARD_SERVERS.iter().enumerate() {
                if ui
                    .radio(chosen == Some(index), *name)
                    .on_hover_text(format!("{address}. {about}"))
                    .clicked()
                    && chosen != Some(index)
                {
                    self.server = (*address).to_owned();
                    self.other_server = false;
                    self.password.clear();
                }
            }
            let other = chosen.is_none() || self.other_server;
            if ui.radio(other, "Another server").clicked() && !other {
                self.other_server = true;
                self.server.clear();
                self.password.clear();
            }
            if other {
                let address = ui.add(
                    crate::theme::singleline(ui, &mut self.server)
                        .background_color(theme::palette().input)
                        .hint_text("Host and port, such as xmage.example.org:17171")
                        .desired_width(INPUT_WIDTH)
                        .char_limit(256),
                );
                if address.changed() {
                    self.password.clear();
                }
                // Enter in the address connects too, as in the stock dialog.
                connect_by_enter |=
                    address.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            } else if let Some((_, address, about)) = chosen.map(|index| STANDARD_SERVERS[index]) {
                ui.weak(format!("{address} · {about}"));
            }
            ui.add_space(7.0);
            ui.label("Username");
            let name = ui.add(
                crate::theme::singleline(ui, &mut self.guest)
                    .background_color(theme::palette().input)
                    .hint_text("Account or guest name")
                    .desired_width(INPUT_WIDTH)
                    .char_limit(249),
            );
            ui.add_space(7.0);
            ui.label("Password");
            let password = ui.add(
                crate::theme::singleline(ui, &mut self.password)
                    .background_color(theme::palette().input)
                    .password(true)
                    .hint_text("Leave empty for guest sign-in")
                    .desired_width(INPUT_WIDTH)
                    .char_limit(250),
            );
            if !self.password.is_empty() {
                ui.add_space(4.0);
                ui.scope(|ui| {
                    ui.set_max_width(INPUT_WIDTH);
                    ui.add(
                        egui::Label::new(egui::RichText::new(UNENCRYPTED).small().weak()).wrap(),
                    )
                    .on_hover_text(UNENCRYPTED_WHY);
                });
            }
            ui.add_space(4.0);
            let auto = ui
                .checkbox(
                    &mut self.auto_connect,
                    "Automatically connect to this server next time",
                )
                .on_hover_text(
                    "At the next start, connect at once to the last server with the last user \
                     name, as a guest, instead of waiting here.",
                );
            if auto.changed()
                && let Err(error) = store.save_setting(AUTO_CONNECT, &self.auto_connect)
            {
                self.report(error);
            }
            ui.add_space(6.0);
            // Why Connect is off, in the stock dialog's words.
            let missing = server_address(&self.server)
                .err()
                .map(|error| error.to_string())
                .or_else(|| {
                    self.guest
                        .trim()
                        .is_empty()
                        .then(|| "Please provide a user name".to_owned())
                });
            let button = ui.add_enabled(
                missing.is_none(),
                egui::Button::new(if self.password.is_empty() {
                    "Connect as guest"
                } else {
                    "Sign in"
                }),
            );
            if let Some(missing) = &missing {
                button.clone().on_disabled_hover_text(missing);
            }
            connect = button.clicked()
                || (button.enabled()
                    && (connect_by_enter
                        || ((name.lost_focus() || password.lost_focus())
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)))));
            ui.horizontal(|ui| {
                for (label, register) in [("Create account", true), ("Reset password", false)] {
                    if ui
                        .add_enabled(!self.server.trim().is_empty(), egui::Button::new(label))
                        .clicked()
                    {
                        self.account = Some(AccountDialog {
                            register,
                            username: self.guest.clone(),
                            email: account_emails(store)
                                .remove(&email_key(&self.server))
                                .unwrap_or_default(),
                            code: String::new(),
                            password: String::new(),
                            confirmation: String::new(),
                            message: Held::default(),
                        });
                    }
                }
            });
            // XMage's server comes with accounts turned off, and the public servers keep them
            // so: the account buttons only answer that there are none.
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.set_max_width(INPUT_WIDTH);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Accounts are off on most XMage servers, XMage Beta among them, as \
                             the stock server comes: leave the password empty and connect as a \
                             guest under any name. Create account and Reset password work only \
                             on a server with accounts turned on.",
                        )
                        .small()
                        .color(theme::palette().muted),
                    )
                    .wrap(),
                );
            });
        });
        if self.session.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Connecting…");
                if ui.button("Cancel").clicked() {
                    self.disconnect(ui.ctx());
                }
            });
        }
        if connect && let Err(error) = self.connect(ui.ctx()) {
            self.report(error);
        }
        self.show_account(ui.ctx(), store);
    }

    /// The oldest message from the server in a dialog over every screen, until OK closes it,
    /// as the stock client's message dialog.
    pub fn show_server_message(&mut self, context: &egui::Context) {
        let Some((title, message)) = self.server_messages.front() else {
            return;
        };
        let shown = crate::theme::modal(context, egui::Id::new("server-message"), |ui| {
            crate::theme::dialog_heading(ui, title);
            ui.set_max_width(460.0);
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show_scroll(ui, |ui| {
                    crate::mana::label(ui, message, |text| egui::RichText::new(text));
                });
            ui.add_space(6.0);
            ui.button("OK").clicked()
        });
        if shown.inner || shown.should_close() {
            self.server_messages.pop_front();
        }
    }

    fn show_account(&mut self, context: &egui::Context, store: &Store) {
        let Some(dialog) = &mut self.account else {
            return;
        };
        let pending = self.account_job.is_some();
        let mut action = None;
        let mut close = false;
        let response = crate::theme::modal(context, egui::Id::new("xmage-account"), |ui| {
            crate::theme::dialog_heading(
                ui,
                if dialog.register {
                    "Create XMage account"
                } else {
                    "Reset XMage password"
                },
            );
            ui.weak(self.server.trim());
            ui.add(egui::Label::new(egui::RichText::new(UNENCRYPTED).small().weak()).wrap())
                .on_hover_text(UNENCRYPTED_WHY);
            ui.add_enabled_ui(!pending, |ui| {
                if dialog.register {
                    ui.label("Username");
                    ui.add(crate::theme::singleline(ui, &mut dialog.username).char_limit(249));
                }
                ui.label("Email address");
                ui.add(crate::theme::singleline(ui, &mut dialog.email).char_limit(250));
                let email = dialog.email.trim();
                let email_ready = email
                    .split_once('@')
                    .is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty())
                    && !email.contains(char::is_whitespace);
                if dialog.register {
                    if ui
                        .add_enabled(
                            email_ready && validate_login_name(dialog.username.trim()).is_ok(),
                            egui::Button::new("Register and email initial password"),
                        )
                        .clicked()
                    {
                        action = Some((
                            AccountAction::Register {
                                username: dialog.username.trim().to_owned(),
                                email: email.to_owned(),
                            },
                            "Account created. Check your email for the initial password.",
                        ));
                    }
                } else {
                    if ui
                        .add_enabled(email_ready, egui::Button::new("Email reset code"))
                        .clicked()
                    {
                        action = Some((
                            AccountAction::SendResetCode {
                                email: email.to_owned(),
                            },
                            "Reset code requested. Check your email.",
                        ));
                    }
                    ui.label("Reset code");
                    ui.add(crate::theme::singleline(ui, &mut dialog.code).char_limit(6));
                    ui.label("New password");
                    ui.add(
                        crate::theme::singleline(ui, &mut dialog.password)
                            .password(true)
                            .char_limit(100),
                    );
                    ui.label("Confirm password");
                    ui.add(
                        crate::theme::singleline(ui, &mut dialog.confirmation)
                            .password(true)
                            .char_limit(100),
                    );
                    let code = dialog.code.trim();
                    let same =
                        !dialog.password.is_empty() && dialog.password == dialog.confirmation;
                    if !dialog.confirmation.is_empty() && !same {
                        ui.weak("The passwords must match.");
                    }
                    if ui
                        .add_enabled(
                            email_ready
                                && same
                                && code.len() == 6
                                && code.bytes().all(|byte| byte.is_ascii_digit()),
                            egui::Button::new("Reset password"),
                        )
                        .clicked()
                    {
                        action = Some((
                            AccountAction::ResetPassword {
                                email: email.to_owned(),
                                code: code.to_owned(),
                                password: std::mem::take(&mut dialog.password),
                            },
                            "Password reset. Sign in with the new password.",
                        ));
                        dialog.confirmation.clear();
                        dialog.code.clear();
                    }
                }
            });
            let visuals = ui.visuals();
            let (error_colour, text_colour) = (visuals.error_fg_color, visuals.text_color());
            let shown = dialog.message.shown(error_colour, text_colour);
            if crate::notice::strip(ui, "account-notice", shown).over {
                dialog.message.clear();
            }
            if pending {
                ui.spinner();
            } else {
                close = ui.button("Close").clicked();
            }
        });
        if close || (!pending && response.should_close()) {
            self.account = None;
        } else if let Some((action, success)) = action {
            dialog.message.clear();
            let server = self.server.trim().to_owned();
            // The e-mail is kept for this server, as stock keeps it for the next form.
            let (AccountAction::Register { email, .. }
            | AccountAction::SendResetCode { email }
            | AccountAction::ResetPassword { email, .. }) = &action;
            let mut emails = account_emails(store);
            emails.insert(email_key(&server), email.clone());
            if let Err(error) = store.save_setting(ACCOUNT_EMAILS, &emails) {
                eprintln!("Could not keep the account e-mail: {error:#}");
            }
            let repaint = context.clone();
            let (send, receive) = mpsc::channel();
            match thread::Builder::new()
                .name("xmage-account".into())
                .spawn(move || {
                    // As Connect does: a server typed without a port gets 17171.
                    let result = server_address(&server)
                        .and_then(|server| perform_account_action(&server, action));
                    let _ = send.send(result.map(|()| success));
                    repaint.request_repaint();
                }) {
                Ok(_) => self.account_job = Some(receive),
                Err(error) => dialog.message.set((error.to_string(), true)),
            }
        }
    }

    fn show_tables(&mut self, ui: &mut egui::Ui, store: &Store) {
        let snapshot = self
            .snapshot
            .as_ref()
            .expect("connected lobby has a snapshot");
        let mut create = false;
        let mut create_tournament = false;
        let mut refresh = false;
        let mut quick = false;
        ui.horizontal_wrapped(|ui| {
            // MTG Arena's Play: straight into a game against the computer, with its deck in
            // one frame so the deck isn't taken for Create match's.
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    quick = ui
                .add_enabled(
                    !self.busy
                        && !snapshot.game_modes.is_empty()
                        && !snapshot.computer_kinds.is_empty(),
                    theme::primary("Play vs computer"),
                )
                .on_hover_text(
                    "Your last match's settings with the deck beside, against the computer, \
                     started at once.",
                )
                .clicked();
                    play_deck_choice(
                        ui,
                        store,
                        &mut self.play_deck,
                        &mut self.play_decks,
                        &mut self.notice,
                    );
                });
            });
            create = ui
                .add_enabled(
                    !self.busy
                        && !snapshot.game_modes.is_empty()
                        && !snapshot.deck_formats.is_empty(),
                    egui::Button::new("Create match"),
                )
                .clicked();
            create_tournament = ui
                .add_enabled(
                    !self.busy && !snapshot.tournament_modes.is_empty(),
                    egui::Button::new("Create tournament"),
                )
                .clicked();
            refresh = ui
                .add_enabled(!self.busy, egui::Button::new("Refresh"))
                .clicked();
            if ui
                .add_enabled(!self.busy, egui::Button::new("Join from invite…"))
                .on_hover_text("Paste an xmage://join link a friend sent you.")
                .clicked()
            {
                self.invite_entry = Some(String::new());
            }
        });
        // Finding a table on a line of its own: a combo box's width isn't known before it is
        // drawn, so egui can't wrap it onto the next line and it ran off a narrow window.
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.only_open, "Open seats only");
            let label = if self.table_filter.is_default() {
                "Filters".to_owned()
            } else {
                "Filters · on".to_owned()
            };
            ui.toggle_value(&mut self.filters_open, label);
            let sorted = (self.table_sort, self.table_sort_reversed);
            theme::together(ui, |ui| {
                crate::combo_box::ComboBox::from_id_salt("table-sort")
                    .selected_text(format!("Sort: {}", self.table_sort.label()))
                    .show_ui(ui, |ui| {
                        for sort in TableSort::ALL {
                            ui.selectable_value(&mut self.table_sort, sort, sort.label());
                        }
                    });
                if ui
                    .add_enabled(
                        self.table_sort != TableSort::Server,
                        egui::Button::new(if self.table_sort_reversed {
                            "⏷"
                        } else {
                            "⏶"
                        }),
                    )
                    .on_hover_text("Sort the other way round")
                    .clicked()
                {
                    self.table_sort_reversed = !self.table_sort_reversed;
                }
            });
            if (self.table_sort, self.table_sort_reversed) != sorted
                && let Err(error) = store.save_setting(
                    TABLE_SORT_SETTING,
                    &(self.table_sort, self.table_sort_reversed),
                )
            {
                self.notice.set((format!("{error:#}"), true));
            }
            ui.add(
                crate::theme::singleline(ui, &mut self.query)
                    .background_color(theme::palette().input)
                    .hint_text("Find a table or format")
                    .desired_width(210.0)
                    .char_limit(100),
            );
        });
        if self.filters_open {
            ui.add_space(6.0);
            let mut changed = false;
            // Each group a row of its own: its name in a fixed column, its toggles wrapping beside
            // it, and a wrapped row pushes the next one down (a grid didn't make room for it).
            const NAME_WIDTH: f32 = 64.0;
            for (group, toggles) in TABLE_FILTERS {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(NAME_WIDTH, 0.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(NAME_WIDTH);
                            ui.label(RichText::new(group).small().color(theme::palette().muted));
                        },
                    );
                    ui.horizontal_wrapped(|ui| {
                        for toggle in toggles {
                            if ui
                                .selectable_label(self.table_filter.is_on(toggle.key), toggle.label)
                                .clicked()
                            {
                                self.table_filter.toggle(toggle.key);
                                changed = true;
                            }
                        }
                    });
                });
                ui.add_space(2.0);
            }
            if !self.table_filter.is_default() && ui.button("Show every table").clicked() {
                self.table_filter = TableFilter::default();
                changed = true;
            }
            if changed
                && let Err(error) = store.save_setting(TABLE_FILTERS_SETTING, &self.table_filter)
            {
                self.notice.set((format!("{error:#}"), true));
            }
        }
        ui.add_space(10.0);
        let mut join = None;
        let mut watch = None;
        let query = self.query.trim().to_lowercase();
        let mut tables: Vec<&Table> = snapshot
            .tables
            .iter()
            .filter(|table| {
                self.table_filter.shows(table)
                    && !self
                        .ignore
                        .hides_table(self.server.trim(), &table.controller)
                    && (!self.only_open || table.can_join())
                    && (query.is_empty()
                        || [
                            table.display_name(),
                            &table.controller,
                            &table.deck_format,
                            &table.game_mode,
                            &table.info,
                        ]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query)))
            })
            .collect();
        // The stock lobby sorts by any column, either way.
        self.table_sort.apply(&mut tables, self.table_sort_reversed);
        if tables.is_empty() {
            let message = if !query.is_empty() {
                "No tables match your search."
            } else if !self.table_filter.is_default() && !snapshot.tables.is_empty() {
                "No tables match the filters."
            } else if self.only_open {
                "No tables with open seats."
            } else {
                "No tables in the main lobby."
            };
            ui.label(message);
        } else {
            let width = ui.available_width();
            let format_width = (width * 0.22).clamp(125.0, 245.0);
            let mode_width = (width * 0.22).clamp(140.0, 260.0);
            // Seats, status and the Join button take about 400 points with the row's margins;
            // a window too narrow for that and a readable name takes each row on two lines.
            let name_width = width - format_width - mode_width - 400.0;
            let name_width = if name_width < 160.0 { 0.0 } else { name_width };
            for table in tables {
                if let Some(chosen) =
                    table_row(ui, table, [name_width, format_width, mode_width], self.busy)
                {
                    if chosen {
                        join = Some(table.clone());
                    } else {
                        watch = Some(table.id);
                    }
                }
            }
        }

        // Join from invite: a pasted link becomes the invite.
        if let Some(entry) = &mut self.invite_entry {
            let mut chosen = None;
            let shown = crate::theme::modal(ui.ctx(), egui::Id::new("join-from-invite"), |ui| {
                crate::theme::dialog_heading(ui, "Join from invite");
                ui.label("Paste the link a friend sent you:");
                let field = ui.add(
                    crate::theme::singleline(ui, entry)
                        .hint_text("xmage://join/…")
                        .desired_width(420.0)
                        .char_limit(512),
                );
                // Ready for Ctrl+V as it opens.
                if entry.is_empty() && ui.memory(|memory| memory.focused().is_none()) {
                    field.request_focus();
                }
                let parsed = crate::invite::parse(entry);
                if !entry.trim().is_empty() && parsed.is_none() {
                    ui.colored_label(theme::palette().warning, "That isn't an invite link.");
                }
                let enter =
                    field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(parsed.is_some(), theme::primary("Join"))
                    .clicked()
                    || (enter && parsed.is_some())
                {
                    chosen = parsed;
                }
            });
            if let Some(invite) = chosen {
                self.invite = Some(invite);
                self.invite_missed = None;
                self.invite_entry = None;
            } else if shown.should_close() {
                self.invite_entry = None;
            }
        }
        // An invite opens its table's Join once this server's tables are listed.
        if join.is_none()
            && watch.is_none()
            && let Some(invite) = self.invite.take()
        {
            if self
                .waiting
                .iter()
                .any(|waiting| waiting.joined.table == invite.table)
            {
                self.notice.set((
                    "You're already at the table you're invited to.".to_owned(),
                    false,
                ));
            } else if !invite.is_on(&self.server) {
                self.notice.set((
                    format!(
                        "The invite is to a table on {}; you're connected to {}. Disconnect \
                         and connect there to join it.",
                        invite.server,
                        self.server.trim()
                    ),
                    true,
                ));
            } else {
                match snapshot
                    .tables
                    .iter()
                    .find(|table| table.id == invite.table)
                {
                    Some(table) if table.can_join() => join = Some(table.clone()),
                    Some(_) => {
                        self.notice.set((
                            "The table you're invited to has no open seat now.".to_owned(),
                            true,
                        ));
                    }
                    // Not listed yet: ask for the list again and wait a few seconds for it.
                    None if self
                        .invite_missed
                        .is_none_or(|since| since.elapsed() < Duration::from_secs(8)) =>
                    {
                        // The refresh goes out only when nothing else is asked this frame; the
                        // wait starts once it has.
                        if self.invite_missed.is_none() && !(create || create_tournament || quick) {
                            self.invite_missed = Some(std::time::Instant::now());
                            refresh = true;
                        }
                        self.invite = Some(invite);
                        ui.ctx().request_repaint_after(Duration::from_millis(500));
                    }
                    None => {
                        self.notice.set((
                            "The table you're invited to isn't open any more.".to_owned(),
                            true,
                        ));
                    }
                }
            }
        }
        if let Some(table) = watch {
            // Show on the tournament you play in brings its screen back, as the server's
            // answer to the stock Show does.
            if let Some(event) = self
                .tournaments
                .iter()
                .find(|event| event.start.table == table)
            {
                self.selected_tournament = Some(event.start.id);
                self.tournament_closed = false;
                self.current = None;
                self.show_tournament = true;
            } else {
                self.run_action(Request::WatchMatch(table));
            }
            return;
        }
        if quick {
            match quick_match(snapshot, store, self.quick_deck(), self.banned()) {
                Ok(request) => {
                    if self.run_action(request) {
                        self.quick_start = true;
                    }
                }
                Err(error) => self.report(error),
            }
            return;
        }
        let dialog = if create_tournament {
            let Some(defaults) = default_tournament(snapshot) else {
                return;
            };
            (|| {
                // The form starts from the last tournament created, while the server still
                // offers its mode, as the stock dialog keeps its settings.
                let options = Box::new(
                    store
                        .setting::<TournamentDraft>(TOURNAMENT_DRAFT)
                        .ok()
                        .flatten()
                        .and_then(|draft| draft.apply(snapshot, defaults.clone()))
                        .unwrap_or(defaults),
                );
                Ok(Some(Dialog::CreateTournament {
                    options,
                    decks: DeckPicker::new(store)?,
                    sets: store.catalogue_sets()?,
                    set_search: String::new(),
                    imports: TournamentFiles::default(),
                }))
            })()
        } else if create {
            let Some(mode) = stock_mode(snapshot) else {
                return;
            };
            let format = stock_format(snapshot);
            // The form starts from the last match created, while the server still offers it.
            let last = store.setting::<MatchDraft>(MATCH_DRAFT).ok().flatten();
            DeckPicker::new(store).map(|decks| {
                let (options, computers) = last
                    .and_then(|draft| match_form(&draft, snapshot, &decks))
                    .unwrap_or_else(|| (default_match(mode, format), Vec::new()));
                Some(Dialog::Create {
                    decks,
                    computers,
                    options,
                })
            })
        } else if let Some(table) = join {
            DeckPicker::new(store).map(|decks| {
                Some(Dialog::Join {
                    table,
                    decks,
                    password: String::new(),
                })
            })
        } else if refresh {
            self.request(Request::Refresh).map(|()| None)
        } else {
            return;
        };
        match dialog {
            Ok(dialog) => self.dialog = dialog,
            Err(error) => self.report(error),
        }
    }

    fn show_waiting(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        store: &Store,
        images: &mut CardImages,
    ) {
        let mut swap = None;
        let mut reopen = None;
        let waiting = &mut self.waiting[index];
        let table_id = waiting.joined.table;
        if let Some(details) = &waiting.details {
            let table = &details.table;
            ui.label(RichText::new(table.display_name()).size(22.0).strong());
            ui.weak(format!("{} · {}", table.game_mode, table.deck_format));
            ui.add_space(9.0);
            ui.label(format!(
                "{} of {} seats filled · {}",
                table.occupied_seats,
                table.total_seats,
                table.status_label()
            ));
            ui.add_space(8.0);
            // Each seat as the stock waiting room's row: seat, name and flag, then its rating,
            // player type and history; an open seat shows only its number. XMage swaps seats
            // only once every seat is taken, so the owner's moves wait for Ready to start, as
            // in stock.
            let ready = table.state == "READY TO START";
            let moves = waiting.owner && table.is_waiting();
            let mut removing = None;
            for (index, player) in details.players.iter().enumerate() {
                ui.push_id(index, |ui| {
                    let Some(player) = player.as_deref() else {
                        ui.label(format!("Seat {}    Open seat", index + 1));
                        return;
                    };
                    let you = player.eq_ignore_ascii_case(&self.guest);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "Seat {}    {player}{}",
                            index + 1,
                            if you { " (you)" } else { "" }
                        ));
                        if let Some(flag) = details.flags.get(index) {
                            crate::flags::show(ui, flag);
                        }
                        if !moves {
                            return;
                        }
                        for (label, neighbor) in [
                            ("⏶", index.checked_sub(1)),
                            (
                                "⏷",
                                (index + 1 < details.players.len()).then_some(index + 1),
                            ),
                        ] {
                            let button = ui
                                .add_enabled(
                                    !self.busy && ready && neighbor.is_some(),
                                    egui::Button::new(label),
                                )
                                .on_hover_text("Move seat")
                                .on_disabled_hover_text(if ready {
                                    "Move seat"
                                } else {
                                    "XMage moves seats once every seat is taken"
                                });
                            if button.clicked()
                                && let Some(neighbor) = neighbor
                            {
                                swap = Some(Request::SwapSeats {
                                    table: table_id,
                                    first: index as i32,
                                    second: neighbor as i32,
                                });
                            }
                        }
                        // XMage can't take one player off; a match is opened again without
                        // them.
                        let removable =
                            !you && !waiting.joined.tournament && !is_computer_name(player);
                        if removable
                            && ui
                                .add_enabled(!self.busy, egui::Button::new("Remove…"))
                                .on_hover_text(format!("Open this table again without {player}"))
                                .clicked()
                        {
                            removing = Some(player.to_owned());
                        }
                    });
                    // The stock waiting room's Rating, Player Type and History columns.
                    if let Some(facts) = details.seats.get(index) {
                        let mut parts = vec![format!("Rating {}", facts.rating)];
                        if !facts.kind.is_empty() {
                            parts.push(facts.kind.clone());
                        }
                        if !facts.history.trim().is_empty() {
                            parts.push(facts.history.trim().to_owned());
                        }
                        ui.indent("seat-facts", |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(parts.join(" · ")).weak()).wrap(),
                            );
                        });
                    }
                });
            }
            if removing.is_some() {
                waiting.removing = removing;
            }
            // Asked only while that player still sits at the table.
            if let Some(player) = waiting.removing.clone().filter(|player| {
                details
                    .players
                    .iter()
                    .any(|seated| seated.as_deref() == Some(player.as_str()))
            }) {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(format!(
                        "XMage can't take one player off a table. Open it again without \
                         {player}? The table closes and opens at once with the same \
                         settings; {player} can't join it, and the others join again."
                    ));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !self.busy,
                                theme::primary(&format!("Reopen without {player}")),
                            )
                            .clicked()
                        {
                            reopen = Some(Request::Reopen {
                                table: table_id,
                                without: player.clone(),
                            });
                        }
                        if ui.button("Cancel").clicked() {
                            waiting.removing = None;
                        }
                    });
                });
            }
            if table.is_waiting() && table.occupied_seats < table.total_seats {
                ui.add_space(6.0);
                let link = crate::invite::Invite {
                    server: self.server.trim().to_owned(),
                    table: table_id,
                }
                .link();
                if ui
                    .button("Copy invite link")
                    .on_hover_text(
                        "A link to send a friend. It opens their client on this server with \
                         this table's Join; a password stays with you to tell them.",
                    )
                    .clicked()
                {
                    // Only an address a friend's client takes back: a host name or IPv4
                    // address with its port.
                    if crate::invite::parse(&link).is_some() {
                        ui.ctx().copy_text(link);
                        self.notice.set(("Invite link copied.".to_owned(), false));
                    } else {
                        self.notice.set((
                            format!(
                                "\"{}\" can't go in an invite link; links take a host name or \
                                 IPv4 address and a port.",
                                self.server.trim()
                            ),
                            true,
                        ));
                    }
                }
            }
            ui.add_space(8.0);
            if !table.is_waiting() {
                ui.weak(if waiting.joined.tournament {
                    "Waiting for the tournament to open…"
                } else {
                    "Waiting for the game to open…"
                });
            }
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading seats…");
            });
        }
        ui.weak("Seat confirmed by XMage").on_hover_text(format!(
            "JOINED_TABLE #{}\n{}",
            waiting.joined.message_id, waiting.joined.table,
        ));
        ui.add_space(10.0);
        let can_leave = waiting
            .details
            .as_ref()
            .is_none_or(|details| details.table.is_waiting());
        let can_start = waiting
            .details
            .as_ref()
            .is_some_and(|details| details.table.state == "READY TO START");
        let request = ui
            .horizontal(|ui| {
                if waiting.owner
                    && ui
                        .add_enabled(
                            !self.busy && can_start,
                            egui::Button::new(if waiting.joined.tournament {
                                "Start tournament"
                            } else {
                                "Start match"
                            }),
                        )
                        .clicked()
                {
                    Some(Request::StartMatch(table_id))
                } else if ui
                    .add_enabled(!self.busy && can_leave, egui::Button::new("Leave table"))
                    .clicked()
                {
                    Some(Request::Leave(table_id))
                } else {
                    None
                }
            })
            .inner;
        let chat = if waiting.chat.ready {
            ui.separator();
            ui.strong("Waiting room chat");
            let server = self.server.trim().to_owned();
            let message = waiting.chat.show(
                ui,
                "waiting-chat",
                "Message to this table",
                self.busy || request.is_some() || swap.is_some() || reopen.is_some(),
                false,
                (store, images, &self.guest),
            );
            match message.map(|text| (self.ignore.command(&server, &text), text)) {
                Some((Some(reply), _)) => {
                    self.ignore_changed = true;
                    waiting.chat.reply(reply);
                    None
                }
                Some((None, text)) => Some(Request::TableChat(table_id, text)),
                None => None,
            }
        } else {
            None
        };
        if let Some(request) = request.or(swap).or(reopen).or(chat) {
            self.run_action(request);
        }
    }

    pub fn show_dialog(&mut self, context: &egui::Context, store: &Store) {
        if let Some(LeaveMatch::Game(game)) = self.leave_match.take() {
            let watching = self
                .games
                .iter()
                .any(|panel| panel.game() == game && panel.watching());
            let dialog = crate::theme::modal(context, egui::Id::new("leave-live-match"), |ui| {
                crate::theme::dialog_heading(
                    ui,
                    if watching {
                        "Stop watching?"
                    } else {
                        "Leave this match?"
                    },
                );
                if !watching {
                    ui.label("XMage can record leaving an active match as a loss.");
                }
                ui.horizontal(|ui| {
                    (
                        ui.button("Cancel").clicked(),
                        ui.button(if watching {
                            "Stop watching"
                        } else {
                            "Leave match"
                        })
                        .clicked(),
                    )
                })
                .inner
            });
            if dialog.inner.1 {
                self.run_action(Request::QuitMatch(game));
            } else if !dialog.inner.0 && !dialog.should_close() {
                self.leave_match = Some(LeaveMatch::Game(game));
            }
            return;
        }
        let (Some(mut dialog), Some(snapshot)) = (self.dialog.take(), &self.snapshot) else {
            return;
        };
        let mut form_notice = self.form_notice.take();
        // The form scrolls in what the heading, the notices and the buttons around it leave of
        // the dialog's room, as measured the last pass: with a guess at them the dialog came
        // out taller than the window and scrolled too, its buttons below the fold (seen on
        // archvillain, 2026-12-15, with the match options open).
        let around_id = egui::Id::new("match-form-around");
        let around: f32 = context
            .data(|data| data.get_temp(around_id))
            .unwrap_or(160.0);
        let form_room = (crate::theme::dialog_room(context) - around).max(160.0);
        let mut form_height = None;
        let modal = crate::theme::modal(context, egui::Id::new("match-form"), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 510.0));
            // Each form's submit and, while it is turned off, why.
            let (why_not, submit_label): (Option<&str>, &str) = match &mut dialog {
                Dialog::Create {
                    options,
                    decks,
                    computers,
                } => {
                    ui.horizontal(|ui| {
                        ui.heading("Create match");
                        // The stock dialog's settings menu: two saved configurations, the
                        // last match, and the defaults.
                        crate::theme::menu_button(ui, "Settings", |ui| {
                            for (index, key) in MATCH_CONFIGS.iter().enumerate() {
                                if ui.button(format!("Save to config {}", index + 1)).clicked() {
                                    let draft = match_draft(options, computers, decks);
                                    form_notice.set(match store.save_setting(key, &draft) {
                                        Ok(()) => (format!("Saved to config {}.", index + 1), false),
                                        Err(error) => (format!("{error:#}"), true),
                                    });
                                    ui.close();
                                }
                            }
                            ui.separator();
                            let sources = [("Load from last time", MATCH_DRAFT)]
                                .into_iter()
                                .chain([
                                    ("Load from config 1", MATCH_CONFIGS[0]),
                                    ("Load from config 2", MATCH_CONFIGS[1]),
                                ]);
                            for (label, key) in sources {
                                let saved = store.setting::<MatchDraft>(key).ok().flatten();
                                if ui
                                    .add_enabled(saved.is_some(), egui::Button::new(label))
                                    .clicked()
                                {
                                    match saved.and_then(|draft| match_form(&draft, snapshot, decks)) {
                                        Some((loaded, seats)) => {
                                            *options = loaded;
                                            *computers = seats;
                                        }
                                        None => {
                                            form_notice.set((
                                                "This server doesn't offer that saved match's mode or format.".into(),
                                                true,
                                            ));
                                        }
                                    }
                                    ui.close();
                                }
                            }
                            if ui.button("Load default settings").clicked()
                                && let Some(mode) = stock_mode(snapshot)
                            {
                                let format = stock_format(snapshot);
                                *options = default_match(mode, format);
                                computers.clear();
                                ui.close();
                            }
                        });
                    });
                    form_notice_strip(ui, &mut form_notice);
                    let form = crate::theme::dialog_scroll_area(ui, "match-form-fields")
                        .max_height(form_room)
                        // An area offers its content only last frame's height.
                        .min_scrolled_height(form_room)
                        .show_scroll(ui, |ui| {
                            create_fields(ui, snapshot, options, &decks.decks);
                            ui.label("Saved deck");
                            decks.show_for_format(ui, store, &options.deck_format);
                            computer_fields(ui, snapshot, options.seats, decks, computers);
                        });
                    form_height = Some(form.inner_rect.height().min(form.content_size.y));
                    (
                        if options.name.trim().is_empty() {
                            Some("Give the table a name.")
                        } else if decks.decks.is_empty() {
                            Some("Save a deck for this format in Decks first.")
                        } else {
                            None
                        },
                        "Create and join",
                    )
                }
                Dialog::CreateTournament {
                    options,
                    decks,
                    sets,
                    set_search,
                    imports,
                } => {
                    ui.horizontal(|ui| {
                        ui.heading("Create tournament");
                        // The stock dialog's settings menu, as on the match form.
                        crate::theme::menu_button(ui, "Settings", |ui| {
                            for (index, key) in TOURNAMENT_CONFIGS.iter().enumerate() {
                                if ui.button(format!("Save to config {}", index + 1)).clicked() {
                                    let draft = TournamentDraft::new(options);
                                    form_notice.set(match store.save_setting(key, &draft) {
                                        Ok(()) => (format!("Saved to config {}.", index + 1), false),
                                        Err(error) => (format!("{error:#}"), true),
                                    });
                                    ui.close();
                                }
                            }
                            ui.separator();
                            let sources = [
                                ("Load from last time", TOURNAMENT_DRAFT),
                                ("Load from config 1", TOURNAMENT_CONFIGS[0]),
                                ("Load from config 2", TOURNAMENT_CONFIGS[1]),
                            ];
                            for (label, key) in sources {
                                let saved =
                                    store.setting::<TournamentDraft>(key).ok().flatten();
                                if ui
                                    .add_enabled(saved.is_some(), egui::Button::new(label))
                                    .clicked()
                                {
                                    let loaded = default_tournament(snapshot).and_then(|defaults| {
                                        saved.and_then(|draft| draft.apply(snapshot, defaults))
                                    });
                                    match loaded {
                                        Some(loaded) => **options = loaded,
                                        None => {
                                            form_notice.set((
                                                "This server doesn't offer that saved tournament's type.".into(),
                                                true,
                                            ));
                                        }
                                    }
                                    ui.close();
                                }
                            }
                            if ui.button("Load default settings").clicked()
                                && let Some(defaults) = default_tournament(snapshot)
                            {
                                **options = defaults;
                                ui.close();
                            }
                        });
                    });
                    form_notice_strip(ui, &mut form_notice);
                    let form = crate::theme::dialog_scroll_area(ui, "tournament-form-fields")
                        .max_height(form_room)
                        // An area offers its content only last frame's height.
                        .min_scrolled_height(form_room)
                        .show_scroll(ui, |ui| {
                            tournament_fields(
                                ui, snapshot, options, decks, sets, set_search, imports, store,
                            );
                        });
                    form_height = Some(form.inner_rect.height().min(form.content_size.y));
                    let limited_ready = if options.imports_cube() {
                        options.cube_deck.is_some()
                    } else if options.mode.cube {
                        !options.cube.is_empty()
                    } else if options.mode.jumpstart {
                        !options.mode.imports_jumpstart() || options.jumpstart_packs.is_some()
                    } else if options.mode.pool.is_some() {
                        !options.pool.is_empty()
                    } else {
                        options.packs.len() == options.mode.boosters
                            && options.packs.iter().all(|code| !code.trim().is_empty())
                    };
                    (
                        if options.name.trim().is_empty() {
                            Some("Give the tournament a name.")
                        } else if options.mode.limited && !limited_ready {
                            Some(if options.imports_cube() {
                                "Choose the cube's card list first."
                            } else if options.mode.cube {
                                "Choose a cube."
                            } else if options.mode.jumpstart {
                                "Choose the Jumpstart packs file first."
                            } else if options.mode.pool.is_some() {
                                "At least one set must be selected"
                            } else {
                                "Choose a set for every pack."
                            })
                        } else if !options.mode.limited && decks.decks.is_empty() {
                            Some("Save a deck for this format in Decks first.")
                        } else {
                            None
                        },
                        "Create and join",
                    )
                }
                Dialog::Join {
                    table,
                    password,
                    decks,
                } => {
                    crate::theme::dialog_heading(ui, format!("Join {}", table.display_name()));
                    ui.weak(format!("{} · {}", table.game_mode, table.deck_format));
                    ui.add_space(6.0);
                    let supplies_pool = table.tournament && table.limited;
                    if supplies_pool {
                        ui.label(
                            "XMage supplies the cards. Build your deck after the event starts.",
                        );
                    } else {
                        ui.label("Saved deck");
                        decks.show_for_format(ui, store, &table.deck_format);
                    }
                    if table.passworded {
                        password_field(ui, "Table password", password);
                    }
                    (
                        if !supplies_pool && decks.decks.is_empty() {
                            Some("Save a deck for this format in Decks first.")
                        } else if table.passworded && password.is_empty() {
                            Some("Type the table's password.")
                        } else {
                            None
                        },
                        if table.tournament {
                            "Join tournament"
                        } else {
                            "Join with deck"
                        },
                    )
                }
            };
            // The lobby's notice, such as why the server turned the table down, in a strip
            // of its own that keeps its space, so the buttons under it never move.
            ui.add_space(6.0);
            Self::notice_strip(&mut self.notice, ui, true, "dialog-notice");
            ui.add_space(4.0);
            let answer = ui.horizontal(|ui| {
                (
                    ui.add_enabled(why_not.is_none(), egui::Button::new(submit_label))
                        .on_disabled_hover_text(why_not.unwrap_or_default())
                        .clicked(),
                    ui.button("Cancel").clicked(),
                )
            });
            if let Some(form) = form_height {
                let now = ui.min_rect().height() - form;
                if (now - around).abs() > 0.5 {
                    context.data_mut(|data| data.insert_temp(around_id, now));
                    crate::theme::redo_pass(context, "the form's room in its dialog");
                }
            }
            answer.inner
        });
        if modal.inner.1 || modal.should_close() {
            self.notice.clear();
            return;
        }
        if modal.inner.0 {
            let banned = self.banned();
            let request = match &dialog {
                Dialog::Create {
                    options,
                    decks,
                    computers,
                } => {
                    // Remember the form for the next match; a failed save only loses that.
                    let draft = match_draft(options, computers, decks);
                    if let Err(error) = store.save_setting(MATCH_DRAFT, &draft) {
                        eprintln!("Could not save the match form: {error:#}");
                    }
                    create_request(options, computers, decks, store, banned)
                }
                Dialog::CreateTournament { options, decks, .. } => (|| {
                    // Remember the form for the next tournament; a failed save only loses that.
                    if let Err(error) =
                        store.save_setting(TOURNAMENT_DRAFT, &TournamentDraft::new(options))
                    {
                        eprintln!("Could not save the tournament form: {error:#}");
                    }
                    let mut options = options.clone();
                    table_extras(&mut options.match_rules.rules, store, banned)?;
                    let deck = if options.mode.limited {
                        options.match_rules.game_mode = "Two Player Duel".into();
                        options.match_rules.deck_format = "Limited".into();
                        if let Some(packs) = options.pool_packs() {
                            options.packs = packs;
                        }
                        for code in &mut options.packs {
                            *code = code.trim().to_ascii_uppercase();
                        }
                        None
                    } else {
                        options.packs.clear();
                        Some(decks.load(store)?)
                    };
                    Ok(Request::CreateTournament(options, deck))
                })(),
                Dialog::Join {
                    table,
                    password,
                    decks,
                } => {
                    if table.tournament {
                        let deck = if table.limited {
                            Ok(None)
                        } else {
                            decks.load(store).map(Some)
                        };
                        deck.map(|deck| Request::JoinTournament {
                            table: table.id,
                            password: password.clone(),
                            deck,
                        })
                    } else {
                        decks.load(store).map(|deck| Request::Join {
                            table: table.id,
                            password: password.clone(),
                            deck,
                        })
                    }
                }
            };
            let sent = request.and_then(|request| self.request(request));
            match sent {
                Ok(()) => {
                    self.notice.clear();
                    self.busy = true;
                    self.submitted = Some(dialog);
                }
                Err(error) => {
                    self.report(error);
                    self.dialog = Some(dialog);
                }
            }
        } else {
            self.form_notice = form_notice;
            self.dialog = Some(dialog);
        }
    }
}

/// MTG Arena's Play: your last match's settings, or the defaults, with every other seat a
/// computer, started as soon as the table is ready.
fn quick_match(
    snapshot: &LobbySnapshot,
    store: &Store,
    deck: Option<&str>,
    banned: Vec<String>,
) -> Result<Request> {
    let mut decks = DeckPicker::new(store)?;
    anyhow::ensure!(!decks.decks.is_empty(), "save a deck first, in Decks");
    // The deck chosen beside the button, else the deck open in Decks while it's saved (not
    // the last table's, which `DeckPicker::new` starts at). Never another deck than the one meant.
    let wanted = deck.context(
        "the deck open in Decks isn't saved: save it, or choose a deck beside Play vs computer",
    )?;
    decks.selected = decks
        .decks
        .iter()
        .position(|saved| saved.id == wanted)
        .context(
            "the deck chosen to play is no longer saved: choose another beside Play vs computer",
        )?;
    let first = stock_mode(snapshot).context("the server offers no game modes")?;
    let format = stock_format(snapshot);
    let (mut options, mut computers) = store
        .setting::<MatchDraft>(MATCH_DRAFT)
        .ok()
        .flatten()
        .and_then(|draft| match_form(&draft, snapshot, &decks))
        .unwrap_or_else(|| (default_match(first, format), Vec::new()));
    let mode = snapshot
        .game_modes
        .iter()
        .find(|mode| mode.name == options.game_mode)
        .unwrap_or(first);
    let kind = computers
        .first()
        .map(|computer| computer.kind)
        .or_else(|| snapshot.computer_kinds.first().copied())
        .context("the server offers no computer players")?;
    // Every seat but yours is a computer, so the table is ready at once.
    let seats = options.seats.clamp(mode.min_seats, mode.max_seats).max(2);
    options.seats = seats;
    computers.truncate(seats as usize - 1);
    while computers.len() < seats as usize - 1 {
        computers.push(ComputerDraft {
            kind,
            skill: 2,
            deck_index: decks.selected,
        });
    }
    if options.name.trim().is_empty() {
        options.name = "Quick match".into();
    }
    create_request(&options, &computers, &decks, store, banned)
}

/// What the stock dialogs add to a new table's rules: your ignore list as the table's banned
/// users, and the main cards of the emblem decks.
fn table_extras(rules: &mut MatchRules, store: &Store, banned: Vec<String>) -> Result<()> {
    rules.banned = banned;
    let saved = store.decks()?;
    for (name, cards) in rules.emblem_decks.iter().zip(rules.emblem_cards.iter_mut()) {
        cards.clear();
        if name.is_empty() {
            continue;
        }
        let summary = saved
            .iter()
            .find(|deck| deck.name == *name)
            .with_context(|| format!("the emblem deck \"{name}\" isn't among your saved decks"))?;
        let (deck, _) = store.load_deck(&summary.id)?;
        cards.clone_from(&deck.section(Zone::Main).entries);
    }
    Ok(())
}

/// The request that creates a match with its computer seats and your deck.
fn create_request(
    options: &MatchOptions,
    computers: &[ComputerDraft],
    decks: &DeckPicker,
    store: &Store,
    banned: Vec<String>,
) -> Result<Request> {
    let mut options = options.clone();
    table_extras(&mut options.rules, store, banned)?;
    options.computers = computers
        .iter()
        .map(|computer| {
            Ok(ComputerSeat {
                kind: computer.kind,
                skill: computer.skill,
                deck: decks.load_index(store, computer.deck_index)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Request::Create(options, decks.load(store)?))
}

/// Clears the emblem decks named `name` anywhere in a remembered form; whether any was.
fn forget_emblem(saved: &mut serde_json::Value, name: &str) -> bool {
    match saved {
        serde_json::Value::Object(fields) => {
            let mut changed = false;
            for (key, value) in fields.iter_mut() {
                if key == "emblem_decks"
                    && let serde_json::Value::Array(emblems) = value
                {
                    for emblem in emblems
                        .iter_mut()
                        .filter(|emblem| emblem.as_str() == Some(name))
                    {
                        *emblem = serde_json::Value::String(String::new());
                        changed = true;
                    }
                } else {
                    changed |= forget_emblem(value, name);
                }
            }
            changed
        }
        serde_json::Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| forget_emblem(item, name) | changed),
        _ => false,
    }
}

/// The deck Play vs computer plays, as MTG Arena's Play screen chooses one: its list reads
/// the decks folder each time it opens.
fn play_deck_choice(
    ui: &mut egui::Ui,
    store: &Store,
    play_deck: &mut Option<String>,
    play_decks: &mut Vec<DeckSummary>,
    notice: &mut Held<(String, bool)>,
) {
    let chosen = play_deck
        .as_ref()
        .and_then(|id| play_decks.iter().find(|deck| &deck.id == id))
        .map_or("Select deck", |deck| deck.name.as_str())
        .to_owned();
    let mut picked = None;
    // Whether its list was open before this pass, so it reads the decks folder
    // as it opens, however it was closed. (ComboBox keeps its salt as an Id.)
    let combo = ui.make_persistent_id(egui::Id::new("play-deck"));
    let was_open = crate::combo_box::ComboBox::is_open(ui.ctx(), combo);
    crate::combo_box::ComboBox::from_id_salt("play-deck")
        .selected_text(chosen)
        .width(170.0)
        .show_ui(ui, |ui| {
            // The decks folder is read each time the list opens, not on every frame
            // it shows.
            if !was_open && let Ok(decks) = store.decks() {
                *play_decks = decks;
            }
            if ui
                .selectable_label(play_deck.is_none(), "Deck open in Decks")
                .clicked()
            {
                picked = Some(None);
            }
            for deck in play_decks.iter() {
                let selected = play_deck.as_deref() == Some(deck.id.as_str());
                if ui.selectable_label(selected, &deck.name).clicked() {
                    picked = Some(Some(deck.id.clone()));
                }
            }
        })
        .response
        .on_hover_text(
            "The deck Play vs computer plays; with none selected, the deck open \
             in Decks. Create match and Create tournament choose theirs in their \
             own forms.",
        );
    if let Some(deck) = picked {
        *play_deck = deck;
        if let Err(error) = store.save_setting(PLAY_DECK, &play_deck) {
            notice.set((format!("{error:#}"), true));
        }
    }
}

/// The stock match dialog's two saved configurations.
const MATCH_CONFIGS: [&str; 2] = ["match-config-1", "match-config-2"];
/// The stock tournament dialog's two saved configurations.
const TOURNAMENT_CONFIGS: [&str; 2] = ["tournament-config-1", "tournament-config-2"];

/// The form's settings to save: the options, and the computer seats by kind, skill and deck.
fn match_draft(
    options: &MatchOptions,
    computers: &[ComputerDraft],
    decks: &DeckPicker,
) -> MatchDraft {
    MatchDraft::new(
        options,
        computers
            .iter()
            .map(|computer| {
                (
                    computer.kind.protocol_name().to_owned(),
                    computer.skill,
                    decks
                        .decks
                        .get(computer.deck_index)
                        .map(|deck| deck.name.clone())
                        .unwrap_or_default(),
                )
            })
            .collect(),
    )
}

/// The form from saved settings, while the server still offers their mode and format.
fn match_form(
    draft: &MatchDraft,
    snapshot: &LobbySnapshot,
    decks: &DeckPicker,
) -> Option<(MatchOptions, Vec<ComputerDraft>)> {
    let options = draft.options(snapshot)?;
    let computers = draft
        .computers
        .iter()
        .filter_map(|(kind, skill, deck)| {
            Some(ComputerDraft {
                kind: snapshot
                    .computer_kinds
                    .iter()
                    .copied()
                    .find(|known| known.protocol_name() == kind)?,
                skill: *skill,
                deck_index: decks
                    .decks
                    .iter()
                    .position(|saved| saved.name == *deck)
                    .unwrap_or(decks.selected),
            })
        })
        .collect();
    Some((options, computers))
}

/// The stock dialog's defaults for a tournament: Booster Draft Elimination of Dominaria, or
/// the first mode the server offers without custom boosters.
/// The stock new table's game type, Two Player Duel, or the first the server offers.
fn stock_mode(snapshot: &LobbySnapshot) -> Option<&crate::lobby::Mode> {
    snapshot
        .game_modes
        .iter()
        .find(|mode| mode.name == "Two Player Duel")
        .or_else(|| snapshot.game_modes.first())
}

/// The stock new table's deck type, Limited, or the first the server offers.
fn stock_format(snapshot: &LobbySnapshot) -> String {
    snapshot
        .deck_formats
        .iter()
        .find(|format| format.as_str() == "Limited")
        .or_else(|| snapshot.deck_formats.first())
        .cloned()
        .unwrap_or_default()
}

/// The stock new tournament dialog's defaults: Sealed Elimination, four players for a draft
/// and two otherwise, the newest set with boosters in every pack, and the server's first deck
/// type for a constructed one.
fn default_tournament(snapshot: &LobbySnapshot) -> Option<TournamentOptions> {
    let mode = snapshot
        .tournament_modes
        .iter()
        .find(|mode| mode.name == "Sealed Elimination")
        .or_else(|| {
            snapshot
                .tournament_modes
                .iter()
                .find(|mode| mode.pool.is_none())
        })
        .cloned()?;
    let deck_format = snapshot.deck_formats.first().cloned().unwrap_or_default();
    let newest = crate::tournament::pool_sets()
        .first()
        .map_or_else(|| "DOM".to_owned(), |(code, _)| code.clone());
    let seats =
        if mode.draft { 4 } else { 2 }.clamp(mode.min_seats, mode.max_seats.max(mode.min_seats));
    Some(TournamentOptions {
        name: "Tournament".into(),
        seats,
        password: String::new(),
        rounds: TournamentOptions::fewest_rounds(seats),
        packs: vec![newest; mode.boosters],
        pool: crate::tournament::pool_sets()
            .into_iter()
            .map(|(code, _)| code)
            .collect(),
        mode,
        cube: snapshot
            .cubes
            .iter()
            .find(|cube| !cube.starts_with(CUSTOM_CUBE))
            .or_else(|| snapshot.cubes.first())
            .cloned()
            .unwrap_or_default(),
        cube_deck: None,
        jumpstart_packs: None,
        computers: Vec::new(),
        construction_minutes: 10,
        timing: DraftTiming::Regular,
        single_game: false,
        match_rules: MatchOptions {
            name: String::new(),
            game_mode: "Two Player Duel".into(),
            deck_format,
            seats: 2,
            password: String::new(),
            attack: Attack::Multiple,
            range: Range::All,
            wins: 2,
            spectators: true,
            rollbacks: true,
            rules: MatchRules::default(),
            computers: Vec::new(),
        },
    })
}

/// The stock dialog's defaults for a mode and format.
fn default_match(mode: &crate::lobby::Mode, format: String) -> MatchOptions {
    MatchOptions {
        name: "Game".into(),
        game_mode: mode.name.clone(),
        deck_format: format,
        seats: mode.min_seats,
        password: String::new(),
        attack: Attack::Multiple,
        range: Range::All,
        wins: 2,
        spectators: true,
        rollbacks: true,
        rules: MatchRules::default(),
        computers: Vec::new(),
    }
}

/// The setting key of the e-mail used for an account, by server.
const ACCOUNT_EMAILS: &str = "account-emails";

fn account_emails(store: &Store) -> std::collections::BTreeMap<String, String> {
    store
        .setting(ACCOUNT_EMAILS)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// A server's host, as stock keeps the e-mail by host.
fn email_key(server: &str) -> String {
    let server = server.trim().to_lowercase();
    match server.rsplit_once(':') {
        // A port after a name, an IPv4 address or a bracketed IPv6 one.
        Some((host, port))
            if port.parse::<u16>().is_ok() && (!host.contains(':') || host.ends_with(']')) =>
        {
            host.to_owned()
        }
        _ => server,
    }
}

/// Asks for a list again once `every` has passed since `at`, quietly: the request goes
/// without making the lobby wait. Gives the time of the last ask.
fn quiet_refresh(
    ui: &egui::Ui,
    at: Option<Instant>,
    every: Duration,
    free: bool,
    ask: impl FnOnce() -> Result<()>,
) -> Option<Instant> {
    let now = Instant::now();
    let due = at.is_none_or(|at| now.duration_since(at) >= every);
    ui.ctx().request_repaint_after(every);
    if due && free && ask().is_ok() {
        Some(now)
    } else {
        at
    }
}

/// The stock players list's columns, to sort it by.
const PLAYER_SORTS: [&str; 10] = [
    "Name",
    "Location",
    "Constructed rating",
    "Limited rating",
    "Matches",
    "MQP",
    "Tourneys",
    "TQP",
    "Games",
    "Ping",
];

/// The stock finished matches' columns, to sort them by.
const HISTORY_SORTS: [&str; 10] = [
    "Server order",
    "Name",
    "Deck type",
    "Players",
    "Game type",
    "Rated",
    "Result",
    "Duration",
    "Start time",
    "End time",
];

/// Finished matches open sorted by End time, newest first, as stock's list does.
const HISTORY_SORT_DEFAULT: (usize, bool) = (9, false);

/// A sort as the stock lists' column headers give it: a column, and either way.
fn sort_choice(ui: &mut egui::Ui, id: &str, columns: &[&str], sort: &mut (usize, bool)) {
    theme::together(ui, |ui| {
        crate::combo_box::ComboBox::from_id_salt(id)
            .selected_text(format!("Sort: {}", columns[sort.0.min(columns.len() - 1)]))
            .show_ui(ui, |ui| {
                for (index, column) in columns.iter().enumerate() {
                    ui.selectable_value(&mut sort.0, index, *column);
                }
            });
        if ui
            .button(if sort.1 { "⏷" } else { "⏶" })
            .on_hover_text("Sort the other way round")
            .clicked()
        {
            sort.1 = !sort.1;
        }
    });
}

fn sort_players(players: &mut [&crate::lobby::RoomPlayer], (column, reversed): (usize, bool)) {
    // "Matches: 12 (…)": the first number.
    let count = |text: &str| -> i64 {
        text.split(|c: char| !c.is_ascii_digit())
            .find(|part| !part.is_empty())
            .and_then(|part| part.parse().ok())
            .unwrap_or(0)
    };
    match column {
        1 => players.sort_by(|a, b| a.flag.cmp(&b.flag)),
        2 => players.sort_by_key(|p| std::cmp::Reverse(p.constructed_rating)),
        3 => players.sort_by_key(|p| std::cmp::Reverse(p.limited_rating)),
        4 => players.sort_by_key(|p| std::cmp::Reverse(count(&p.match_history))),
        5 => players.sort_by_key(|p| p.match_quit_ratio),
        6 => players.sort_by_key(|p| std::cmp::Reverse(count(&p.tournament_history))),
        7 => players.sort_by_key(|p| p.tournament_quit_ratio),
        8 => players.sort_by(|a, b| a.activity.cmp(&b.activity)),
        9 => players.sort_by_key(|p| count(&p.ping)),
        _ => players.sort_by_key(|p| p.name.to_lowercase()),
    }
    if reversed {
        players.reverse();
    }
}

fn sort_history(matches: &mut [&crate::lobby::FinishedMatch], (column, reversed): (usize, bool)) {
    match column {
        1 => matches.sort_by_key(|m| m.name.to_lowercase()),
        2 => matches.sort_by(|a, b| a.format.cmp(&b.format)),
        3 => matches.sort_by_key(|m| m.players.to_lowercase()),
        4 => matches.sort_by(|a, b| a.mode.cmp(&b.mode)),
        5 => matches.sort_by_key(|m| !m.rated),
        6 => matches.sort_by(|a, b| a.result.cmp(&b.result)),
        7 => matches.sort_by_key(|m| std::cmp::Reverse(m.end.zip(m.start).map(|(e, s)| e - s))),
        8 => matches.sort_by_key(|m| std::cmp::Reverse(m.start)),
        9 => matches.sort_by_key(|m| std::cmp::Reverse(m.end)),
        _ => {}
    }
    if reversed {
        matches.reverse();
    }
}

fn grid_label(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 25.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(egui::Label::new(text).truncate())
        },
    )
    .inner
}

#[allow(clippy::too_many_arguments)]
fn tournament_fields(
    ui: &mut egui::Ui,
    snapshot: &LobbySnapshot,
    options: &mut TournamentOptions,
    decks: &mut DeckPicker,
    sets: &[(String, String)],
    set_search: &mut String,
    imports: &mut TournamentFiles,
    store: &Store,
) {
    ui.label("Tournament name");
    ui.add(
        crate::theme::singleline(ui, &mut options.name)
            .background_color(theme::palette().input)
            .char_limit(80),
    );
    ui.label("Tournament type");
    crate::combo_box::ComboBox::from_id_salt("tournament-type")
        .width(300.0)
        .selected_text(&options.mode.name)
        .show_ui(ui, |ui| {
            for mode in snapshot.tournament_modes.iter() {
                if ui
                    .selectable_label(mode.name == options.mode.name, &mode.name)
                    .clicked()
                {
                    options.mode = mode.clone();
                }
            }
        });
    let seats_before = options.seats;
    options.seats = options
        .seats
        .clamp(options.mode.min_seats, options.mode.max_seats);
    ui.horizontal_wrapped(|ui| {
        theme::together(ui, |ui| {
            ui.label("Seats");
            crate::stepper::number(
                ui,
                &mut options.seats,
                options.mode.min_seats..=options.mode.max_seats,
                |value| value,
            );
            ui.weak(format!(
                "{}–{}",
                options.mode.min_seats, options.mode.max_seats
            ));
        });
        let single = ui
            .checkbox(&mut options.single_game, "Play as single game")
            .on_hover_text(
                "Play one game with all the tournament's players instead of pairings, such as \
                 one game after a draft with four players. Wins required is set to one.",
            );
        // As stock: turning it on, or changing the seats while it is on, sets one win, as
        // more would make a long match of a game with many players.
        if options.single_game && (single.changed() || options.seats != seats_before) {
            options.match_rules.wins = 1;
        }
        // As stock: more than four players raise the Swiss rounds to at least three when the
        // seats change; fewer may still be chosen after.
        if options.seats != seats_before {
            options.rounds = options
                .rounds
                .max(TournamentOptions::fewest_rounds(options.seats));
        }
        if !options.mode.elimination {
            theme::together(ui, |ui| {
                ui.label("Swiss rounds");
                crate::stepper::number(ui, &mut options.rounds, 2..=10, |value| value);
            });
        }
    });
    if options.mode.limited {
        ui.horizontal_wrapped(|ui| {
            theme::together(ui, |ui| {
                ui.label("Deck-building time");
                crate::stepper::number(ui, &mut options.construction_minutes, 6..=30, |value| {
                    value.suffix(" min")
                });
            });
            if options.mode.draft {
                theme::together(ui, |ui| {
                    ui.label("Pick timer");
                    crate::combo_box::ComboBox::from_id_salt("draft-timing")
                        .selected_text(options.timing.label())
                        .show_ui(ui, |ui| {
                            for option in DraftTiming::ALL {
                                ui.selectable_value(&mut options.timing, option, option.label());
                            }
                        });
                });
            }
        });
        if options.mode.cube {
            options.packs.clear();
            ui.label("Cube");
            crate::combo_box::ComboBox::from_id_salt("tournament-cube")
                .selected_text(&options.cube)
                .width(300.0)
                .show_ui(ui, |ui| {
                    for cube in &snapshot.cubes {
                        ui.selectable_value(&mut options.cube, cube.clone(), cube);
                    }
                });
            if options.imports_cube() {
                ui.label("Cube deck (.dck)");
                imports.cube.show(
                    ui,
                    "Choose the cube's deck",
                    DECK_FILES,
                    &mut options.cube_deck,
                    |path| {
                        let deck = Deck::read_dck(path)?;
                        validate_cube_deck(&deck)?;
                        let status = format!(
                            "{} · {} main-deck cards",
                            deck.name,
                            deck.section(Zone::Main).total()
                        );
                        Ok((deck, status))
                    },
                );
            }
        } else if options.mode.jumpstart {
            options.packs.clear();
            if options.mode.imports_jumpstart() {
                ui.label("Jumpstart packs (.txt)");
                imports.jumpstart.show(
                    ui,
                    "Choose the Jumpstart packs",
                    TEXT_FILES,
                    &mut options.jumpstart_packs,
                    |path| {
                        let packs = JumpstartPacks::read(path)?;
                        let status = format!(
                            "{} loaded",
                            crate::theme::counted(packs.count as u64, "pack", "packs")
                        );
                        Ok((packs, status))
                    },
                );
                ui.weak("Use one card entry per line, such as 20 DOM 250 Plains. Separate packs with a blank line.");
            } else {
                ui.weak("The server combines two built-in Jumpstart packs for each player.");
            }
        } else if let Some(pool) = options.mode.pool {
            pool_fields(ui, options, pool, set_search);
        } else {
            options.packs.resize(options.mode.boosters, "DOM".into());
            if !sets.is_empty() {
                ui.add(
                    crate::theme::singleline(ui, set_search)
                        .hint_text("Find a set to fill all packs"),
                );
                let query = set_search.trim().to_lowercase();
                if !query.is_empty() {
                    crate::theme::dialog_scroll_area(ui, "booster-set-results")
                        .max_height(120.0)
                        .show_scroll(ui, |ui| {
                            for (code, name) in sets
                                .iter()
                                .filter(|(code, name)| {
                                    code.to_lowercase().contains(&query)
                                        || name.to_lowercase().contains(&query)
                                })
                                .take(12)
                            {
                                if ui.button(format!("{name} ({code})")).clicked() {
                                    options.packs.fill(code.clone());
                                    set_search.clear();
                                }
                            }
                        });
                }
            }
            ui.label("Booster set codes");
            ui.horizontal_wrapped(|ui| {
                for (index, pack) in options.packs.iter_mut().enumerate() {
                    // No nested area around the field: egui wraps a row only for a widget.
                    ui.add(
                        crate::theme::singleline(ui, pack)
                            .id_salt(("booster-set", index))
                            .desired_width(46.0)
                            .char_limit(12),
                    )
                    .on_hover_text(format!("Pack {}", index + 1));
                }
            });
        }
    } else {
        ui.label("Game mode");
        crate::combo_box::ComboBox::from_id_salt("tournament-mode")
            .selected_text(&options.match_rules.game_mode)
            .show_ui(ui, |ui| {
                for mode in snapshot
                    .game_modes
                    .iter()
                    .filter(|mode| (mode.min_seats..=mode.max_seats).contains(&2))
                {
                    ui.selectable_value(
                        &mut options.match_rules.game_mode,
                        mode.name.clone(),
                        &mode.name,
                    );
                }
            });
        ui.label("Deck format");
        format_choice(
            ui,
            "tournament-format",
            &mut options.match_rules.deck_format,
            &snapshot.deck_formats,
        );
        ui.label("Saved deck");
        decks.show_for_format(ui, store, &options.match_rules.deck_format);
    }
    tournament_computer_fields(ui, snapshot, options);
    password_field(ui, "Table password (optional)", &mut options.password);
    egui::CollapsingHeader::new(with_custom_count(
        "Pairing options",
        &options.match_rules.rules,
    ))
    .id_salt("pairing-options")
    .show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Wins required").on_hover_text(TIP_WINS);
            crate::stepper::number(ui, &mut options.match_rules.wins, 1..=5, |value| value);
        });
        ui.checkbox(&mut options.match_rules.spectators, "Allow spectators")
            .on_hover_text(TIP_SPECTATORS);
        ui.checkbox(
            &mut options.match_rules.rollbacks,
            "Allow rollbacks by agreement",
        )
        .on_hover_text(TIP_ROLLBACKS);
        match_rule_fields(ui, &mut options.match_rules.rules, false);
        emblem_fields(ui, &mut options.match_rules.rules, &decks.decks);
    });
}

fn tournament_computer_fields(
    ui: &mut egui::Ui,
    snapshot: &LobbySnapshot,
    options: &mut TournamentOptions,
) {
    let kinds = snapshot
        .tournament_computer_kinds(&options.mode)
        .collect::<Vec<_>>();
    let Some(&default) = kinds.first() else {
        options.computers.clear();
        return;
    };
    let maximum = options.seats.saturating_sub(1) as usize;
    options.computers.retain(|seat| kinds.contains(&seat.kind));
    options.computers.truncate(maximum);
    egui::CollapsingHeader::new("Computer seats").show(ui, |ui| {
        let mut count = options.computers.len();
        ui.horizontal(|ui| {
            ui.label("Computer seats");
            crate::stepper::number(ui, &mut count, 0..=maximum, |value| value);
            ui.weak(crate::theme::counted(
                (options.seats as usize - count) as u64,
                "human seat",
                "human seats",
            ));
        });
        options.computers.resize(
            count,
            TournamentComputer {
                kind: default,
                skill: 2,
            },
        );
        if count > 0 && !options.mode.limited {
            ui.weak("Computer players use the saved deck selected above.");
        }
        for (index, seat) in options.computers.iter_mut().enumerate() {
            ui.push_id(("tournament-computer", index), |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::together(ui, |ui| {
                        ui.label(format!("Computer {}", index + 1));
                        crate::combo_box::ComboBox::from_id_salt("kind")
                            .selected_text(seat.kind.label())
                            .show_ui(ui, |ui| {
                                for &kind in &kinds {
                                    ui.selectable_value(&mut seat.kind, kind, kind.label());
                                }
                            });
                    });
                    if seat.kind == ComputerKind::DraftBot {
                        ui.weak("Makes picks and concedes matches");
                    } else {
                        theme::together(ui, |ui| {
                            ui.label("Skill");
                            crate::stepper::number(ui, &mut seat.skill, 1..=10, |value| value);
                        });
                    }
                });
            });
        }
    });
}

fn create_fields(
    ui: &mut egui::Ui,
    snapshot: &LobbySnapshot,
    options: &mut MatchOptions,
    saved: &[DeckSummary],
) {
    ui.label("Table name");
    ui.add(
        crate::theme::singleline(ui, &mut options.name)
            .background_color(theme::palette().input)
            .char_limit(80)
            .desired_width(330.0),
    );
    ui.label("Game mode");
    crate::combo_box::ComboBox::from_id_salt("match-mode")
        .selected_text(&options.game_mode)
        .width(300.0)
        .show_ui(ui, |ui| {
            for mode in &snapshot.game_modes {
                ui.selectable_value(&mut options.game_mode, mode.name.clone(), &mode.name);
            }
        });
    ui.label("Deck format");
    format_choice(
        ui,
        "match-format",
        &mut options.deck_format,
        &snapshot.deck_formats,
    );
    if let Some(mode) = snapshot
        .game_modes
        .iter()
        .find(|mode| mode.name == options.game_mode)
    {
        // As stock's game type change: the count kept while the type allows it, else the
        // type's least (`NewTableDialog.setGameOptions`).
        if !(mode.min_seats..=mode.max_seats).contains(&options.seats) {
            options.seats = mode.min_seats;
        }
        ui.horizontal(|ui| {
            ui.label("Seats");
            if mode.min_seats == mode.max_seats {
                ui.strong(mode.min_seats.to_string());
            } else {
                crate::stepper::number(
                    ui,
                    &mut options.seats,
                    mode.min_seats..=mode.max_seats,
                    |value| value,
                );
                ui.weak(format!("{}–{}", mode.min_seats, mode.max_seats));
            }
        });
        if mode.use_attack {
            ui.horizontal(|ui| {
                ui.label("Attack").on_hover_text(TIP_ATTACK);
                crate::combo_box::ComboBox::from_id_salt("match-attack")
                    .selected_text(options.attack.label())
                    .show_ui(ui, |ui| {
                        for attack in Attack::ALL {
                            ui.selectable_value(&mut options.attack, attack, attack.label());
                        }
                    });
            });
        } else {
            options.attack = Attack::Multiple;
        }
        if mode.use_range {
            ui.horizontal(|ui| {
                ui.label("Range of influence").on_hover_text(TIP_RANGE);
                crate::combo_box::ComboBox::from_id_salt("match-range")
                    .selected_text(options.range.label())
                    .show_ui(ui, |ui| {
                        for range in Range::ALL {
                            ui.selectable_value(&mut options.range, range, range.label());
                        }
                    });
            });
        } else {
            options.range = Range::All;
        }
    }
    password_field(ui, "Table password (optional)", &mut options.password);
    egui::CollapsingHeader::new(with_custom_count("Match options", &options.rules))
        .id_salt("match-options")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Wins required").on_hover_text(TIP_WINS);
                crate::stepper::number(ui, &mut options.wins, 1..=5, |value| value);
            });
            ui.checkbox(&mut options.spectators, "Allow spectators")
                .on_hover_text(TIP_SPECTATORS);
            ui.checkbox(&mut options.rollbacks, "Allow rollbacks by agreement")
                .on_hover_text(TIP_ROLLBACKS);
            match_rule_fields(
                ui,
                &mut options.rules,
                options.game_mode.contains("Commander"),
            );
            emblem_fields(ui, &mut options.rules, saved);
        });
}

/// The stock custom options' "Emblem Cards (Experimental)": saved decks whose main cards XMage
/// gives every player, and the starting player, as emblems in the command zone.
fn emblem_fields(ui: &mut egui::Ui, rules: &mut MatchRules, saved: &[DeckSummary]) {
    // Ticked while you choose, and whenever a deck is chosen.
    let open_id = ui.make_persistent_id("emblem-cards-open");
    let mut open = ui.data_mut(|data| data.get_temp::<bool>(open_id).unwrap_or(false))
        || rules.emblem_decks.iter().any(|deck| !deck.is_empty());
    if ui
        .checkbox(&mut open, "Emblem cards (experimental)")
        .on_hover_text(
            "Give players emblems with the abilities of cards, as the stock client's custom \
             options do. Some abilities may not work from the command zone.",
        )
        .changed()
        && !open
    {
        rules.emblem_decks = Default::default();
    }
    ui.data_mut(|data| data.insert_temp(open_id, open));
    if !open {
        return;
    }
    egui::Grid::new("emblem-decks")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for (index, label) in ["Every player", "The starting player"]
                .into_iter()
                .enumerate()
            {
                ui.label(label);
                let chosen = &mut rules.emblem_decks[index];
                crate::combo_box::ComboBox::from_id_salt(("emblem-deck", index))
                    .selected_text(if chosen.is_empty() {
                        "No emblems"
                    } else {
                        chosen.as_str()
                    })
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(chosen, String::new(), "No emblems");
                        for deck in saved {
                            ui.selectable_value(chosen, deck.name.clone(), &deck.name);
                        }
                    });
                ui.end_row();
            }
        });
    ui.label(
        RichText::new("The deck's main cards become emblems; its sideboard isn't used.")
            .small()
            .color(theme::palette().muted),
    );
}

fn computer_fields(
    ui: &mut egui::Ui,
    snapshot: &LobbySnapshot,
    seats: u32,
    decks: &DeckPicker,
    computers: &mut Vec<ComputerDraft>,
) {
    let Some(default) = snapshot.computer_kinds.first().copied() else {
        return;
    };
    let maximum = seats.saturating_sub(1) as usize;
    computers.truncate(maximum);
    egui::CollapsingHeader::new("Computer opponents").show(ui, |ui| {
        let mut count = computers.len();
        ui.horizontal(|ui| {
            ui.label("Computer seats");
            crate::stepper::number(ui, &mut count, 0..=maximum, |value| value);
        });
        computers.resize(
            count,
            ComputerDraft {
                kind: default,
                skill: 2,
                deck_index: decks.selected,
            },
        );
        for (index, computer) in computers.iter_mut().enumerate() {
            ui.push_id(("computer-seat", index), |ui| {
                ui.strong(format!("Computer {}", index + 1));
                ui.horizontal_wrapped(|ui| {
                    crate::combo_box::ComboBox::from_id_salt("kind")
                        .selected_text(computer.kind.label())
                        .show_ui(ui, |ui| {
                            for kind in &snapshot.computer_kinds {
                                ui.selectable_value(&mut computer.kind, *kind, kind.label());
                            }
                        });
                    theme::together(ui, |ui| {
                        ui.label("Skill");
                        crate::stepper::number(ui, &mut computer.skill, 1..=10, |value| value);
                    });
                });
                deck_choice(ui, &decks.decks, &mut computer.deck_index);
            });
        }
    });
}

/// The stock new table dialog's tooltips on its match options.
const TIP_TIME_LIMIT: &str = "The active time a player may use to finish the match. If their \
     time runs out, the player loses the current game.";
const TIP_BUFFER: &str = "The extra time a player gets whenever the timer starts before their \
     normal time limit starts going down.";
const TIP_ROLLBACKS: &str =
    "Allow to rollback to the start of previous turns if all players agree.";
const TIP_SPECTATORS: &str = "Allow spectators to view your game.";
const TIP_SKILL: &str = "This option can be used to make it easier to find matches with \
     opponents of the appropriate skill level.";
const TIP_WINS: &str = "How many games a player has to win to win the match.";
const TIP_MINIMUM_RATING: &str = "Players with rating less than this value can't join this table.";
const TIP_RATED: &str = "Indicates if match will be rated.";
const TIP_RANGE: &str = "An option for multiplayer games. A player's range of influence is the \
     maximum distance from that player, measured in player seats, that the player can affect. \
     Players within that many seats of the player are within that player's range of influence. \
     Objects controlled by players within a player's range of influence are also within that \
     player's range of influence. Range of influence covers spells, abilities, effects, damage \
     dealing, attacking, making choices, and winning the game.";
const TIP_ATTACK: &str = "An option for multiplayer games that defines which opponents can be \
     attacked from a player.";

fn match_rule_fields(ui: &mut egui::Ui, rules: &mut MatchRules, commander: bool) {
    let clock_label = |value| {
        if value == 0 {
            "None".to_owned()
        } else {
            format!("{value} min")
        }
    };
    let buffer_label = |value| {
        if value == 0 {
            "None".to_owned()
        } else {
            format!("{value} s")
        }
    };
    // Settings saved before the stock ranges were kept come back inside them.
    // (A match is also sent inside them, the section opened or not.)
    (rules.free_mulligans, rules.start_life, rules.start_hand) = rules.in_stock_ranges();
    egui::Grid::new("match-rule-options").show(ui, |ui| {
        ui.label("Clock per player").on_hover_text(TIP_TIME_LIMIT);
        crate::combo_box::ComboBox::from_id_salt("clock")
            .selected_text(clock_label(rules.clock_minutes))
            .show_ui(ui, |ui| {
                for (value, _) in CLOCK_MINUTES {
                    ui.selectable_value(&mut rules.clock_minutes, value, clock_label(value));
                }
            });
        ui.end_row();
        ui.label("Priority buffer").on_hover_text(TIP_BUFFER);
        crate::combo_box::ComboBox::from_id_salt("clock-buffer")
            .selected_text(buffer_label(rules.buffer_seconds))
            .show_ui(ui, |ui| {
                for (value, _) in CLOCK_BUFFER {
                    ui.selectable_value(&mut rules.buffer_seconds, value, buffer_label(value));
                }
            });
        ui.end_row();
        for (label, selection, choices, tip) in [
            (
                "Skill level",
                &mut rules.skill,
                SKILL_LEVELS.as_slice(),
                TIP_SKILL,
            ),
            (
                "Mulligan",
                &mut rules.mulligan,
                MULLIGANS.as_slice(),
                "The type of mulligan for the games.",
            ),
        ] {
            let label_response = ui.label(label);
            if !tip.is_empty() {
                label_response.on_hover_text(tip);
            }
            crate::combo_box::ComboBox::from_id_salt(label)
                .selected_text(*selection)
                .show_ui(ui, |ui| {
                    for (value, _) in choices {
                        ui.selectable_value(selection, *value, *value);
                    }
                });
            ui.end_row();
        }
        for (label, value, range, tip) in [
            (
                "Free mulligans",
                &mut rules.free_mulligans,
                0..=5,
                "How many mulligans each player takes without a card fewer, 0 to 5 as in the \
                 stock client.",
            ),
            (
                "Maximum quit ratio (%)",
                &mut rules.maximum_quit_ratio,
                0..=100,
                "",
            ),
            (
                "Minimum rating",
                &mut rules.minimum_rating,
                0..=3000,
                TIP_MINIMUM_RATING,
            ),
        ] {
            let label_response = ui.label(label);
            if !tip.is_empty() {
                label_response.on_hover_text(tip);
            }
            crate::stepper::number(ui, value, range, |value| value);
            ui.end_row();
        }
        if commander {
            ui.label("Maximum Commander power");
            crate::stepper::number(ui, &mut rules.commander_power, 0..=100, |value| value);
            ui.end_row();
        }
    });
    if !commander {
        rules.commander_power = 0;
    }
    // Stock's ranges: life 1 to 100, a hand of 0 to 20.
    for (label, selection, default, range, tip) in [
        (
            "Custom starting life",
            &mut rules.start_life,
            20,
            1..=100,
            "Check to use a specific starting life total",
        ),
        (
            "Custom starting hand",
            &mut rules.start_hand,
            7,
            0..=20,
            "Check to use a specific starting hand size",
        ),
    ] {
        ui.horizontal(|ui| {
            let mut enabled = selection.is_some();
            if ui
                .checkbox(&mut enabled, label)
                .on_hover_text(tip)
                .changed()
            {
                *selection = enabled.then_some(default);
            }
            if let Some(value) = selection {
                crate::stepper::number(ui, value, range, |value| value);
            }
        });
    }
    ui.checkbox(&mut rules.rated, "Rated match")
        .on_hover_text(TIP_RATED);
    ui.checkbox(&mut rules.planechase, "Planechase")
        .on_hover_text("Use the PlaneChase variant for your game.");
    ui.label(
        RichText::new(
            "Shared planar deck of all implemented planes.\n\
             Uses a 9-sided planar die with 2 planeswalk sides and 2 chaos sides.\n\
             Some ability text may be incorrect.\n\
             Some rules details (such as who controls plane abilities) may be incorrect.",
        )
        .small()
        .color(theme::palette().muted),
    );
}

/// A section's title with stock's count of custom options in use, as its "Custom Options (N)"
/// button: free mulligans, a custom life or hand, a mulligan type, Planechase and emblems.
fn with_custom_count(title: &str, rules: &MatchRules) -> String {
    match custom_count(rules) {
        0 => title.to_owned(),
        count => format!("{title} ({count} custom)"),
    }
}

fn custom_count(rules: &MatchRules) -> usize {
    [
        rules.free_mulligans > 0,
        rules.start_life.is_some(),
        rules.start_hand.is_some(),
        rules.mulligan != MULLIGANS[0].0,
        rules.planechase,
        rules.emblem_decks.iter().any(|deck| !deck.is_empty()),
    ]
    .into_iter()
    .filter(|on| *on)
    .count()
}

/// The stock pool selector of a random booster draft: XMage's sets with boosters, newest first,
/// all chosen at first, each by its code with its name on hover.
fn pool_fields(
    ui: &mut egui::Ui,
    options: &mut TournamentOptions,
    pool: crate::tournament::Pool,
    search: &mut String,
) {
    let all = crate::tournament::pool_sets();
    let mut chosen: std::collections::HashSet<String> = options.pool.iter().cloned().collect();
    // Stock's selector window's title for each kind of draft.
    ui.strong(match pool {
        crate::tournament::Pool::Random => "Random Booster Draft Packs Selector",
        crate::tournament::Pool::RichMan => "Rich Man Booster Draft Packs Selector",
        crate::tournament::Pool::Reshuffled => "Chaos Reshuffled Draft Set Selector",
    });
    ui.label(format!(
        "Sets in the pool: {} of {}",
        chosen.len(),
        all.len()
    ));
    let rule = match pool.most_sets(options.seats) {
        Some(most) if chosen.len() > most => {
            format!(" {most} of them are chosen at random when the tournament is created.")
        }
        _ => String::new(),
    };
    ui.label(
        RichText::new(format!(
            "The selected packs will be randomly distributed to players. Each player may open \
             different packs. Duplicates will be avoided.{rule}"
        ))
        .small()
        .color(theme::palette().muted),
    );
    ui.horizontal(|ui| {
        if ui.button("All").clicked() {
            chosen = all.iter().map(|(code, _)| code.clone()).collect();
        }
        if ui.button("None").clicked() {
            chosen.clear();
        }
        ui.add(
            crate::theme::singleline(ui, search)
                .hint_text("Find a set")
                .desired_width(200.0),
        );
    });
    let query = search.trim().to_lowercase();
    crate::theme::dialog_scroll_area(ui, "pool-sets")
        .max_height(180.0)
        .show_scroll(ui, |ui| {
            // Rows wrap short of the scroll bar, so no set is cut off at the edge.
            ui.set_max_width(ui.available_width() - 14.0);
            ui.horizontal_wrapped(|ui| {
                for (code, name) in all.iter().filter(|(code, name)| {
                    query.is_empty()
                        || code.to_lowercase().contains(&query)
                        || name.to_lowercase().contains(&query)
                }) {
                    let mut on = chosen.contains(code);
                    if ui.checkbox(&mut on, code).on_hover_text(name).changed() {
                        if on {
                            chosen.insert(code.clone());
                        } else {
                            chosen.remove(code);
                        }
                    }
                }
            });
        });
    options.pool = all
        .into_iter()
        .map(|(code, _)| code)
        .filter(|code| chosen.contains(code))
        .collect();
}

fn password_field(ui: &mut egui::Ui, label: &str, password: &mut String) {
    ui.label(label);
    ui.add(
        crate::theme::singleline(ui, password)
            .background_color(theme::palette().input)
            .password(true)
            .desired_width(260.0)
            .char_limit(80),
    );
}
use std::collections::VecDeque;

/// One lobby table as a rounded row that lights up under the pointer: name and host, format,
/// game mode, seats with a fill bar, a status pill and the action. Returns `Some(true)` to
/// join and `Some(false)` to watch.
fn table_row(
    ui: &mut egui::Ui,
    table: &Table,
    [name_width, format_width, mode_width]: [f32; 3],
    busy: bool,
) -> Option<bool> {
    let background = ui.painter().add(egui::Shape::Noop);
    let mut chosen = None;
    let row = ui
        .push_id(table.id, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    // Every row spans the list, so their edges and actions line up.
                    ui.set_width(ui.available_width());
                    // The name and details, then format, mode, seats, status and the button:
                    // on one line where they fit, else the name on a line of its own and the
                    // rest wrapping below it (no name width given).
                    let name = |ui: &mut egui::Ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let name = if table.passworded {
                            format!("🔒 {}", table.display_name())
                        } else {
                            table.display_name().to_owned()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(&name).strong().color(theme::palette().text),
                            )
                            .truncate(),
                        )
                        .on_hover_text(name);
                        // Match or tournament, the owner and players, then the stock lobby's
                        // skill, rating and quit limits, status detail and age.
                        let mut details = vec![
                            if table.tournament {
                                "🏆 Tournament".to_owned()
                            } else {
                                "⚔ Match".to_owned()
                            },
                            table.controller.clone(),
                        ];
                        if !table.skill.is_empty() {
                            details.push(crate::game::title_case(&table.skill));
                        }
                        if table.rated {
                            details.push("Rated".into());
                        }
                        if !table.quit_ratio.is_empty() && table.quit_ratio != "100" {
                            details.push(format!("Quit at most {}%", table.quit_ratio));
                        }
                        if !table.minimum_rating.is_empty() && table.minimum_rating != "0" {
                            details.push(format!("Rating {}+", table.minimum_rating));
                        }
                        if let Some(detail) = table.state_detail() {
                            details.push(detail);
                        }
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |since| since.as_millis() as i64);
                        if let Some(age) = table.age(now) {
                            details.push(age);
                        }
                        let details = details.join(" · ");
                        ui.add(
                            egui::Label::new(
                                RichText::new(&details)
                                    .small()
                                    .color(theme::palette().muted),
                            )
                            .truncate(),
                        )
                        .on_hover_text(details);
                        // The stock Info column, its full text on hover.
                        if !table.info.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&table.info)
                                        .small()
                                        .color(theme::palette().muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(
                                if table.info_full.is_empty() {
                                    &table.info
                                } else {
                                    &table.info_full
                                },
                            );
                        }
                    };
                    let rest = |ui: &mut egui::Ui, chosen: &mut Option<bool>| {
                        grid_label(ui, &table.deck_format, format_width)
                            .on_hover_text(&table.deck_format);
                        grid_label(ui, &table.game_mode, mode_width)
                            .on_hover_text(&table.game_mode);
                        seats(ui, table.occupied_seats, table.total_seats);
                        let status = if table.can_join() {
                            theme::palette().accent
                        } else if table.can_watch() {
                            theme::palette().info
                        } else {
                            theme::palette().warning
                        };
                        ui.allocate_ui(egui::vec2(132.0, 24.0), |ui| {
                            theme::pill(ui, table.status_label(), status);
                        })
                        .response
                        .on_hover_text(if table.state_text.is_empty() {
                            table.status_label()
                        } else {
                            &table.state_text
                        });
                        if table.can_join() {
                            if ui.add_enabled(!busy, theme::primary("Join")).clicked() {
                                *chosen = Some(true);
                            }
                        } else if table.can_watch()
                            && ui
                                .add_enabled(
                                    !busy,
                                    // The stock lobby's Show for a tournament.
                                    egui::Button::new(if table.tournament {
                                        "Show"
                                    } else {
                                        "Watch"
                                    }),
                                )
                                .clicked()
                        {
                            *chosen = Some(false);
                        }
                    };
                    if name_width > 0.0 {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(name_width);
                                name(ui);
                            });
                            rest(ui, &mut chosen);
                        });
                    } else {
                        name(ui);
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| rest(ui, &mut chosen));
                    }
                })
                .response
        })
        .inner;
    let hovered = ui.rect_contains_pointer(row.rect);
    // A double-click on the row runs its action, as in the stock lobby.
    if chosen.is_none()
        && !busy
        && hovered
        && ui.input(|input| {
            input
                .pointer
                .button_double_clicked(egui::PointerButton::Primary)
        })
    {
        if table.can_join() {
            chosen = Some(true);
        } else if table.can_watch() {
            chosen = Some(false);
        }
    }
    let glow = ui
        .ctx()
        .animate_bool_with_time(row.id.with("hover"), hovered, 0.12);
    ui.painter().set(
        background,
        egui::epaint::RectShape::new(
            row.rect,
            10.0_f32,
            theme::mix(theme::palette().surface, theme::palette().hover, glow),
            egui::Stroke::new(
                1.0_f32,
                theme::mix(
                    theme::palette().border,
                    theme::palette().accent.gamma_multiply(0.5),
                    glow,
                ),
            ),
            egui::StrokeKind::Inside,
        ),
    );
    ui.add_space(2.0);
    chosen
}

/// Seats taken out of the total, with a small fill bar.
fn seats(ui: &mut egui::Ui, occupied: u32, total: u32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 24.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.text(
        rect.left_center() + egui::vec2(0.0, -3.0),
        egui::Align2::LEFT_CENTER,
        format!("{occupied}/{total}"),
        egui::FontId::proportional(13.5),
        theme::palette().text,
    );
    let bar = egui::Rect::from_min_size(
        rect.left_bottom() + egui::vec2(0.0, -4.0),
        egui::vec2(54.0, 3.0),
    );
    painter.rect_filled(bar, 2.0_f32, theme::palette().raised);
    let filled = if total == 0 {
        0.0
    } else {
        occupied as f32 / total as f32
    };
    painter.rect_filled(
        egui::Rect::from_min_size(
            bar.min,
            egui::vec2(bar.width() * filled.clamp(0.0, 1.0), bar.height()),
        ),
        2.0_f32,
        theme::palette().accent,
    );
}

/// A tier for a rating as XMage shows it (its Glicko rating minus twice the rating's
/// deviation, so a new player starts at 800 and climbs as games settle it), as XMage Nexus
/// shows rank tiers: the name and its colour.
fn rating_tier(rating: i64) -> Option<(&'static str, egui::Color32)> {
    let tiers = [
        (1800, "Master", egui::Color32::from_rgb(214, 120, 255)),
        (1600, "Diamond", egui::Color32::from_rgb(120, 200, 255)),
        (1400, "Platinum", egui::Color32::from_rgb(110, 220, 190)),
        (1200, "Gold", egui::Color32::from_rgb(235, 190, 80)),
        (1000, "Silver", egui::Color32::from_rgb(190, 196, 206)),
        (1, "Bronze", egui::Color32::from_rgb(200, 130, 80)),
    ];
    tiers
        .into_iter()
        .find(|(from, _, _)| rating >= *from)
        .map(|(_, name, color)| (name, color))
}

/// The create forms' notice strip, under their title.
fn form_notice_strip(ui: &mut egui::Ui, notice: &mut Held<(String, bool)>) {
    let shown = notice.shown(ui.visuals().error_fg_color, theme::palette().muted);
    if crate::notice::strip(ui, "form-notice", shown).over {
        notice.clear();
    }
}

/// The players list's Ping place from XMage's ping info, and its hover: stock's own client
/// sends "28ms (avg: 30ms)" and the server adds " (online: 1:05; seen: 3 sec ago)", or gives
/// " (discon. 12 secs)" or " Offline" alone (`User.getPingInfo`). The place shows the last
/// ping, as "28 ms", so it keeps its width as the numbers change; the rest is in the
/// hover.
fn ping_cell(info: &str) -> (String, String) {
    let info = info.split_whitespace().collect::<Vec<_>>().join(" ");
    if info.is_empty() {
        return ("—".to_owned(), "No ping from this player yet.".to_owned());
    }
    if info.starts_with("(discon.") {
        let away = info
            .trim_start_matches("(discon.")
            .trim_end_matches(')')
            .trim();
        return (
            "Disconnected".to_owned(),
            format!("Disconnected for {away}."),
        );
    }
    if info == "Offline" {
        return ("Offline".to_owned(), "Offline.".to_owned());
    }
    let last = info
        .split_whitespace()
        .next()
        .and_then(|first| first.strip_suffix("ms"))
        .filter(|ms| !ms.is_empty());
    let shown = match last {
        Some(ms) => format!("{ms} ms"),
        // Another client's sends nothing, or something else: shown as it came.
        None => "—".to_owned(),
    };
    let hint = format!(
        "Their client's last round trip to the server, and the average of its last ten, as \
         their client reports them: {info}"
    );
    (shown, hint)
}

/// A rating after its name (`short`, with its `whole` name on hover), in its tier's colour, the
/// tier named and the tiers explained on hover; a dash for none.
fn rating_cell(ui: &mut egui::Ui, (short, whole): (&str, &str), rating: i64) {
    let tier = rating_tier(rating);
    let name = RichText::new(format!("{short} "))
        .small()
        .color(theme::palette().muted);
    let value = match tier {
        Some((_, color)) => RichText::new(rating.to_string())
            .small()
            .strong()
            .color(color),
        None => RichText::new("—").small().color(theme::palette().muted),
    };
    let mut job = egui::text::LayoutJob::default();
    for part in [name, value] {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    let hint = match tier {
        Some((tier, _)) => format!(
            "{whole} {rating}, {tier}.\nA tier from the rating XMage shows (its rating less \
             twice its uncertainty, so new players start at 800): Bronze, Silver from 1000, Gold \
             from 1200, Platinum from 1400, Diamond from 1600, Master from 1800."
        ),
        None => format!("{whole}: no rating yet."),
    };
    ui.add(egui::Label::new(job).truncate()).on_hover_text(hint);
}

/// The gap between the places of a player's figures in the players list.
const PLAYER_GAP: f32 = 5.0;

/// The places of a player's ratings, MQP and TQP in the players list, the ping after them having
/// the rest of the line, and the ratings' names. Each is as wide as the
/// widest figure it can show, measured in the font, so none is shortened as it changes (seen on
/// macOS, 2026-12-15: "MQP 100%" came out as "MQP 1…" in places of set widths). The names are
/// short where the whole ones leave the ping too little.
fn player_places(ui: &egui::Ui) -> ([f32; 4], &'static str, &'static str) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let width = |text: &str| {
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE);
        galley.size().x.ceil() + 1.0
    };
    let places = |constructed: &str, limited: &str| {
        [
            width(&format!("{constructed} 8888")),
            width(&format!("{limited} 8888")),
            width("MQP 100%"),
            width("TQP 100%"),
        ]
    };
    let whole = places("Constructed", "Limited");
    if whole.iter().sum::<f32>() + 4.0 * PLAYER_GAP + width("Disconnected") <= ui.available_width()
    {
        (whole, "Constructed", "Limited")
    } else {
        (places("Con", "Lim"), "Con", "Lim")
    }
}

/// The generator's choices for a table's deck format: 40 cards for Limited, a commander and
/// 100 cards for a Commander format, a commander and 60 cards for Brawl, else 60.
fn table_generator_options(colours: &[char], deck_format: &str) -> crate::deck_generator::Options {
    let brawl = deck_format.contains("Brawl");
    let commander = brawl || deck_format.contains("Commander");
    crate::deck_generator::Options {
        colours: colours.to_vec(),
        size: if deck_format.starts_with("Limited") {
            40
        } else if commander && !brawl {
            100
        } else {
            60
        },
        commander,
        ..Default::default()
    }
}

#[cfg(test)]
mod generator_tests {
    use super::table_generator_options;

    #[test]
    fn a_commander_tables_generated_deck_has_its_commander() {
        let sized = |format: &str| {
            let options = table_generator_options(&['B'], format);
            (options.size, options.commander)
        };
        assert_eq!(sized("Limited"), (40, false));
        assert_eq!(sized("Constructed - Standard"), (60, false));
        assert_eq!(sized("Variant Magic - Commander"), (100, true));
        assert_eq!(sized("Variant Magic - Freeform Commander"), (100, true));
        assert_eq!(
            sized("Variant Magic - Penny Dreadful Commander"),
            (100, true)
        );
        assert_eq!(sized("Variant Magic - Brawl"), (60, true));
    }
}

#[cfg(test)]
mod rating_tests {
    use super::*;

    #[test]
    fn the_ping_place_reads_each_kind_of_stock_ping_info() {
        let (shown, hint) = ping_cell("28ms (avg: 30ms)  (online: 1:05; seen: 3 sec ago)");
        assert_eq!(shown, "28 ms");
        assert!(
            hint.ends_with("28ms (avg: 30ms) (online: 1:05; seen: 3 sec ago)"),
            "{hint}"
        );
        assert_eq!(
            ping_cell("<1ms (avg: <1ms) (online: 0:01; seen: 0 sec ago)").0,
            "<1 ms"
        );
        assert_eq!(
            ping_cell(" (discon. 12 secs)"),
            ("Disconnected".into(), "Disconnected for 12 secs.".into())
        );
        assert_eq!(ping_cell(" Offline").0, "Offline");
        // A client that sends no ping: the server's online part alone.
        assert_eq!(ping_cell(" (online: 0:02; seen: 1 sec ago)").0, "—");
        assert_eq!(ping_cell("").0, "—");
    }

    #[test]
    fn the_standard_servers_are_known_by_their_addresses() {
        assert_eq!(standard_server("beta.xmage.today:17171"), Some(0));
        assert_eq!(standard_server(" BETA.xmage.today:17171 "), Some(0));
        assert_eq!(standard_server("localhost:17171"), Some(1));
        assert_eq!(standard_server("127.0.0.1:17171"), Some(1));
        assert_eq!(
            standard_server("127.0.0.1:27171"),
            None,
            "another port is another server"
        );
        assert_eq!(standard_server("xmage.example.org:17171"), None);
    }

    #[test]
    fn ratings_get_a_tier() {
        assert_eq!(rating_tier(0), None, "no rating yet");
        assert_eq!(rating_tier(800).map(|(tier, _)| tier), Some("Bronze"));
        assert_eq!(rating_tier(1000).map(|(tier, _)| tier), Some("Silver"));
        assert_eq!(rating_tier(1450).map(|(tier, _)| tier), Some("Platinum"));
        assert_eq!(rating_tier(2100).map(|(tier, _)| tier), Some("Master"));
    }

    #[test]
    fn only_other_people_can_be_removed_from_a_table() {
        assert!(is_computer_name("Computer 1"));
        assert!(is_computer_name("Computer 12"));
        assert!(!is_computer_name("Computer"));
        assert!(!is_computer_name("Computer Whiz"));
        assert!(!is_computer_name("elchapo"));
    }

    #[test]
    fn a_reopened_table_bans_the_player_once() {
        let mode = crate::lobby::Mode {
            name: "Two Player Duel".into(),
            min_seats: 2,
            max_seats: 2,
            use_attack: false,
            use_range: false,
        };
        let mut options = default_match(&mode, "Constructed - Modern".into());
        options.rules.banned = vec!["Troll".into()];
        crate::lobby_session::reopen_without(&mut options, "elchapo");
        crate::lobby_session::reopen_without(&mut options, "ElChapo");
        crate::lobby_session::reopen_without(&mut options, "troll");
        assert_eq!(options.rules.banned, ["Troll", "elchapo"]);
    }

    #[test]
    fn a_table_starts_with_the_deck_chosen_for_one_last() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let (bogles, _) = store.save_deck(&Deck::new("Bogles".into()), None)?;
        // Saving makes a deck the one open in Decks, so the newest saved comes first.
        store.save_deck(&Deck::new("Selesnya Aggro".into()), None)?;
        let chosen = |store: &Store| -> Result<String> {
            let picker = DeckPicker::new(store)?;
            Ok(picker.decks[picker.selected].name.clone())
        };
        assert_eq!(chosen(&store)?, "Selesnya Aggro");
        // The deck chosen for a table last time wins.
        store.save_setting(TABLE_DECK, &Some(&bogles))?;
        assert_eq!(chosen(&store)?, "Bogles");
        // One since deleted falls back as before.
        store.save_setting(TABLE_DECK, &Some("gone"))?;
        assert_eq!(chosen(&store)?, "Selesnya Aggro");
        Ok(())
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    fn lobby() -> (tempfile::TempDir, Lobby) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let lobby = Lobby::new(&store).unwrap();
        (directory, lobby)
    }

    #[test]
    fn settings_another_build_wrote_dont_stop_the_lobby() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        store
            .save_setting(TABLE_SORT_SETTING, &("NoSuchColumn", true))
            .unwrap();
        store.save_setting(AUTO_CONNECT, &"maybe").unwrap();
        store.save_setting(RESTORE_SESSIONS, &17).unwrap();
        let lobby = Lobby::new(&store).unwrap();
        assert_eq!(lobby.table_sort, TableSort::Server);
        assert!(!lobby.auto_connect);
    }

    fn finished(name: &str, start: i64, end: i64) -> FinishedMatch {
        FinishedMatch {
            tournament: None,
            replays: Vec::new(),
            name: name.into(),
            mode: String::new(),
            format: String::new(),
            players: String::new(),
            result: String::new(),
            rated: false,
            start: Some(start),
            end: Some(end),
        }
    }

    #[test]
    fn only_the_same_player_in_the_same_game_gets_the_accepted_deck_after_a_restart() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        let start = crate::game::StartedGame {
            game: id(1),
            table: id(2),
            player: Some(id(3)),
            parent_table: None,
        };
        let open = |start, name: Option<&str>| Event::OpenGame {
            start,
            chat_enabled: false,
            title: None,
            deck: name.map(|n| Box::new(Deck::new(n.into()))),
        };
        let context = egui::Context::default();
        let (session, _, _) = Session::detached();
        lobby.sign_in_detached(session, "localhost:17171", "Player");
        lobby.on_event(&context, &store, open(start, Some("Accepted")));
        lobby.on_event(&context, &store, Event::Ended(None));
        drop(lobby);
        let mut restored = Lobby::new(&store).unwrap();
        restored.server = "localhost:17171".into();
        restored.guest = "Other".into();
        assert!(restored.game_deck(&store, start, None).is_none());
        restored.guest = "Player".into();
        restored.server = "another:17171".into();
        assert!(restored.game_deck(&store, start, None).is_none());
        restored.server = "localhost:17171".into();
        for other in [
            crate::game::StartedGame {
                player: None,
                ..start
            },
            crate::game::StartedGame {
                player: Some(id(4)),
                ..start
            },
            crate::game::StartedGame {
                game: id(5),
                ..start
            },
            crate::game::StartedGame {
                table: id(6),
                ..start
            },
        ] {
            assert!(restored.game_deck(&store, other, None).is_none());
        }
        restored.on_event(&context, &store, open(start, None));
        assert_eq!(restored.games[0].submitted_deck(), Some("Accepted"));
        let next = crate::game::StartedGame {
            game: id(7),
            ..start
        };
        restored.on_event(&context, &store, open(next, Some("Sideboarded")));
        // The restored sideboarding's stand-in closes after OpenGame.
        restored.on_event(
            &context,
            &store,
            Event::GameClosed {
                game: next.table,
                to_tournament: None,
            },
        );
        assert!(restored.game_deck(&store, start, None).is_none());
        assert_eq!(
            restored.game_deck(&store, next, None).unwrap().name,
            "Sideboarded"
        );
        restored.on_event(
            &context,
            &store,
            Event::GameClosed {
                game: next.game,
                to_tournament: None,
            },
        );
        assert!(restored.game_deck(&store, next, None).is_none());
        restored.on_event(&context, &store, open(start, Some("New")));
        restored.forget_session = true;
        restored.on_event(&context, &store, Event::Ended(None));
        assert!(restored.game_deck(&store, start, None).is_none());
    }

    #[test]
    fn sideboard_reoffer_keeps_pending_swaps_only_for_the_same_game_and_split() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let context = egui::Context::default();
        let game = Uuid::from_u128(11);
        let original =
            Deck::parse("60 [10E:368] Island\nSB: 15 [10E:373] Swamp\n", "Duel").unwrap();
        let mut swapped = original.clone();
        swapped.move_copy(Zone::Main, 0).unwrap();
        swapped.move_copy(Zone::Sideboard, 0).unwrap();
        let now = Instant::now();
        let offer = |lobby: &mut Lobby, game, deck, deadline| {
            lobby.on_game_event(
                &context,
                &store,
                Event::Sideboard {
                    game,
                    deadline,
                    deck,
                },
            );
        };
        offer(
            &mut lobby,
            game,
            original.clone(),
            now + Duration::from_secs(90),
        );
        let board = lobby.sideboards.first_mut().unwrap();
        board.deck = swapped.clone();
        board.pictures = false;
        lobby.connection_lost("offline".into());

        let mut repeated = original.clone();
        repeated.id = Uuid::new_v4().to_string();
        repeated.section_mut(Zone::Main).entries[0].name = "[10E:368]".into();
        let deadline = now + Duration::from_secs(60);
        offer(&mut lobby, game, repeated, deadline);
        let board = lobby.sideboard(game).unwrap();
        assert_eq!(board.deck, swapped);
        assert_eq!(board.original, original);
        assert!(!board.pictures);
        assert_eq!(board.deadline, deadline);

        // A new split wins even if the combined pool is identical.
        offer(&mut lobby, game, swapped.clone(), deadline);
        let board = lobby.sideboards.first_mut().unwrap();
        assert_eq!(board.original, swapped);
        board.deck = original.clone();
        lobby.on_game_event(&context, &store, Event::SideboardSubmitted(game));
        offer(&mut lobby, game, swapped.clone(), deadline);
        let board = lobby.sideboards.first_mut().unwrap();
        assert!(!board.submitted);
        assert_eq!(board.deck, swapped);

        board.deck = original;
        offer(&mut lobby, Uuid::from_u128(12), swapped.clone(), deadline);
        assert_eq!(lobby.sideboard(Uuid::from_u128(12)).unwrap().deck, swapped);
        assert_eq!(lobby.sideboards.len(), 2);
    }

    #[test]
    fn overlapping_offers_keep_edits_and_focus_by_match_through_reconnect_and_advance() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let context = egui::Context::default();
        let id = Uuid::from_u128;
        let open = |lobby: &mut Lobby, game, table| {
            lobby.open_game(
                crate::game::StartedGame {
                    game,
                    table,
                    player: Some(id(10)),
                    parent_table: None,
                },
                false,
                Some("Game".into()),
                None,
            );
        };
        let original =
            Deck::parse("60 [10E:368] Island\nSB: 15 [10E:373] Swamp\n", "Duel").unwrap();
        let mut once = original.clone();
        let swap = |deck: &mut Deck| {
            deck.move_copy(Zone::Main, 0).unwrap();
            deck.move_copy(Zone::Sideboard, 0).unwrap();
        };
        swap(&mut once);
        let mut twice = once.clone();
        swap(&mut twice);
        let now = Instant::now();
        let offer = |lobby: &mut Lobby, game, deck, secs| {
            lobby.on_game_event(
                &context,
                &store,
                Event::Sideboard {
                    game,
                    deck,
                    deadline: now + Duration::from_secs(secs),
                },
            );
        };
        let (a, b) = (id(1), id(2));
        open(&mut lobby, a, id(11));
        open(&mut lobby, b, id(12));
        offer(&mut lobby, a, original.clone(), 150);
        assert_eq!(lobby.current, Some(b));
        assert!(!lobby.sideboarding(), "the other game is still live");
        assert!(lobby.take_sideboard_attention(true));
        assert!(!lobby.take_sideboard_attention(true));
        lobby.current = Some(a);
        assert!(lobby.sideboarding());
        lobby.sideboards[0].deck = once.clone();
        lobby.sideboards[0].pictures = false;
        open(&mut lobby, b, id(12));
        assert_eq!(lobby.selected_sideboard().unwrap().deck, once);
        offer(&mut lobby, b, original.clone(), 180);
        lobby.sideboards[1].deck = twice.clone();
        lobby.current = Some(b);
        assert!(!lobby.take_sideboard_attention(true), "already visible");
        lobby.connection_lost("offline".into());
        offer(&mut lobby, b, original.clone(), 111);
        offer(&mut lobby, a, original, 75);
        lobby.on_event(&context, &store, Event::Reconnected);
        assert_eq!(lobby.active_tables(), 2);
        assert_eq!(lobby.sideboards.len(), 2);
        assert!(!lobby.take_sideboard_attention(false), "same offers");
        let first = lobby.sideboard(a).unwrap();
        assert_eq!(first.deck, once);
        assert!(!first.pictures);
        assert_eq!(first.deadline, now + Duration::from_secs(75));
        let second = lobby.selected_sideboard().unwrap();
        assert_eq!(second.deck, twice);
        assert!(second.pictures);
        assert_eq!(second.deadline, now + Duration::from_secs(111));
        offer(&mut lobby, a, twice.clone(), 61);
        assert_eq!(lobby.sideboard(a).unwrap().original, twice);
        assert!(lobby.take_sideboard_attention(true), "changed allocation");
        lobby.on_game_event(&context, &store, Event::SideboardSubmitted(a));
        assert!(lobby.sideboard(a).unwrap().submitted);
        assert!(!lobby.sideboard(b).unwrap().submitted);
        open(&mut lobby, id(3), id(11));
        assert!(lobby.sideboard(a).is_none());
        assert_eq!(lobby.current, Some(b));
        assert_eq!(lobby.selected_sideboard().unwrap().deck, twice);
        lobby.on_game_event(&context, &store, Event::SideboardSubmitted(b));
        open(&mut lobby, id(3), id(11));
        assert_eq!(lobby.current, Some(id(3)), "submitted editor yields focus");
        lobby.current = Some(b);
        offer(&mut lobby, b, twice, 0);
        open(&mut lobby, id(3), id(11));
        assert_eq!(lobby.current, Some(id(3)), "expired editor yields focus");
        assert!(!lobby.take_sideboard_attention(false));
        lobby.game_closed(&context, b, None);
        assert_eq!(lobby.current, Some(id(3)));
        assert!(lobby.sideboards.is_empty());
    }

    #[test]
    fn two_restored_sideboards_survive_an_unrelated_return_and_quit_separately() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let context = egui::Context::default();
        let (session, _events, requests) = Session::detached();
        lobby.sign_in_detached(session, "localhost:17171", "Player");
        let tables = [Uuid::from_u128(4), Uuid::from_u128(5)];
        for game in tables {
            lobby.on_game_event(
                &context,
                &store,
                Event::Sideboard {
                    game,
                    deck: Deck::new("Deck".into()),
                    deadline: Instant::now(),
                },
            );
        }
        lobby.on_event(
            &context,
            &store,
            Event::Returned {
                message: None,
                tournament_gone: false,
            },
        );
        assert_eq!(lobby.current, Some(tables[0]));
        assert_eq!(lobby.sideboarding_only().collect::<Vec<_>>(), tables);
        assert_eq!(lobby.active_tables(), 2);
        lobby.quit_all(&context, Leaving::Disconnect);
        for table in tables {
            assert!(matches!(requests.try_recv(), Ok(Request::QuitMatch(id)) if id == table));
        }
        lobby.game_closed(&context, tables[0], None);
        assert_eq!(lobby.current, Some(tables[1]));
        assert!(requests.try_recv().is_err());
        lobby.game_closed(&context, tables[1], None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: false })
        ));
    }

    #[test]
    fn sideboarding_after_a_restart_recovers_names_by_table_and_pool() {
        let (directory, lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let start = crate::game::StartedGame {
            game: Uuid::from_u128(11),
            table: Uuid::from_u128(12),
            player: Some(Uuid::from_u128(13)),
            parent_table: None,
        };
        let mut deck = Deck::new("Duel".into());
        deck.add_printing(
            Zone::Main,
            crate::deck::Entry {
                name: "Island".into(),
                set_code: "10E".into(),
                number: "368".into(),
                quantity: 60,
            },
        )
        .unwrap();
        lobby.game_deck(&store, start, Some(deck.clone())).unwrap();
        drop(lobby);
        let mut restored = Lobby::new(&store).unwrap();
        deck.section_mut(Zone::Main).entries[0].name = "[10E:368]".into();
        for (table, name) in [(Uuid::from_u128(99), "[10E:368]"), (start.table, "Island")] {
            restored.on_game_event(
                &egui::Context::default(),
                &store,
                Event::Sideboard {
                    game: table,
                    deadline: Instant::now(),
                    deck: deck.clone(),
                },
            );
            assert_eq!(
                restored
                    .sideboard(table)
                    .unwrap()
                    .deck
                    .section(Zone::Main)
                    .entries[0]
                    .name,
                name
            );
        }
        restored.on_game_event(
            &egui::Context::default(),
            &store,
            Event::GameClosed {
                game: start.table,
                to_tournament: None,
            },
        );
        assert!(restored.game_deck(&store, start, None).is_none());
    }

    #[test]
    fn history_is_inactive_even_before_the_standings_arrive() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        lobby.history = Some(vec![FinishedMatch {
            tournament: Some(id(10)),
            ..finished("Sealed", 0, 900)
        }]);
        for table in [10, 20] {
            lobby.on_tournament_event(
                &store,
                Event::OpenTournament {
                    start: crate::tournament::TournamentStart {
                        id: id(table + 1),
                        table: id(table),
                        player: None,
                    },
                    chat_enabled: false,
                },
            );
        }
        assert!(lobby.tournaments[0].finished(&lobby.guest));
        assert!(!lobby.tournaments[1].finished(&lobby.guest));
        assert_eq!(
            lobby.active_tables(),
            1,
            "only the live spectator tab counts"
        );
    }

    #[test]
    fn retiring_a_missing_pairing_only_shows_standings_if_it_was_in_front() {
        let (_directory, mut lobby) = lobby();
        let context = egui::Context::default();
        let id = Uuid::from_u128;
        lobby
            .tournaments
            .push(TournamentScreen::new(crate::tournament::TournamentStart {
                id: id(1),
                table: id(2),
                player: Some(id(3)),
            }));
        let pairing = crate::game::StartedGame {
            game: id(4),
            table: id(5),
            player: Some(id(3)),
            parent_table: Some(id(2)),
        };
        lobby.open_game(pairing, false, None, None);
        lobby.open_game(
            crate::game::StartedGame {
                game: id(6),
                table: id(7),
                parent_table: None,
                ..pairing
            },
            false,
            None,
            None,
        );
        lobby.game_closed(&context, id(4), Some(id(1)));
        assert_eq!(lobby.current, Some(id(6)));
        assert!(!lobby.tournament_in_front());
        lobby.open_game(pairing, false, None, None);
        lobby.game_closed(&context, id(4), Some(id(1)));
        assert!(lobby.tournament_in_front());
        assert_eq!(lobby.selected_tournament, Some(id(1)));
    }

    #[test]
    fn finished_rounds_stay_readable_without_being_quit_or_blocking_disconnect() {
        let (_directory, mut lobby) = lobby();
        let (session, _, requests) = Session::detached();
        lobby.sign_in_detached(session, "localhost:17171", "Player");
        let context = egui::Context::default();
        for n in 1..=2 {
            let game = Uuid::from_u128(n);
            lobby.open_game(
                crate::game::StartedGame {
                    game,
                    table: Uuid::from_u128(10 + n),
                    player: Some(Uuid::from_u128(3)),
                    parent_table: Some(Uuid::from_u128(4)),
                },
                false,
                Some("Dominaria".into()),
                None,
            );
            assert_eq!(lobby.active_tables(), 1);
            if n == 1 {
                lobby
                    .panel(game)
                    .unwrap()
                    .receive_result(crate::game::GameResult {
                        game,
                        won: true,
                        game_info: String::new(),
                        match_info: "You won the match!".into(),
                        additional_info: String::new(),
                        wins: 1,
                        wins_needed: 1,
                        duration: None,
                        players: vec![],
                        game_times: None,
                        match_times: None,
                        score: String::new(),
                        game_type: String::new(),
                        games_in_match: 1,
                    });
                assert_eq!(lobby.active_tables(), 0);
            }
        }
        assert_eq!(lobby.games.len(), 2);
        lobby.quit_all(&context, Leaving::Disconnect);
        let last = Uuid::from_u128(2);
        assert!(matches!(requests.try_recv(), Ok(Request::QuitMatch(id)) if id == last));
        assert!(requests.try_recv().is_err());
        lobby.game_closed(&context, last, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: false })
        ));
    }

    #[test]
    fn elimination_retires_only_the_local_players_seat_before_the_final() {
        let (_directory, mut lobby) = lobby();
        let (session, _events, requests) = Session::detached();
        lobby.sign_in_detached(session, "xmage.example.org:17171", "Guest");
        let id = Uuid::from_u128;
        let mut event = TournamentScreen::new(crate::tournament::TournamentStart {
            id: id(1),
            table: id(2),
            player: Some(id(3)),
        });
        let seat = |name: &str, quit| crate::tournament::TournamentPlayer {
            name: name.into(),
            quit,
            state: "Eliminated".into(),
            points: 0,
            record: String::new(),
            flag: String::new(),
            history: String::new(),
        };
        event.view = Some(crate::tournament::TournamentView {
            id: id(1),
            name: "Cube".into(),
            mode: "Sealed Elimination (Cube)".into(),
            state: "Dueling".into(),
            info: String::new(),
            watching_allowed: true,
            players: vec![seat("Other", true), seat("guest", false)],
            pairings: Vec::new(),
            start: None,
            end: None,
            step_elapsed: None,
            construction_seconds: 0,
            received: Instant::now(),
        });
        lobby.tournaments.push(event);
        assert_eq!(lobby.active_tables(), 1);
        lobby.tournaments[0].view.as_mut().unwrap().players[1].quit = true;
        assert_eq!(lobby.active_tables(), 0);
        lobby.quit_all(&egui::Context::default(), Leaving::Disconnect);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: false })
        ));
    }

    #[test]
    fn history_and_replays_do_not_count_as_tables_to_concede() {
        let (_directory, mut lobby) = lobby();
        let (session, _events, requests) = Session::detached();
        lobby.sign_in_detached(session, "xmage.example.org:17171", "Guest");
        let context = egui::Context::default();
        let id = Uuid::from_u128;
        lobby
            .games
            .push(MatchPanel::from_server_replay(id(1), "Replay"));
        lobby
            .games
            .push(MatchPanel::from_replay(crate::replay::Recording::new(
                "Local",
            )));
        // Show in Match history supplies standings without a TournamentOver callback.
        let mut history = TournamentScreen::new(crate::tournament::TournamentStart {
            id: id(2),
            table: id(3),
            player: None,
        });
        history.view = Some(crate::tournament::TournamentView {
            id: id(2),
            name: "Sealed".into(),
            mode: "Sealed Swiss".into(),
            state: "Finished".into(),
            info: String::new(),
            watching_allowed: false,
            players: Vec::new(),
            pairings: Vec::new(),
            start: None,
            end: None,
            step_elapsed: None,
            construction_seconds: 0,
            received: Instant::now(),
        });
        lobby.tournaments.push(history);
        assert_eq!(lobby.active_tables(), 0);
        lobby.ask_leave(&context, Leaving::Disconnect);
        assert!(lobby.leaving.is_none());
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: false })
        ));

        // A finished player tab alongside a live event must never be withdrawn.
        lobby.disconnecting = false;
        lobby.tournaments[0].start.player = Some(id(4));
        lobby
            .tournaments
            .push(TournamentScreen::new(crate::tournament::TournamentStart {
                id: id(5),
                table: id(6),
                player: Some(id(7)),
            }));
        assert_eq!(lobby.active_tables(), 1);
        lobby.ask_leave(&context, Leaving::Disconnect);
        assert_eq!(lobby.leaving, Some(Leaving::Disconnect));
        assert!(requests.try_recv().is_err());
        lobby.quit_all(&context, Leaving::Disconnect);
        assert!(matches!(requests.try_recv(), Ok(Request::QuitTournament(t)) if t == id(5)));
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn a_restored_sideboarding_counts_as_a_table_to_leave() {
        let (directory, mut lobby) = lobby();
        assert_eq!(lobby.active_tables(), 0);
        // Restored between games: the sideboard is open with no game screen behind it.
        let game = Uuid::from_u128(4);
        lobby.on_game_event(
            &egui::Context::default(),
            &Store::open(directory.path()).unwrap(),
            Event::Sideboard {
                game,
                deck: Deck::new("Deck".into()),
                deadline: Instant::now(),
            },
        );
        assert_eq!(lobby.current, Some(game));
        assert_eq!(lobby.sideboarding_only().collect::<Vec<_>>(), [game]);
        assert_eq!(
            lobby.active_tables(),
            1,
            "exit asks first, as with any table"
        );
        let id = Uuid::from_u128;
        lobby
            .tournaments
            .push(TournamentScreen::new(crate::tournament::TournamentStart {
                id: id(1),
                table: id(2),
                player: Some(id(3)),
            }));
        lobby.game_closed(&egui::Context::default(), game, Some(id(1)));
        assert_eq!(lobby.selected_tournament, Some(id(1)));
        assert!(lobby.tournament_in_front());
    }

    #[test]
    fn a_refused_list_refresh_leaves_no_wait_behind() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        lobby.list_asked = true;
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Rejected("Not now.".into()),
        );
        assert!(!lobby.list_asked);
    }

    #[test]
    fn finished_matches_sort_by_end_time_newest_first() {
        let (_directory, lobby) = lobby();
        assert_eq!(lobby.history_sort, HISTORY_SORT_DEFAULT);
        assert_eq!(HISTORY_SORTS[HISTORY_SORT_DEFAULT.0], "End time");
        // Started first, ended last: on top by End time, not by Start time.
        let (long, short) = (finished("long", 0, 900), finished("short", 100, 200));
        let mut matches = vec![&short, &long];
        sort_history(&mut matches, HISTORY_SORT_DEFAULT);
        assert_eq!(matches[0].name, "long");
        sort_history(&mut matches, (8, false));
        assert_eq!(matches[0].name, "short");
    }

    fn ready(id: Uuid) -> WaitingTable {
        WaitingTable {
            table: crate::lobby::Table {
                id,
                tournament: false,
                limited: false,
                passworded: false,
                spectators: true,
                controller: "me".into(),
                name: "Duel".into(),
                state: "READY TO START".into(),
                occupied_seats: 2,
                total_seats: 2,
                game_mode: "Two Player Duel".into(),
                deck_format: "Constructed - Vintage".into(),
                rated: false,
                skill: "CASUAL".into(),
                quit_ratio: String::new(),
                minimum_rating: String::new(),
                info: String::new(),
                info_full: String::new(),
                state_text: String::new(),
                created: None,
            },
            players: vec![Some("me".into()), Some("Computer".into())],
            flags: vec![String::new(); 2],
            seats: Vec::new(),
        }
    }

    fn seat(table: Uuid) -> JoinedTable {
        JoinedTable {
            room: Uuid::nil(),
            table,
            message_id: 0,
            tournament: false,
        }
    }

    #[test]
    fn restoring_the_same_rooms_preserves_chat_without_resending() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let context = egui::Context::default();
        let table = Uuid::from_u128(22);
        let start = crate::game::StartedGame {
            game: Uuid::from_u128(44),
            table: Uuid::from_u128(33),
            player: Some(Uuid::from_u128(1)),
            parent_table: None,
        };
        let open = |lobby: &mut Lobby| {
            lobby.on_event(
                &context,
                &store,
                Event::Joined {
                    seat: seat(table),
                    owner: true,
                    chat_enabled: true,
                },
            );
            lobby.on_event(
                &context,
                &store,
                Event::OpenGame {
                    start,
                    chat_enabled: true,
                    title: None,
                    deck: None,
                },
            );
        };
        open(&mut lobby);
        let line = |text: &str| ChatEvent {
            room: table,
            message_id: 5,
            kind: "TALK".into(),
            sender: "Player".into(),
            message: text.into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        };
        lobby.waiting[0].chat.receive(line("history"));
        lobby.waiting[0].chat.show_status = true;
        for (chat, name) in [
            (&mut lobby.waiting[0].chat.outbox, "waiting"),
            (&mut lobby.games[0].outbox, "playing"),
        ] {
            chat.draft = "first".into();
            chat.submit();
            assert!(chat.take_next().is_some());
            chat.draft = "second".into();
            chat.submit();
            chat.draft = name.into();
        }
        lobby.on_event(&context, &store, Event::ConnectionLost("offline".into()));
        open(&mut lobby);
        lobby.on_event(&context, &store, Event::Reconnected);
        assert!(lobby.waiting[0].chat.show_status);
        let history = &mut lobby.waiting[0].chat;
        history.receive(line("new session"));
        history.receive(line("duplicate"));
        assert_eq!(history.messages.len(), 2);
        assert_eq!(history.messages[0].message, "history");
        assert_eq!(history.messages[1].message, "new session");
        for (chat, name) in [
            (&mut lobby.waiting[0].chat.outbox, "waiting"),
            (&mut lobby.games[0].outbox, "playing"),
        ] {
            assert_eq!(chat.draft, name);
            assert_eq!(chat.unconfirmed(), Some("first"));
            assert!(chat.take_next().is_none());
        }
        lobby.open_game(
            crate::game::StartedGame {
                game: Uuid::from_u128(45),
                ..start
            },
            true,
            None,
            None,
        );
        assert!(lobby.games[0].outbox.draft.is_empty());
    }

    #[test]
    fn only_human_players_coming_and_going_blink_as_in_stock() {
        let (_directory, mut lobby) = lobby();
        let id = Uuid::from_u128(5);
        lobby.joined(seat(id), true, false);
        let facts = |kind: &str| crate::lobby::SeatFacts {
            kind: kind.into(),
            ..Default::default()
        };
        let table = |players: Vec<Option<&str>>, kinds: Vec<&str>| {
            let mut table = ready(id);
            table.table.total_seats = players.len() as u32;
            table.players = players.into_iter().map(|p| p.map(str::to_owned)).collect();
            table.flags = vec![String::new(); table.players.len()];
            table.seats = kinds.into_iter().map(facts).collect();
            table
        };
        lobby.seats(table(vec![Some("me"), None, None], vec!["Human", "", ""]));
        assert_eq!(lobby.seat_message, None, "the first count is the start");
        // A computer seat: no message, as stock counts human players only.
        lobby.seats(table(
            vec![Some("me"), Some("Computer"), None],
            vec!["Human", "Computer - mad", ""],
        ));
        assert_eq!(lobby.seat_message, None);
        lobby.seats(table(
            vec![Some("me"), Some("Computer"), Some("Friend")],
            vec!["Human", "Computer - mad", "Human"],
        ));
        assert_eq!(lobby.seat_message, Some("The game can start."));
        lobby.seat_message = None;
        lobby.seats(table(
            vec![Some("me"), Some("Computer"), None],
            vec!["Human", "Computer - mad", ""],
        ));
        assert_eq!(lobby.seat_message, Some("A player left your game."));
    }

    #[test]
    fn play_vs_computer_starts_its_own_table_only() {
        let (directory, mut lobby) = lobby();
        let (older, quick) = (Uuid::from_u128(1), Uuid::from_u128(2));
        lobby.joined(seat(older), true, false);
        // Play vs computer is clicked; the older table you own reports ready first.
        lobby.quick_start = true;
        lobby.seats(ready(older));
        assert!(
            lobby.notice.get().is_none(),
            "the older table isn't started"
        );
        assert!(lobby.quick_start, "still waiting for its own table");
        lobby.joined(seat(quick), true, false);
        assert_eq!(lobby.quick_table, Some(quick));
        lobby.seats(ready(quick));
        assert_eq!(
            lobby.quick_table, None,
            "asked to start (here without a server)"
        );
        // Refused by the server: a table made by hand later isn't started.
        lobby.quick_start = true;
        let store = Store::open(directory.path()).unwrap();
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Rejected("The deck isn't valid.".into()),
        );
        lobby.joined(seat(Uuid::from_u128(3)), true, false);
        assert_eq!(lobby.quick_table, None);
        // Back from a tournament XMage didn't restore: a match still open keeps its
        // sideboarding, one that closed doesn't.
        let (open, closed) = (Uuid::from_u128(5), Uuid::from_u128(6));
        lobby.open_game(
            crate::game::StartedGame {
                table: Uuid::from_u128(7),
                parent_table: None,
                game: open,
                player: Some(Uuid::from_u128(8)),
            },
            false,
            None,
            None,
        );
        let sideboarding = |game| Sideboard {
            game,
            original: crate::deck::Deck::new("Match".into()),
            deck: crate::deck::Deck::new("Match".into()),
            deadline: Instant::now(),
            submitted: false,
            attention: true,
            pictures: true,
            needs: [f32::INFINITY; 2],
            details: Default::default(),
        };
        lobby.sideboards.push(sideboarding(open));
        lobby.sideboards.push(sideboarding(closed));
        lobby.game_closed(&egui::Context::default(), closed, None);
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Returned {
                message: None,
                tournament_gone: true,
            },
        );
        assert!(lobby.sideboard(open).is_some());
        assert!(lobby.sideboard(closed).is_none());
        lobby.game_closed(&egui::Context::default(), open, None);
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Returned {
                message: None,
                tournament_gone: true,
            },
        );
        assert!(lobby.sideboards.is_empty());
        // Nor after the connection dropped, or ended, while it waited.
        lobby.quick_start = true;
        lobby.connection_lost("Connection lost.".into());
        assert!(!lobby.quick_start);
        lobby.quick_start = true;
        lobby.end_session(&egui::Context::default(), None);
        lobby.joined(seat(Uuid::from_u128(4)), true, false);
        assert_eq!(lobby.quick_table, None);
    }

    #[test]
    fn each_games_auto_pass_comes_back_after_the_session_ended_until_cancelled() {
        use crate::game::{GameEvent, GamePlayer, GameUpdate, GameView, PlayerAction};
        let (_directory, mut lobby) = lobby();
        let context = egui::Context::default();
        let me = Uuid::from_u128(1);
        let game = |n: u128| crate::game::StartedGame {
            game: Uuid::from_u128(n),
            table: Uuid::from_u128(n + 10),
            player: Some(me),
            parent_table: None,
        };
        // Each game rejoined, or opened, in turn 5: which of them show the auto-pass.
        let open = |lobby: &mut Lobby| {
            [50, 51].map(|n| {
                lobby.open_game(game(n), false, None, None);
                let seat = GamePlayer {
                    id: me,
                    ..Default::default()
                };
                let panel = lobby.games.last_mut().unwrap();
                panel.update(GameEvent {
                    game: game(n).game,
                    message_id: 1,
                    view: std::sync::Arc::new(GameView {
                        player: Some(me),
                        turn: 5,
                        step: "PRECOMBAT_MAIN".into(),
                        players: vec![seat],
                        ..Default::default()
                    }),
                    kind: GameUpdate::View,
                    links: Vec::new(),
                });
                panel.stack_skip().is_some()
            })
        };
        assert_eq!(open(&mut lobby), [false, false]);
        for panel in &mut lobby.games {
            panel.action_queued(PlayerAction::NextTurnSkipStack);
            panel.action_sent(PlayerAction::NextTurnSkipStack);
        }
        lobby.end_session(&context, None);
        // A connection that failed has no games.
        lobby.end_session(&context, None);
        assert_eq!(open(&mut lobby), [true, true]);
        lobby.games[0].action_sent(PlayerAction::CancelSkip);
        lobby.end_session(&context, None);
        assert_eq!(open(&mut lobby), [false, true]);
    }

    #[test]
    fn a_deck_deleted_in_decks_leaves_the_forms() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        for name in ["Burn", "Elves", "Tron"] {
            let deck =
                Deck::parse(&format!("NAME:{name}\n4 [M10:146] Lightning Bolt\n"), "x").unwrap();
            store.save_deck(&deck, None).unwrap();
        }
        let picker = |selected: usize| {
            let mut decks = DeckPicker::new(&store).unwrap();
            decks.selected = selected;
            decks
        };
        let mode = crate::lobby::Mode {
            name: "Two Player Duel".into(),
            min_seats: 2,
            max_seats: 3,
            use_attack: false,
            use_range: false,
        };
        let computer = |deck_index| ComputerDraft {
            kind: crate::lobby::ComputerKind::Mad,
            skill: 1,
            deck_index,
        };
        let names = |decks: &DeckPicker| -> Vec<String> {
            decks.decks.iter().map(|deck| deck.name.clone()).collect()
        };
        let mut options = default_match(&mode, "Constructed - Vintage".into());
        options.rules.emblem_decks = ["Elves".into(), "Burn".into()];
        lobby.dialog = Some(Dialog::Create {
            options,
            decks: picker(2),
            computers: vec![computer(1), computer(2), computer(0)],
        });
        // Remembered for next time, with Elves as an emblem deck.
        let remembered = crate::lobby::MatchDraft {
            emblem_decks: ["Burn".into(), "Elves".into()],
            ..Default::default()
        };
        store.save_setting(MATCH_DRAFT, &remembered).unwrap();
        store.save_setting(MATCH_CONFIGS[1], &remembered).unwrap();
        lobby.submitted = Some(Dialog::Join {
            table: ready(Uuid::from_u128(1)).table,
            password: String::new(),
            decks: picker(1),
        });
        let elves = DeckPicker::new(&store).unwrap().decks[1].id.clone();
        store.delete_deck(&elves).unwrap();
        lobby.forget_deck(&store, &elves, "Elves");
        let Some(Dialog::Create {
            decks,
            computers,
            options,
        }) = &lobby.dialog
        else {
            panic!("the form stays open");
        };
        assert_eq!(names(decks), ["Burn", "Tron"]);
        assert_eq!(decks.decks[decks.selected].name, "Tron", "still your deck");
        let theirs: Vec<usize> = computers.iter().map(|seat| seat.deck_index).collect();
        assert_eq!(
            theirs,
            [0, 1, 0],
            "Elves goes to the first; Tron stays Tron"
        );
        assert_eq!(
            options.rules.emblem_decks,
            [String::new(), "Burn".into()],
            "no longer an emblem deck (Codex, review of 7b156df)"
        );
        for key in [MATCH_DRAFT, MATCH_CONFIGS[1]] {
            let remembered: crate::lobby::MatchDraft = store.setting(key).unwrap().unwrap();
            assert_eq!(
                remembered.emblem_decks,
                ["Burn".to_owned(), String::new()],
                "{key}"
            );
        }
        let Some(Dialog::Join { decks, .. }) = &lobby.submitted else {
            panic!("the sent form is kept");
        };
        assert_eq!(names(decks), ["Burn", "Tron"]);
        assert_eq!(decks.selected, 0);
    }

    #[test]
    fn the_play_deck_list_reads_the_decks_folder_each_time_it_opens() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let decks = directory.path().join("decks");
        std::fs::create_dir_all(&decks).unwrap();
        let copy = |name: &str| {
            std::fs::write(
                decks.join(format!("{name}.dck")),
                format!("NAME:{name}\n4 [M10:146] Lightning Bolt\n"),
            )
            .unwrap();
        };
        let (mut play_deck, mut play_decks, mut notice) = (None, Vec::new(), Held::default());
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 500.0));
        let mut pass = |events: Vec<egui::Event>, play_decks: &mut Vec<DeckSummary>| {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        play_deck_choice(ui, &store, &mut play_deck, play_decks, &mut notice);
                    });
                },
            );
            context.viewport(|viewport| {
                viewport
                    .prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, widgets)| widgets.iter())
                    .filter(|widget| widget.sense.senses_click())
                    .map(|widget| widget.rect)
                    .min_by(|a, b| a.top().total_cmp(&b.top()))
            })
        };
        pass(Vec::new(), &mut play_decks);
        let at = pass(Vec::new(), &mut play_decks).unwrap().center();
        let click = vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let names = |decks: &[DeckSummary]| -> Vec<String> {
            decks.iter().map(|deck| deck.name.clone()).collect()
        };
        copy("Burn");
        pass(click.clone(), &mut play_decks);
        assert_eq!(names(&play_decks), ["Burn"], "read as it opens");
        copy("Elves");
        pass(Vec::new(), &mut play_decks);
        assert_eq!(names(&play_decks), ["Burn"], "not read while open");
        // Closed with Escape and opened again in the very next pass (Codex, review of 35a74d4).
        pass(vec![escape(true), escape(false)], &mut play_decks);
        pass(click, &mut play_decks);
        assert_eq!(names(&play_decks), ["Burn", "Elves"]);
    }

    #[test]
    fn play_vs_computer_with_no_deck_chosen_plays_the_deck_open_in_decks() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let save = |name: &str| {
            let deck =
                Deck::parse(&format!("NAME:{name}\n4 [M10:146] Lightning Bolt\n"), "x").unwrap();
            store.save_deck(&deck, None).unwrap().0
        };
        let (last_table, open) = (save("Last table"), save("Open in Decks"));
        store.save_setting(TABLE_DECK, &Some(&last_table)).unwrap();
        store.open_deck(&open).unwrap();
        let snapshot = LobbySnapshot {
            tables: Vec::new(),
            game_modes: vec![crate::lobby::Mode {
                name: "Two Player Duel".into(),
                min_seats: 2,
                max_seats: 2,
                use_attack: false,
                use_range: false,
            }],
            tournament_modes: Vec::new(),
            cubes: Vec::new(),
            deck_formats: vec!["Constructed - Vintage".into()],
            computer_kinds: vec![crate::lobby::ComputerKind::Mad],
            draft_bot_available: false,
            test_mode: false,
        };
        // The lobby is told which deck Decks has open, saved.
        let (_, mut lobby) = lobby();
        lobby.set_open_deck(Some(&open));
        let Request::Create(_, deck) =
            quick_match(&snapshot, &store, lobby.quick_deck(), Vec::new()).unwrap()
        else {
            panic!("not a new match");
        };
        assert_eq!(deck.name, "Open in Decks");
        // With a new deck open in Decks, not saved, Play asks rather than playing the deck
        // opened last (Fable, review of 7b156df) or the last table's (Codex, review of da4703f).
        lobby.set_open_deck(None);
        let Err(error) = quick_match(&snapshot, &store, lobby.quick_deck(), Vec::new()) else {
            panic!("played another deck");
        };
        assert!(format!("{error:#}").contains("isn't saved"), "{error:#}");
        // A deck chosen beside the button plays, and one gone since asks.
        lobby.play_deck = Some(last_table.clone());
        assert_eq!(lobby.quick_deck(), Some(last_table.as_str()));
        store.delete_deck(&open).unwrap();
        let Err(error) = quick_match(&snapshot, &store, Some(&open), Vec::new()) else {
            panic!("played another deck");
        };
        assert!(
            format!("{error:#}").contains("no longer saved"),
            "{error:#}"
        );
        let Request::Create(_, deck) =
            quick_match(&snapshot, &store, Some(&last_table), Vec::new()).unwrap()
        else {
            panic!("not a new match");
        };
        assert_eq!(deck.name, "Last table");
    }

    #[test]
    fn reconnect_keeps_the_selected_limited_sideboard_over_a_replayed_game() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        let open = |n| Event::OpenTournament {
            start: crate::tournament::TournamentStart {
                id: id(n),
                table: id(n + 10),
                player: Some(id(n + 20)),
            },
            chat_enabled: false,
        };
        let other = crate::game::StartedGame {
            game: id(50),
            table: id(31),
            player: Some(id(21)),
            parent_table: Some(id(11)),
        };
        lobby.on_tournament_event(&store, open(1));
        lobby.on_tournament_event(&store, open(2));
        lobby.open_game(other, false, None, None);
        lobby.on_tournament_event(
            &store,
            Event::LimitedBuild {
                tournament: id(2),
                table: id(32),
                deadline: Instant::now() + Duration::from_secs(90),
                deck: Deck::new("Pool".into()),
                sideboarding: true,
            },
        );
        assert!(lobby.tournament_in_front());
        lobby.connection_lost("Disconnected".into());
        lobby.on_tournament_event(&store, open(2));
        lobby.on_tournament_event(&store, open(1));
        assert!(lobby.tournament_in_front());
        lobby.open_game(other, false, None, None);
        lobby.on_event(&egui::Context::default(), &store, Event::Reconnected);
        assert!(lobby.tournament_in_front());
        assert_eq!(lobby.selected_tournament, Some(id(2)));
        lobby.open_game(
            crate::game::StartedGame {
                game: id(51),
                table: id(32),
                player: Some(id(22)),
                parent_table: Some(id(12)),
            },
            false,
            None,
            None,
        );
        assert!(!lobby.tournament_in_front());
        assert_eq!(lobby.current, Some(id(51)));
    }

    #[test]
    fn limited_sideboards_close_by_table_even_without_a_game_panel() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        for n in [1, 2] {
            lobby
                .tournaments
                .push(TournamentScreen::new(crate::tournament::TournamentStart {
                    id: id(n),
                    table: id(n + 10),
                    player: Some(id(n + 20)),
                }));
            lobby.on_tournament_event(
                &store,
                Event::LimitedBuild {
                    tournament: id(n),
                    table: id(n + 30),
                    deadline: Instant::now(),
                    deck: Deck::new("Pool".into()),
                    sideboarding: true,
                },
            );
        }
        lobby.open_game(
            crate::game::StartedGame {
                game: id(50),
                table: id(51),
                player: None,
                parent_table: Some(id(11)),
            },
            false,
            None,
            None,
        );
        assert!(lobby.tournaments.iter().all(|e| e.limited.is_some()));
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::LimitedClosed(id(31)),
        );
        assert!(lobby.tournaments[0].limited.is_none());
        assert!(lobby.tournaments[1].limited.is_some());
        lobby.open_game(
            crate::game::StartedGame {
                game: id(60),
                table: id(61),
                player: Some(id(62)),
                parent_table: Some(id(12)),
            },
            false,
            None,
            None,
        );
        assert!(lobby.tournaments[1].limited.is_none(), "next round");
    }

    #[test]
    fn final_standings_replace_a_pending_limited_editor_without_tournament_over() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        lobby
            .tournaments
            .push(TournamentScreen::new(crate::tournament::TournamentStart {
                id: id(1),
                table: id(2),
                player: Some(id(3)),
            }));
        lobby.on_tournament_event(
            &store,
            Event::LimitedBuild {
                tournament: id(1),
                table: id(4),
                deadline: Instant::now(),
                deck: Deck::new("Pool".into()),
                sideboarding: true,
            },
        );
        lobby.on_tournament_event(&store, Event::LimitedSubmitted(id(4)));
        lobby.busy = true;
        let standings = |state| {
            Event::TournamentView(crate::tournament::TournamentView::for_test(id(1), state))
        };
        lobby.on_tournament_event(&store, standings("Dueling"));
        assert_eq!(lobby.tournament_page(), "tournament-deck");
        assert!(lobby.busy);
        lobby.on_tournament_event(&store, standings("Finished"));
        assert!(!lobby.busy);
        assert!(lobby.tournaments[0].finished("Guest"));
        assert!(!lobby.tournaments[0].in_activity());
        assert_eq!(lobby.tournament_page(), "tournament-screen");
    }

    #[test]
    fn two_tournaments_keep_independent_drafts_chat_and_results() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let id = Uuid::from_u128;
        for n in [10, 20] {
            lobby.on_tournament_event(
                &store,
                Event::OpenTournament {
                    start: crate::tournament::TournamentStart {
                        id: id(n),
                        table: id(n + 1),
                        player: Some(id(n + 2)),
                    },
                    chat_enabled: true,
                },
            );
            lobby.on_tournament_event(
                &store,
                Event::OpenDraft(crate::tournament::DraftStart {
                    id: id(n + 3),
                    table: id(n + 1),
                    player: id(n + 2),
                }),
            );
        }
        assert_eq!(lobby.selected_tournament, Some(id(20)));
        assert_eq!(lobby.standings_for(Some(id(11))), Some(id(10)));
        assert_eq!(lobby.standings_for(Some(id(21))), Some(id(20)));
        assert_eq!(lobby.standings_for(Some(id(31))), None);
        assert_eq!(lobby.standings_for(None), Some(id(20)));
        let chat = &mut lobby.tournaments[0].chat.outbox;
        chat.draft = "first".into();
        chat.submit();
        assert_eq!(chat.take_next().as_deref(), Some("first"));
        chat.draft = "new".into();
        lobby.tournaments[1].chat.outbox.draft = "second".into();
        lobby.on_tournament_event(&store, Event::TournamentChatSent(id(10)));
        assert_eq!(lobby.tournaments[0].chat.outbox.draft, "new");
        assert_eq!(lobby.tournaments[1].chat.outbox.draft, "second");
        lobby.on_tournament_event(&store, Event::DraftOver(id(13)));
        assert!(lobby.tournaments[0].draft.is_none());
        assert!(lobby.tournaments[1].draft.is_some());
        lobby.on_tournament_event(&store, Event::TournamentOver(id(10), "done".into()));
        lobby.on_tournament_event(&store, Event::TournamentClosed(id(10)));
        assert_eq!(lobby.selected_tournament, Some(id(20)));
        assert_eq!(lobby.tournaments.len(), 1);
        assert!(lobby.tournaments[0].result.is_none());
        assert_eq!(lobby.tournament_page(), "tournament-draft");
    }

    #[test]
    fn tables_beside_a_tournament_can_be_brought_in_front() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        let tournament = Uuid::from_u128(10);
        let mut screen = TournamentScreen::new(crate::tournament::TournamentStart {
            table: tournament,
            id: Uuid::from_u128(11),
            player: Some(Uuid::from_u128(12)),
        });
        screen.draft = Some(crate::tournament_ui::DraftScreen::new(
            crate::tournament::DraftStart {
                table: tournament,
                id: Uuid::from_u128(13),
                player: Uuid::from_u128(12),
            },
            None,
        ));
        lobby.selected_tournament = Some(screen.start.id);
        lobby.tournaments.push(screen);
        lobby.show_tournament = true;
        assert!(lobby.tournament_in_front());
        // A waiting room beside it, chosen by its tab, takes the screen.
        let table = Uuid::from_u128(20);
        lobby.joined(seat(table), true, false);
        lobby.current = None;
        lobby.show_tournament = false;
        lobby.shown_table = Some(table);
        assert!(!lobby.tournament_in_front(), "the chosen waiting room");
        // A match's sideboarding beside it: the draft's clock runs, so its tab wins.
        lobby.shown_table = None;
        lobby.sideboards.push(Sideboard {
            game: Uuid::from_u128(30),
            original: crate::deck::Deck::new("Match".into()),
            deck: crate::deck::Deck::new("Match".into()),
            deadline: Instant::now(),
            submitted: false,
            attention: true,
            pictures: true,
            needs: [f32::INFINITY; 2],
            details: Default::default(),
        });
        lobby.show_tournament = true;
        assert!(lobby.tournament_in_front(), "the draft over the sideboard");
        lobby.show_tournament = false;
        lobby.current = Some(Uuid::from_u128(30));
        assert!(
            !lobby.tournament_in_front(),
            "the match's tab shows its sideboard"
        );
        // Out of the draft, the tournament's own sideboarding comes first, as before.
        lobby.tournaments.first_mut().unwrap().draft = None;
        lobby.show_tournament = true;
        assert!(!lobby.tournament_in_front());
        // A spectator view that didn't open leaves your tournament as it is.
        lobby.sideboards.clear();
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Returned {
                message: None,
                tournament_gone: false,
            },
        );
        assert!(!lobby.tournaments.is_empty());
        lobby.on_event(
            &egui::Context::default(),
            &store,
            Event::Returned {
                message: None,
                tournament_gone: true,
            },
        );
        assert!(lobby.tournaments.is_empty());
    }

    #[test]
    fn another_tables_match_leaves_the_draft_open() {
        let (_directory, mut lobby) = lobby();
        let tournament = Uuid::from_u128(10);
        let mut screen = TournamentScreen::new(crate::tournament::TournamentStart {
            table: tournament,
            id: Uuid::from_u128(11),
            player: Some(Uuid::from_u128(12)),
        });
        screen.draft = Some(crate::tournament_ui::DraftScreen::new(
            crate::tournament::DraftStart {
                table: tournament,
                id: Uuid::from_u128(13),
                player: Uuid::from_u128(12),
            },
            None,
        ));
        lobby.selected_tournament = Some(screen.start.id);
        lobby.tournaments.push(screen);
        let start = |table: u128, parent: Option<Uuid>, game: u128| crate::game::StartedGame {
            table: Uuid::from_u128(table),
            parent_table: parent,
            game: Uuid::from_u128(game),
            player: Some(Uuid::from_u128(12)),
        };
        lobby.open_game(
            start(20, None, 21),
            false,
            None,
            Some(Deck::new("Other".into())),
        );
        assert!(
            lobby
                .tournaments
                .first()
                .is_some_and(|event| event.draft.is_some()),
            "another table's match"
        );
        lobby.open_game(
            start(30, Some(tournament), 31),
            false,
            None,
            Some(Deck::new("Draft".into())),
        );
        assert_eq!(lobby.games[0].submitted_deck(), Some("Other"));
        assert_eq!(lobby.games[1].submitted_deck(), Some("Draft"));
        assert!(
            lobby
                .tournaments
                .first()
                .is_some_and(|event| event.draft.is_none()),
            "the tournament's own match"
        );
    }
}

#[cfg(test)]
mod leaving_tests {
    use super::*;

    #[test]
    fn the_tables_sort_by_any_column_either_way() {
        let table = |name: &str, created: i64, skill: &str| crate::lobby::Table {
            id: Uuid::nil(),
            tournament: false,
            limited: false,
            passworded: false,
            spectators: true,
            controller: name.into(),
            name: name.into(),
            state: "WAITING".into(),
            occupied_seats: 1,
            total_seats: 2,
            game_mode: "Two Player Duel".into(),
            deck_format: "Constructed - Modern".into(),
            rated: false,
            skill: skill.into(),
            quit_ratio: "100".into(),
            minimum_rating: "0".into(),
            info: String::new(),
            info_full: String::new(),
            state_text: String::new(),
            created: Some(created),
        };
        let (a, b, c) = (
            table("alpha", 3, "SERIOUS"),
            table("Bravo", 1, "BEGINNER"),
            table("charlie", 2, "CASUAL"),
        );
        let names = |sort: TableSort, reversed: bool| {
            let mut tables = vec![&a, &b, &c];
            sort.apply(&mut tables, reversed);
            tables.iter().map(|t| t.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(
            names(TableSort::Server, true),
            ["alpha", "Bravo", "charlie"]
        );
        assert_eq!(names(TableSort::Name, false), ["alpha", "Bravo", "charlie"]);
        assert_eq!(names(TableSort::Name, true), ["charlie", "Bravo", "alpha"]);
        assert_eq!(
            names(TableSort::Created, false),
            ["alpha", "charlie", "Bravo"]
        );
        assert_eq!(
            names(TableSort::Skill, false),
            ["Bravo", "charlie", "alpha"]
        );
    }

    #[test]
    fn the_account_email_is_kept_by_server_host() {
        assert_eq!(email_key(" XMage.example.org:17171 "), "xmage.example.org");
        assert_eq!(email_key("xmage.example.org"), "xmage.example.org");
        assert_eq!(email_key("[::1]:17171"), "[::1]");
        assert_eq!(email_key("::1"), "::1");
    }

    #[test]
    fn a_server_address_gets_the_stock_port_and_checks() {
        assert_eq!(
            server_address(" xmage.example.org ").unwrap(),
            "xmage.example.org:17171"
        );
        assert_eq!(server_address("10.0.0.5:17200").unwrap(), "10.0.0.5:17200");
        assert_eq!(server_address("[::1]").unwrap(), "[::1]:17171");
        assert_eq!(server_address("[::1]:17171").unwrap(), "[::1]:17171");
        let error = |address: &str| server_address(address).unwrap_err().to_string();
        assert_eq!(error("  "), "Please provide a server address");
        assert_eq!(error("host:"), "Please provide a port number");
        assert_eq!(error("host:0"), "Invalid port number");
        assert_eq!(error("host:70000"), "Invalid port number");
        assert_eq!(error("host:abc"), "Invalid port number");
    }

    #[test]
    fn leaving_with_tables_asks_and_wait_for_me_keeps_the_session() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut lobby = Lobby::new(&store).unwrap();
        let (session, events, requests) = Session::detached();
        lobby.sign_in_detached(session, "xmage.example.org:17171", "Edvin");
        let context = egui::Context::default();
        // Nothing open: Disconnect ends the connection at once, quitting it all.
        lobby.ask_leave(&context, Leaving::Disconnect);
        assert!(lobby.leaving.is_none());
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: false })
        ));
        lobby.disconnecting = false;
        // A table open: the stock confirm.
        lobby.joined(
            JoinedTable {
                room: Uuid::nil(),
                table: Uuid::from_u128(1),
                message_id: 1,
                tournament: false,
            },
            true,
            false,
        );
        assert_eq!(lobby.active_tables(), 1);
        lobby.ask_leave(&context, Leaving::Exit);
        assert_eq!(lobby.leaving, Some(Leaving::Exit));
        assert!(
            requests.try_recv().is_err(),
            "nothing sent before the answer"
        );
        // Wait for me.
        lobby.leaving = None;
        lobby.close_after_disconnect = true;
        lobby.end_connection(&context, true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Disconnect { keep_games: true })
        ));
        lobby.ask_leave(&context, Leaving::Exit);
        assert!(lobby.leaving.is_none() && lobby.close_after_disconnect);
        assert!(requests.try_recv().is_err() && !lobby.forget_session);
        // The session XMage gave is kept for the next start, and only a full quit forgets it.
        events.send(Event::Session("session-1".into())).unwrap();
        lobby.poll(&context, &store);
        let kept: std::collections::BTreeMap<String, String> =
            store.setting(RESTORE_SESSIONS).unwrap().unwrap();
        assert_eq!(
            kept.get(&restore_key("XMage.example.org:17171", "edvin")),
            Some(&"session-1".to_owned())
        );
        events.send(Event::Ended(None)).unwrap();
        lobby.poll(&context, &store);
        assert!(lobby.session.is_none());
        let kept: std::collections::BTreeMap<String, String> =
            store.setting(RESTORE_SESSIONS).unwrap().unwrap();
        assert_eq!(kept.len(), 1, "Wait for me keeps it");
        let (session, events, _requests) = Session::detached();
        lobby.sign_in_detached(session, "xmage.example.org:17171", "Edvin");
        lobby.end_connection(&context, false);
        events.send(Event::Ended(None)).unwrap();
        lobby.poll(&context, &store);
        let kept: std::collections::BTreeMap<String, String> =
            store.setting(RESTORE_SESSIONS).unwrap().unwrap();
        assert!(kept.is_empty(), "a full quit forgets it");
    }
}
