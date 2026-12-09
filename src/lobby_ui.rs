use anyhow::{Context, Result};
use eframe::egui::{self, RichText};
use std::collections::HashMap;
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
use crate::game_ui::{MatchAction, MatchPanel, MatchSession};
use crate::ignore::IgnoreList;
use crate::keys::Keymap;
use crate::lobby::{
    Attack, CLOCK_BUFFER, CLOCK_MINUTES, ComputerKind, ComputerSeat, FinishedMatch, LobbySnapshot,
    MULLIGANS, MatchDraft, MatchOptions, MatchRules, Range, RoomRoster, SKILL_LEVELS,
    TABLE_FILTERS, Table, TableFilter, WaitingTable,
};
use crate::lobby_session::{Event, Request, Session};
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
    /// The decks you sent to play with, by table, and the last one, so a game's choices can put
    /// your own cards first.
    decks: HashMap<Uuid, Deck>,
    last_deck: Option<Deck>,
    /// Every open game, played or watched, in the order they opened.
    games: Vec<MatchPanel>,
    /// Your record on this device by format, deck and opponents, read when Match history opens.
    record: Option<[Vec<(String, crate::catalogue::Tally)>; 3]>,
    /// The replay file being chosen with Open replay…, while its dialog is open.
    replay_file: Option<crate::native_file::Pending>,
    /// The game on screen, or the lobby when none.
    current: Option<Uuid>,
    tournament: Option<TournamentScreen>,
    tournament_chat: RoomChat,
    show_tournament: bool,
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
    sideboard: Option<Sideboard>,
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
    only_open: bool,
    /// The stock lobby's table filters, saved on this device.
    table_filter: TableFilter,
    table_sort: TableSort,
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
    lobby_chat: RoomChat,
}

/// The table list's order, as the stock lobby's column sorting offers it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TableSort {
    /// The order the server lists them in.
    #[default]
    Server,
    /// Tables you can join first, then those you can watch.
    Open,
    Name,
    Format,
    Mode,
    /// Most open seats first.
    Seats,
}

impl TableSort {
    const ALL: [Self; 6] = [
        Self::Server,
        Self::Open,
        Self::Name,
        Self::Format,
        Self::Mode,
        Self::Seats,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Server => "Server order",
            Self::Open => "Open first",
            Self::Name => "Name",
            Self::Format => "Format",
            Self::Mode => "Game mode",
            Self::Seats => "Open seats",
        }
    }
}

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
struct RoomChat {
    ready: bool,
    messages: VecDeque<ChatEvent>,
    input: String,
    /// A message sent while the client waited for the server's answer to another request:
    /// it goes once that answer is in, so the box is never turned off under your typing.
    queued: Option<String>,
    /// The message out to the server; the box is cleared on its answer only while it still
    /// holds that text.
    in_flight: Option<String>,
    show_status: bool,
    /// Whether the start message is in, written before the first line the server sends, as
    /// the stock client's.
    started: bool,
}

impl RoomChat {
    /// Writes the chat's start message once, before its first line from the server.
    fn start(&mut self, text: String) {
        if self.started {
            return;
        }
        self.started = true;
        self.receive(ChatEvent {
            room: Uuid::nil(),
            message_id: i64::MIN,
            kind: "USER_INFO".into(),
            sender: String::new(),
            message: text,
            time: None,
            turn: None,
            colour: None,
            sound: None,
        });
    }

    /// The server took the message out: the box empties unless you have typed on.
    fn sent(&mut self) {
        if let Some(sent) = self.in_flight.take()
            && self.input.trim() == sent.trim()
        {
            self.input.clear();
        }
    }

    /// A reply from this device, such as to /ignore, shown without the server.
    fn reply(&mut self, text: String) {
        self.input.clear();
        let id = -(self.messages.len() as i64) - 1;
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
            .show(ui, |ui| {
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
        let send = ui
            .horizontal(|ui| {
                // Never turned off and always under the same id, so the keyboard stays in
                // the box while requests come and go.
                let mut field = egui::TextEdit::singleline(&mut self.input)
                    .id(egui::Id::new((id, "input")))
                    .char_limit(500)
                    .hint_text(placeholder);
                if fill {
                    // Across the frame, leaving room for Send.
                    field = field.desired_width(ui.available_width() - 84.0);
                }
                let input = ui.add(field);
                let enabled = !self.input.trim().is_empty();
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
            self.queued = Some(self.input.clone());
        }
        // Sent now, or once the server has answered a request still out.
        if busy {
            return None;
        }
        let message = self.queued.take()?;
        self.in_flight = Some(message.clone());
        Some(message)
    }
}

/// The least height the sideboard's two picture areas share, and its lists get: a small
/// window scrolls the page rather than squeeze them.
const PICTURES_LEAST: f32 = 340.0;
const LIST_LEAST: f32 = 200.0;

struct Sideboard {
    game: Uuid,
    original: Deck,
    deck: Deck,
    deadline: Instant,
    submitted: bool,
    /// Whether the deck and sideboard show as card pictures, as MTG Arena shows them, or as
    /// the stock lists.
    pictures: bool,
    details: crate::tournament_ui::CardDetails,
}

impl Sideboard {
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
            .show(ui, |ui| self.show_page(ui, view, busy, store, images))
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
            ui.label(format!("{seconds} seconds remaining"));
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
            // gives each area less, its pictures scrolling, never areas past the window.
            let title = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
            let used = ui.cursor().top() - top;
            let room = (view - used - 2.0 * (title + 4.0)).max(PICTURES_LEAST);
            for (zone, title, share, hint) in [
                (
                    Zone::Main,
                    "Main deck",
                    0.6_f32,
                    "Click to move a copy to the sideboard.",
                ),
                (
                    Zone::Sideboard,
                    "Sideboard",
                    0.4_f32,
                    "Click to move a copy to the main deck.",
                ),
            ] {
                ui.strong(format!("{title} · {}", self.deck.section(zone).total()));
                // Down only: the columns wrap into rows to the area's width.
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("match-sideboard-pictures", zone))
                    .auto_shrink([false, false])
                    .max_height(room * share)
                    .show(ui, |ui| {
                        let chosen = crate::tournament_ui::picture_columns(
                            ui,
                            ("match-sideboard-card", zone),
                            &self.deck.section(zone).entries,
                            "",
                            editing,
                            |_| Some(((), hint)),
                            store,
                            &mut self.details,
                            images,
                        );
                        if let Some((index, ())) = chosen {
                            move_card = Some((zone, index));
                        }
                    });
                ui.add_space(4.0);
            }
            if let Some((zone, index)) = move_card {
                self.deck.move_copy(zone, index)?;
            }
            return Ok(action);
        }
        let title = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let used = ui.cursor().top() - top;
        let room = (view - used - title).max(LIST_LEAST);
        ui.columns(2, |columns| {
            for (column, (zone, name, action)) in columns.iter_mut().zip([
                (Zone::Main, "Main deck", "To sideboard"),
                (Zone::Sideboard, "Sideboard", "To main deck"),
            ]) {
                let section = self.deck.section(zone);
                column.strong(format!("{name} · {}", section.total()));
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("match-sideboard", zone))
                    .max_height(room)
                    .show(column, |ui| {
                        for (index, entry) in section.entries.iter().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(format!("{} × {}", entry.quantity, entry.name))
                                    .on_hover_text(format!(
                                        "[{}:{}]",
                                        entry.set_code, entry.number
                                    ));
                                if ui.add_enabled(editing, egui::Button::new(action)).clicked() {
                                    move_card = Some((zone, index));
                                }
                            });
                        }
                    });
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
    /// Leave every open match and close the window.
    CloseWindow,
    CloseTournament,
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
        if !check.problems.is_empty() {
            label.on_hover_ui(|ui| {
                for problem in &check.problems {
                    ui.label(&problem.text);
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

/// The tournament chat's start message, the stock client's.
const TOURNAMENT_START_MESSAGE: &str = "On this panel you can see the players, their state and \
     the results of the games of the tournament. Also you can chat with the competitors of the \
     tournament.";

/// The setting key of the deck Play vs computer uses.
const PLAY_DECK: &str = "play-deck";

/// A deck format list with a search field, since servers offer dozens of formats.
fn format_choice(ui: &mut egui::Ui, id: &str, selected: &mut String, formats: &[String]) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected.as_str())
        .width(300.0)
        .height(340.0)
        .show_ui(ui, |ui| {
            let search_id = egui::Id::new((id, "search"));
            let mut search = ui
                .data_mut(|data| data.get_temp::<String>(search_id))
                .unwrap_or_default();
            let field = ui.add(
                egui::TextEdit::singleline(&mut search)
                    .hint_text("Find a format")
                    .desired_width(280.0),
            );
            if !field.has_focus() && search.is_empty() {
                field.request_focus();
            }
            let needle = search.to_lowercase();
            for format in formats
                .iter()
                .filter(|format| needle.is_empty() || format.to_lowercase().contains(&needle))
            {
                ui.selectable_value(selected, format.clone(), format);
            }
            ui.data_mut(|data| data.insert_temp(search_id, search));
        });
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
    egui::ComboBox::from_id_salt("lobby-deck")
        .selected_text(name)
        .width(235.0)
        .show_ui(ui, |ui| {
            for (index, deck) in decks.iter().enumerate() {
                ui.selectable_value(selected, index, &deck.name);
            }
        });
}

impl Lobby {
    pub fn new(store: &Store) -> Result<Self> {
        let profiles = store.server_profiles()?;
        let last = profiles.first();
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
            decks: HashMap::new(),
            last_deck: None,
            games: Vec::new(),
            replay_file: None,
            record: None,
            current: None,
            tournament: None,
            tournament_chat: RoomChat::default(),
            show_tournament: false,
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
            sideboard: None,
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
            only_open: false,
            table_filter: store.setting(TABLE_FILTERS_SETTING)?.unwrap_or_default(),
            table_sort: TableSort::default(),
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
            lobby_chat: RoomChat::default(),
        })
    }

    /// Plays the stock "feedback needed" sound for a game that asks you something while it
    /// isn't in front of you: another tab, another screen, or another window. When the window
    /// isn't in front, its taskbar entry also asks for attention, as MTG Arena's does.
    pub fn sound_attention(&mut self, context: &egui::Context, in_front: bool, focused: bool) {
        for panel in &mut self.games {
            if panel.take_attention() && !(in_front && self.current == Some(panel.game())) {
                crate::sounds::play(crate::sounds::Sound::FeedbackNeeded);
                if !focused {
                    context.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            }
        }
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
    /// The lobby chat's start message, as the stock client's: where pictures come from, the
    /// server's command list, your ignore list here and the profanity filter.
    fn lobby_start_message(&self) -> String {
        let server = self.server.trim();
        let me = match self.guest.trim() {
            "" => "yourName",
            name => name,
        };
        let ignored = self.ignore.names(server).count();
        format!(
            "Download card pictures with \"Download pictures…\" on the Card catalogue screen; \
             set symbols come with the catalogue.\
             \n\\list - the server's list of chat commands.\
             \nYour ignore list on {server}: {ignored}\
             \n/ignore - shows your ignore list on this server.\
             \n/ignore name - adds them: they can't chat to you or join your new tables.\
             \n/unignore name - takes them off your ignore list on this server.\
             \nType \\w {me} profanity 0 (or 1 or 2) to turn the profanity filter off or on."
        )
    }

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
        let server = self.server.trim().to_owned();
        let guest = self.guest.trim().to_owned();
        validate_login_name(&guest)?;
        self.session = Some(Session::start(
            context.clone(),
            server,
            guest,
            std::mem::take(&mut self.password),
            self.preferences,
        )?);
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
        self.lobby_chat = RoomChat::default();
        self.page = LobbyPage::Tables;
        self.waiting.clear();
        self.shown_table = None;
        self.games.clear();
        self.current = None;
        self.tournament = None;
        self.tournament_chat = RoomChat::default();
        self.show_tournament = false;
        self.sideboard = None;
        self.leave_match = None;
        self.dialog = None;
        self.submitted = None;
        self.busy = false;
        self.disconnecting = false;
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
            if self.reconnect.is_none()
                && self
                    .tournament
                    .as_ref()
                    .is_some_and(|event| event.start.player.is_some() && event.result.is_none())
            {
                self.leave_match = Some(LeaveMatch::CloseTournament);
            } else if !self.games.is_empty() && self.reconnect.is_none() {
                self.leave_match = Some(LeaveMatch::CloseWindow);
            } else {
                self.close_after_disconnect = true;
                self.disconnect(context);
            }
        }
    }

    fn disconnect(&mut self, context: &egui::Context) {
        if self.disconnecting {
            return;
        }
        self.dialog = None;
        self.disconnecting = true;
        if let Err(error) = self.request(Request::Disconnect) {
            self.end_session(context, Some(format!("{error:#}")));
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
            Event::ConnectionLost(message) => self.connection_lost(message),
            Event::Reconnected => {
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
                    let start = self.lobby_start_message();
                    self.lobby_chat.start(start);
                    self.lobby_chat.receive(event);
                }
            }
            Event::LobbyChatSent => {
                self.busy = false;
                self.lobby_chat.sent();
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
                    waiting.chat.sent();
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
                self.busy = false;
            }
            Event::History(history) => {
                self.history = Some(history);
                self.busy = false;
            }
            Event::Joined {
                seat,
                owner,
                chat_enabled,
            } => self.joined(seat, owner, chat_enabled),
            Event::Seats(details) => self.seats(details),
            event @ (Event::OpenTournament { .. }
            | Event::TournamentView(_)
            | Event::TournamentChat(_)
            | Event::TournamentChatSent
            | Event::TournamentOver(_)
            | Event::OpenDraft(_)
            | Event::DraftProgress { .. }
            | Event::DraftPicked { .. }
            | Event::DraftOver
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
            Event::Returned(message) => {
                // Back in the lobby from a tournament or a spectator view; open games and
                // the tables you wait at stay.
                self.tournament = None;
                self.tournament_chat = RoomChat::default();
                self.show_tournament = false;
                // A match still open keeps its sideboarding (one restored beside a tournament
                // that wasn't).
                if !self.sideboard.as_ref().is_some_and(|sideboard| {
                    self.games
                        .iter()
                        .any(|panel| panel.game() == sideboard.game)
                }) {
                    self.sideboard = None;
                }
                self.leave_match = None;
                self.busy = false;
                self.notice.put(message.map(|message| (message, false)));
                if self.close_after_disconnect {
                    self.disconnect(context);
                }
            }
            Event::Rejected(message) => {
                self.busy = false;
                self.close_after_disconnect = false;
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
            Event::Ended(error) => self.end_session(context, error),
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
        let waiting = Waiting {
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
            Some(index) => self.waiting[index] = waiting,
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
        let taken =
            |table: &WaitingTable| table.players.iter().filter(|seat| seat.is_some()).count();
        let before = waiting.details.as_ref().map_or(0, taken);
        if let Some(sound) =
            crate::sounds::Sound::of_seats(before, taken(&details), details.players.len())
        {
            crate::sounds::play(sound);
        }
        let ready = details.table.state == "READY TO START";
        let table = details.table.id;
        waiting.details = Some(details);
        if quick_start && waiting.owner && ready {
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
                if self
                    .tournament
                    .as_ref()
                    .is_none_or(|event| event.start.id != start.id)
                {
                    self.tournament = Some(TournamentScreen::new(start));
                    self.tournament_chat = RoomChat::default();
                }
                self.tournament_chat.ready = chat_enabled;
                self.show_tournament = self.current.is_none();
                self.busy = false;
                self.notice.clear();
            }
            Event::TournamentView(view) => {
                if let Some(event) = self
                    .tournament
                    .as_mut()
                    .filter(|event| event.start.id == view.id)
                {
                    event.view = Some(view);
                }
            }
            Event::TournamentChat(event) => {
                if self.heard(store, &event) {
                    self.tournament_chat
                        .start(TOURNAMENT_START_MESSAGE.to_owned());
                    self.tournament_chat.receive(event);
                }
            }
            Event::TournamentChatSent => {
                self.busy = false;
                self.tournament_chat.sent();
            }
            Event::TournamentOver(result) => {
                if let Some(event) = &mut self.tournament {
                    event.result = Some(result);
                    event.draft = None;
                    event.limited = None;
                    self.show_tournament = true;
                    self.busy = false;
                }
            }
            Event::OpenDraft(start) => self.open_draft(store, start),
            Event::DraftProgress { view, deadline } => {
                if let Some(draft) = self
                    .tournament
                    .as_mut()
                    .and_then(|event| event.draft.as_mut())
                {
                    draft.update(view, deadline, store);
                }
            }
            Event::DraftPicked { position, picks } => {
                if let Some(draft) = self
                    .tournament
                    .as_mut()
                    .and_then(|event| event.draft.as_mut())
                {
                    draft.picked(position, picks);
                }
                self.busy = false;
            }
            Event::DraftOver => {
                if let Some(event) = &mut self.tournament {
                    event.draft = None;
                }
                self.busy = false;
            }
            Event::LimitedBuild {
                table,
                deadline,
                deck,
                sideboarding,
            } => {
                if let Some(event) = &mut self.tournament {
                    event.draft = None;
                    event.limited = Some(LimitedEditor::new(
                        table,
                        deadline,
                        deck,
                        sideboarding,
                        store,
                    ));
                    self.show_tournament = true;
                    self.busy = false;
                }
            }
            Event::LimitedSubmitted(table) => {
                if let Some(editor) = self
                    .tournament
                    .as_mut()
                    .and_then(|event| event.limited.as_mut())
                    .filter(|editor| editor.table == table)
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
        let Some(event) = &mut self.tournament else {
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
        event.draft = Some(DraftScreen::new(start, log));
        self.show_tournament = true;
        self.busy = false;
    }

    /// A game's events: it opens and closes, its views, answers, chat, result and
    /// sideboarding.
    fn on_game_event(&mut self, context: &egui::Context, store: &Store, event: Event) {
        match event {
            Event::GameClosed {
                game,
                to_tournament,
            } => self.game_closed(context, game, to_tournament),
            Event::OpenGame {
                start,
                chat_enabled,
                title,
            } => self.open_game(start, chat_enabled, title),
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
                if let Some(panel) = self.panel(result.game) {
                    // Every game you play is kept for your record on this device.
                    let record = panel.game_record(&result);
                    panel.receive_result(result);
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
                    panel.chat_sent();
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
                crate::tournament_ui::name_printings(&mut deck, store);
                self.sideboard = Some(Sideboard {
                    game,
                    original: deck.clone(),
                    deck,
                    deadline,
                    submitted: false,
                    pictures: true,
                    details: Default::default(),
                });
            }
            Event::SideboardSubmitted(game) => {
                self.busy = false;
                if let Some(sideboard) = self
                    .sideboard
                    .as_mut()
                    .filter(|sideboard| sideboard.game == game)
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
    fn game_closed(&mut self, context: &egui::Context, game: Uuid, to_tournament: bool) {
        self.games.retain(|panel| panel.game() != game);
        if self.current == Some(game) {
            self.current = self.games.last().map(MatchPanel::game);
        }
        if self
            .sideboard
            .as_ref()
            .is_some_and(|sideboard| sideboard.game == game)
        {
            self.sideboard = None;
        }
        if matches!(self.leave_match, Some(LeaveMatch::Game(leaving)) if leaving == game) {
            self.leave_match = None;
        }
        if to_tournament && self.tournament.is_some() {
            self.show_tournament = true;
        }
        self.busy = false;
        if self.close_after_disconnect && self.games.is_empty() {
            self.disconnect(context);
        }
    }

    /// A game opens in front, taking the place of its match's finished game, with its table's
    /// format and name and the deck you joined with.
    fn open_game(
        &mut self,
        start: crate::game::StartedGame,
        chat_enabled: bool,
        title: Option<String>,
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
                self.tournament
                    .as_ref()
                    .map_or("Match", TournamentScreen::title)
                    .to_owned()
            });
        let mut panel = MatchPanel::new(start, title, chat_enabled);
        panel.set_format(format.unwrap_or_default());
        if start.player.is_some() {
            panel.set_deck(
                self.decks
                    .get(&start.table)
                    .or(self.last_deck.as_ref())
                    .cloned(),
            );
        }
        match previous {
            Some(index) => self.games[index] = panel,
            None => self.games.push(panel),
        }
        self.current = Some(start.game);
        // The tournament's own match ends its draft and deck building; another table's leaves
        // them as they are.
        if let Some(event) = &mut self.tournament
            && Some(event.start.table) == start.parent_table
        {
            event.limited = None;
            event.draft = None;
        }
        self.show_tournament = false;
        if self
            .sideboard
            .as_ref()
            .is_some_and(|sideboard| sideboard.game == start.game || previous.is_some())
        {
            self.sideboard = None;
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

    fn panel(&mut self, game: Uuid) -> Option<&mut MatchPanel> {
        self.games.iter_mut().find(|panel| panel.game() == game)
    }

    /// The lobby (or tournament) and every open game, as tabs. A game waiting for your answer
    /// is marked, so a prompt in a game you aren't looking at isn't missed.
    fn game_tabs(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let mut room = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let home = if self.tournament.is_some() {
                "Tournament"
            } else {
                "Lobby"
            };
            let shown_room = self.current.is_none() && !self.show_tournament && self.waiting();
            let on_home = (self.current.is_none() || self.show_tournament) && !shown_room;
            if ui
                .add(egui::Button::new(home).selected(on_home).corner_radius(99))
                .clicked()
            {
                chosen = Some(None);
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
            for panel in &self.games {
                let mut label = panel.title().to_owned();
                if panel.watching() {
                    label.push_str(" · watching");
                }
                let mut text = RichText::new(label);
                if panel.waiting_for_you() {
                    text = text.color(theme::palette().warning);
                }
                let selected = !on_home && self.current == Some(panel.game());
                let tab = ui.add(egui::Button::new(text).selected(selected).corner_radius(99));
                let tab = if panel.waiting_for_you() {
                    tab.on_hover_text("XMage is waiting for your answer")
                } else {
                    tab
                };
                if tab.clicked() {
                    chosen = Some(Some(panel.game()));
                }
            }
        });
        ui.add_space(6.0);
        if let Some(table) = room {
            self.current = None;
            self.show_tournament = false;
            self.shown_table = Some(table);
        }
        match chosen {
            Some(None) => {
                self.current = None;
                self.shown_table = None;
                self.show_tournament = self.tournament.is_some();
            }
            Some(Some(game)) => {
                self.current = Some(game);
                self.show_tournament = false;
            }
            None => {}
        }
    }

    pub fn in_tournament(&self) -> bool {
        self.tournament.is_some()
    }

    fn run_action(&mut self, request: Request) -> bool {
        self.remember_deck(&request);
        match self.request(request) {
            Ok(()) => {
                self.busy = true;
                self.notice.clear();
                true
            }
            Err(error) => {
                self.report(error);
                false
            }
        }
    }

    /// Keeps the deck a request sits down or submits with, so the game it opens knows your
    /// deck (your cards first in choices, the Library tracker, your record's deck).
    fn remember_deck(&mut self, request: &Request) {
        match request {
            Request::Create(_, deck) | Request::CreateTournament(_, Some(deck)) => {
                self.last_deck = Some(deck.clone());
            }
            Request::Join { table, deck, .. }
            | Request::JoinTournament {
                table,
                deck: Some(deck),
                ..
            }
            | Request::SubmitLimitedDeck { table, deck, .. } => {
                self.decks.insert(*table, deck.clone());
                self.last_deck = Some(deck.clone());
            }
            Request::SubmitSideboard { game, deck } => {
                if let Some(panel) = self.games.iter_mut().find(|panel| panel.game() == *game) {
                    panel.set_deck(Some(deck.clone()));
                }
                self.last_deck = Some(deck.clone());
            }
            _ => {}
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
        if !self.games.is_empty() || !self.waiting.is_empty() {
            self.game_tabs(ui);
        }
        if self.tournament.is_some()
            && (self.show_tournament || self.current.is_none())
            && self.sideboard.is_none()
        {
            self.show_tournament_panel(ui, store, images);
            return;
        }
        if let Some(sideboard) = &mut self.sideboard {
            Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
            let action = sideboard.show(ui, self.busy, store, images);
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
            if self.tournament.is_some() && ui.button("Tournament standings").clicked() {
                self.show_tournament = true;
                ui.ctx().request_repaint();
            }
            Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
            let ignored = self.banned();
            let panel = &mut self.games[index];
            let watching = panel.watching();
            let replay = panel.is_replay();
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
            match action {
                Some(MatchAction::Leave) if replay => {
                    self.games.remove(index);
                    self.current = None;
                }
                Some(MatchAction::Close) => {
                    self.games.remove(index);
                    self.current = None;
                }
                Some(_) if replay => {}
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
                    self.run_action(Request::GameAction { game: id, action });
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
                Some(MatchAction::Chat(message)) => {
                    let server = self.server.trim().to_owned();
                    if let Some(reply) = self.ignore.command(&server, &message) {
                        self.ignore_changed = true;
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
            self.show_connection(ui);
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
            self.disconnect(ui.ctx());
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
            .tournament
            .as_mut()
            .expect("tournament screen has a session");
        if !self.games.is_empty() && !event.in_activity() && ui.button("Back to match").clicked() {
            self.show_tournament = false;
            if self.current.is_none() {
                self.current = self.games.last().map(MatchPanel::game);
            }
            ui.ctx().request_repaint();
        }
        Self::notice_strip(&mut self.notice, ui, true, "lobby-notice");
        let activity = event.in_activity();
        let request = event.show(ui, self.busy, store, images, self.games.is_empty());
        // Between the games of a tournament match, the result of the game just ended stays in
        // front of the sideboard until it is closed, as in a match outside a tournament.
        if activity && let Some(panel) = self.games.last_mut() {
            panel.show_result(ui.ctx(), false);
        }
        if let Some(mark) = event.take_mark()
            && let Err(error) = self.request(mark)
        {
            self.report(error);
        }
        let chat = if !activity && self.tournament_chat.ready {
            ui.separator();
            ui.strong("Tournament chat");
            let server = self.server.trim().to_owned();
            let message = self.tournament_chat.show(
                ui,
                "tournament-chat",
                "Message to this tournament",
                self.busy,
                false,
                (store, images, &self.guest),
            );
            match message.map(|text| (self.ignore.command(&server, &text), text)) {
                Some((Some(reply), _)) => {
                    self.ignore_changed = true;
                    self.tournament_chat.reply(reply);
                    None
                }
                Some((None, text)) => Some(Request::TournamentChat(text)),
                None => None,
            }
        } else {
            None
        };
        match request.map(|request| request.or(chat)) {
            Ok(Some(request @ (Request::SaveLimitedDeck { .. } | Request::RefreshTournament))) => {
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
        // read at; the chat takes the rest. Each list row wraps to what it gets.
        const LIST: (f32, f32) = (260.0, 460.0);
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
                    egui::TextEdit::singleline(&mut self.player_search)
                        .hint_text("Find a player")
                        .desired_width(ui.available_width().min(200.0))
                        .char_limit(100),
                );
                ui.add_enabled(!self.busy, egui::Button::new("Refresh players"))
                    .clicked()
            })
            .inner;
        if (refresh || (opened && self.roster.is_none())) && !self.busy {
            self.run_action(Request::RefreshPlayers);
        }
        let Some(roster) = &self.roster else {
            ui.weak("Asking the server who is online…");
            return;
        };
        ui.weak(format!(
            "{} players · {} active games",
            roster.players.len(),
            roster.active_games
        ));
        let query = self.player_search.trim().to_lowercase();
        let server = self.server.trim().to_owned();
        let me = self.guest.trim().to_owned();
        let mut whisper = None;
        let mut toggle_ignore = None;
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("room-players-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // A row a player: name and flag, then what they do, both ratings, and
                // Whisper and Ignore, wrapping to the list's width.
                let players = roster
                    .players
                    .iter()
                    .filter(|player| player.name.to_lowercase().contains(&query));
                for (index, player) in players.enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        crate::flags::show(ui, &player.flag);
                        ui.add(egui::Label::new(RichText::new(&player.name).strong()).truncate())
                            .on_hover_text(format!(
                                "{}\nMatches · {}\nTournaments · {}",
                                player.name, player.match_history, player.tournament_history
                            ));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&player.activity)
                                .small()
                                .color(theme::palette().muted),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        rating_cell(ui, "Constructed", player.constructed_rating);
                        rating_cell(ui, "Limited", player.limited_rating);
                        // Whisper through the server's \w command, or ignore, as the stock
                        // chat commands do.
                        if !player.name.eq_ignore_ascii_case(&me) {
                            if ui.small_button("Whisper").clicked() {
                                whisper = Some(player.name.clone());
                            }
                            let ignored = self.ignore.is_ignored(&server, &player.name);
                            if ui
                                .small_button(if ignored { "Unignore" } else { "Ignore" })
                                .clicked()
                            {
                                toggle_ignore = Some((player.name.clone(), ignored));
                            }
                        }
                    });
                }
            });
        if let Some(name) = whisper {
            self.lobby_chat.input = format!("\\w {name} ");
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
                    egui::TextEdit::singleline(&mut self.history_search)
                        .hint_text("Find a match or player")
                        .char_limit(100),
                );
                ui.add_enabled(!self.busy, egui::Button::new("Refresh history"))
                    .clicked()
            })
            .inner;
        if (refresh || (opened && self.history.is_none())) && !self.busy {
            self.run_action(Request::RefreshHistory);
        }
        let Some(history) = &self.history else { return };
        let query = self.history_search.trim().to_lowercase();
        let matches = history.iter().filter(|entry| {
            [&entry.name, &entry.players, &entry.format, &entry.mode]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        });
        if matches.clone().next().is_none() {
            ui.weak("No finished matches found.");
        }
        let width = ui.available_width();
        egui::Grid::new("match-history")
            .striped(true)
            .show(ui, |ui| {
                for heading in ["Match", "Format and mode", "Result"] {
                    ui.strong(heading);
                }
                ui.end_row();
                for entry in matches {
                    grid_label(
                        ui,
                        if entry.name.is_empty() {
                            "Unnamed match"
                        } else {
                            &entry.name
                        },
                        (width * 0.24).max(100.0),
                    )
                    .on_hover_text(&entry.players);
                    grid_label(
                        ui,
                        &format!(
                            "{} · {}{}",
                            entry.format,
                            entry.mode,
                            if entry.rated { " · Rated" } else { "" }
                        ),
                        (width * 0.33).max(125.0),
                    )
                    .on_hover_text(format!("{} · {}", entry.format, entry.mode));
                    grid_label(ui, &entry.result, (width * 0.37).max(130.0))
                        .on_hover_text(&entry.result);
                    ui.end_row();
                }
            });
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

    fn show_connection(&mut self, ui: &mut egui::Ui) {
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
        const INPUT_WIDTH: f32 = 320.0;
        ui.add_enabled_ui(self.session.is_none(), |ui| {
            if !self.profiles.is_empty() {
                egui::ComboBox::from_id_salt("recent-servers")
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
                    egui::TextEdit::singleline(&mut self.server)
                        .background_color(theme::palette().input)
                        .hint_text("Host and port, such as xmage.example.org:17171")
                        .desired_width(INPUT_WIDTH)
                        .char_limit(256),
                );
                if address.changed() {
                    self.password.clear();
                }
            } else if let Some((_, address, about)) = chosen.map(|index| STANDARD_SERVERS[index]) {
                ui.weak(format!("{address} · {about}"));
            }
            ui.add_space(7.0);
            ui.label("Username");
            let name = ui.add(
                egui::TextEdit::singleline(&mut self.guest)
                    .background_color(theme::palette().input)
                    .hint_text("Account or guest name")
                    .desired_width(INPUT_WIDTH)
                    .char_limit(249),
            );
            ui.add_space(7.0);
            ui.label("Password");
            let password = ui.add(
                egui::TextEdit::singleline(&mut self.password)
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
            ui.add_space(10.0);
            let button = ui.add_enabled(
                !self.server.trim().is_empty() && !self.guest.trim().is_empty(),
                egui::Button::new(if self.password.is_empty() {
                    "Connect as guest"
                } else {
                    "Sign in"
                }),
            );
            connect = button.clicked()
                || (button.enabled()
                    && (name.lost_focus() || password.lost_focus())
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            ui.horizontal(|ui| {
                for (label, register) in [("Create account", true), ("Reset password", false)] {
                    if ui
                        .add_enabled(!self.server.trim().is_empty(), egui::Button::new(label))
                        .clicked()
                    {
                        self.account = Some(AccountDialog {
                            register,
                            username: self.guest.clone(),
                            email: String::new(),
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
        self.show_account(ui.ctx());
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
                .show(ui, |ui| {
                    crate::mana::label(ui, message, |text| egui::RichText::new(text));
                });
            ui.add_space(6.0);
            ui.button("OK").clicked()
        });
        if shown.inner || shown.should_close() {
            self.server_messages.pop_front();
        }
    }

    fn show_account(&mut self, context: &egui::Context) {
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
                    ui.add(egui::TextEdit::singleline(&mut dialog.username).char_limit(249));
                }
                ui.label("Email address");
                ui.add(egui::TextEdit::singleline(&mut dialog.email).char_limit(250));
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
                    ui.add(egui::TextEdit::singleline(&mut dialog.code).char_limit(6));
                    ui.label("New password");
                    ui.add(
                        egui::TextEdit::singleline(&mut dialog.password)
                            .password(true)
                            .char_limit(100),
                    );
                    ui.label("Confirm password");
                    ui.add(
                        egui::TextEdit::singleline(&mut dialog.confirmation)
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
            let repaint = context.clone();
            let (send, receive) = mpsc::channel();
            match thread::Builder::new()
                .name("xmage-account".into())
                .spawn(move || {
                    let _ = send.send(perform_account_action(&server, action).map(|()| success));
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
            egui::ComboBox::from_id_salt("table-sort")
                .selected_text(format!("Sort: {}", self.table_sort.label()))
                .show_ui(ui, |ui| {
                    for sort in TableSort::ALL {
                        ui.selectable_value(&mut self.table_sort, sort, sort.label());
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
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
                        ]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query)))
            })
            .collect();
        // The stock lobby sorts by any column; these are its useful orders.
        match self.table_sort {
            TableSort::Server => {}
            TableSort::Open => {
                tables.sort_by_key(|table| (!table.can_join(), !table.can_watch()));
            }
            TableSort::Name => tables.sort_by_key(|table| table.display_name().to_lowercase()),
            TableSort::Format => tables.sort_by(|a, b| a.deck_format.cmp(&b.deck_format)),
            TableSort::Mode => tables.sort_by(|a, b| a.game_mode.cmp(&b.game_mode)),
            TableSort::Seats => tables.sort_by_key(|table| {
                std::cmp::Reverse(table.total_seats.saturating_sub(table.occupied_seats))
            }),
        }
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
                    egui::TextEdit::singleline(entry)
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
            self.run_action(Request::WatchMatch(table));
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
            let Some(mode) = snapshot.game_modes.first() else {
                return;
            };
            let format = snapshot.deck_formats.first().cloned().unwrap_or_default();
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
            for (index, player) in details.players.iter().enumerate() {
                let player = player.as_deref().unwrap_or("Open seat");
                let you = if player.eq_ignore_ascii_case(&self.guest) {
                    " (you)"
                } else {
                    ""
                };
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("Seat {}    {player}{you}", index + 1));
                        if let Some(flag) = details.flags.get(index) {
                            crate::flags::show(ui, flag);
                        }
                        if waiting.owner && table.is_waiting() {
                            for (label, neighbor) in [
                                ("⏶", index.checked_sub(1)),
                                (
                                    "⏷",
                                    (index + 1 < details.players.len()).then_some(index + 1),
                                ),
                            ] {
                                if ui
                                    .add_enabled(
                                        !self.busy && neighbor.is_some(),
                                        egui::Button::new(label),
                                    )
                                    .on_hover_text("Move seat")
                                    .clicked()
                                    && let Some(neighbor) = neighbor
                                {
                                    swap = Some(Request::SwapSeats {
                                        table: table_id,
                                        first: index as i32,
                                        second: neighbor as i32,
                                    });
                                }
                            }
                            // XMage can't take one player off; a match is opened again
                            // without them.
                            let removable = you.is_empty()
                                && details.players[index].is_some()
                                && !waiting.joined.tournament
                                && !is_computer_name(player);
                            if removable
                                && ui
                                    .add_enabled(!self.busy, egui::Button::new("Remove…"))
                                    .on_hover_text(format!(
                                        "Open this table again without {player}"
                                    ))
                                    .clicked()
                            {
                                waiting.removing = Some(player.to_owned());
                            }
                        }
                    });
                    if waiting.removing.as_deref() == Some(player) {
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
                                        without: player.to_owned(),
                                    });
                                }
                                if ui.button("Cancel").clicked() {
                                    waiting.removing = None;
                                }
                            });
                        });
                    }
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
                self.busy,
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
        if let Some(intent) = self.leave_match.take() {
            let watching = match intent {
                LeaveMatch::Game(game) => self
                    .games
                    .iter()
                    .any(|panel| panel.game() == game && panel.watching()),
                _ => self.games.iter().all(MatchPanel::watching),
            };
            let tournament = matches!(intent, LeaveMatch::CloseTournament);
            let dialog = crate::theme::modal(context, egui::Id::new("leave-live-match"), |ui| {
                crate::theme::dialog_heading(
                    ui,
                    if tournament {
                        "Withdraw and close?"
                    } else if watching {
                        "Stop watching?"
                    } else {
                        "Leave this match?"
                    },
                );
                if tournament {
                    ui.label("XMage will remove you from the tournament and any current pairing.");
                } else if !watching {
                    ui.label("XMage can record leaving an active match as a loss.");
                }
                ui.horizontal(|ui| {
                    (
                        ui.button("Cancel").clicked(),
                        ui.button(if tournament {
                            "Withdraw and close"
                        } else if watching {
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
                let close = matches!(
                    intent,
                    LeaveMatch::CloseWindow | LeaveMatch::CloseTournament
                );
                let requests: Vec<Request> = match intent {
                    LeaveMatch::CloseTournament => vec![Request::QuitTournament],
                    LeaveMatch::Game(game) => vec![Request::QuitMatch(game)],
                    // Closing the window leaves every open match first.
                    LeaveMatch::CloseWindow => self
                        .games
                        .iter()
                        .map(|panel| Request::QuitMatch(panel.game()))
                        .collect(),
                };
                let mut sent = true;
                for request in requests {
                    sent &= self.run_action(request);
                }
                if sent {
                    self.close_after_disconnect = close;
                }
            } else if !dialog.inner.0 && !dialog.should_close() {
                self.leave_match = Some(intent);
            }
            return;
        }
        let (Some(mut dialog), Some(snapshot)) = (self.dialog.take(), &self.snapshot) else {
            return;
        };
        let mut form_notice = self.form_notice.take();
        let modal = crate::theme::modal(context, egui::Id::new("match-form"), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 510.0));
            let (ready, submit_label) = match &mut dialog {
                Dialog::Create {
                    options,
                    decks,
                    computers,
                } => {
                    ui.horizontal(|ui| {
                        ui.heading("Create match");
                        // The stock dialog's settings menu: two saved configurations, the
                        // last match, and the defaults.
                        ui.menu_button("Settings", |ui| {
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
                                && let Some(mode) = snapshot.game_modes.first()
                            {
                                let format = snapshot.deck_formats.first().cloned().unwrap_or_default();
                                *options = default_match(mode, format);
                                computers.clear();
                                ui.close();
                            }
                        });
                    });
                    form_notice_strip(ui, &mut form_notice);
                    crate::theme::dialog_scroll_area(ui, "match-form-fields")
                        .max_height((context.content_rect().height() - 154.0).max(200.0))
                        .show(ui, |ui| {
                            create_fields(ui, snapshot, options, &decks.decks);
                            ui.label("Saved deck");
                            decks.show_for_format(ui, store, &options.deck_format);
                            computer_fields(ui, snapshot, options.seats, decks, computers);
                        });
                    (
                        !options.name.trim().is_empty() && !decks.decks.is_empty(),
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
                        ui.menu_button("Settings", |ui| {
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
                    crate::theme::dialog_scroll_area(ui, "tournament-form-fields")
                        .max_height((context.content_rect().height() - 154.0).max(200.0))
                        .show(ui, |ui| {
                            tournament_fields(
                                ui, snapshot, options, decks, sets, set_search, imports, store,
                            );
                        });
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
                        !options.name.trim().is_empty()
                            && if options.mode.limited {
                                limited_ready
                            } else {
                                !decks.decks.is_empty()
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
                        (supplies_pool || !decks.decks.is_empty())
                            && (!table.passworded || !password.is_empty()),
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
            ui.horizontal(|ui| {
                (
                    ui.add_enabled(ready, egui::Button::new(submit_label))
                        .clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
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
            let sent = request.and_then(|request| {
                self.remember_deck(&request);
                self.request(request)
            });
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
    let first = snapshot
        .game_modes
        .first()
        .context("the server offers no game modes")?;
    let format = snapshot.deck_formats.first().cloned().unwrap_or_default();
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
            skill: 1,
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
    let was_open = egui::ComboBox::is_open(ui.ctx(), combo);
    egui::ComboBox::from_id_salt("play-deck")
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
fn default_tournament(snapshot: &LobbySnapshot) -> Option<TournamentOptions> {
    let mode = snapshot
        .tournament_modes
        .iter()
        .find(|mode| mode.name == "Booster Draft Elimination")
        .or_else(|| {
            snapshot
                .tournament_modes
                .iter()
                .find(|mode| mode.pool.is_none())
        })
        .cloned()?;
    let deck_format = snapshot
        .deck_formats
        .iter()
        .find(|format| format.as_str() == "Constructed - Modern")
        .or_else(|| snapshot.deck_formats.first())
        .cloned()
        .unwrap_or_default();
    Some(TournamentOptions {
        name: String::new(),
        seats: mode.min_seats,
        password: String::new(),
        rounds: 2,
        packs: vec!["DOM".into(); mode.boosters],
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
        name: String::new(),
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
        egui::TextEdit::singleline(&mut options.name)
            .background_color(theme::palette().input)
            .char_limit(80),
    );
    ui.label("Tournament type");
    egui::ComboBox::from_id_salt("tournament-type")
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
                    egui::ComboBox::from_id_salt("draft-timing")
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
            egui::ComboBox::from_id_salt("tournament-cube")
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
                        let status = format!("{} packs loaded", packs.count);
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
                    egui::TextEdit::singleline(set_search)
                        .hint_text("Find a set to fill all packs"),
                );
                let query = set_search.trim().to_lowercase();
                if !query.is_empty() {
                    crate::theme::dialog_scroll_area(ui, "booster-set-results")
                        .max_height(120.0)
                        .show(ui, |ui| {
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
                        egui::TextEdit::singleline(pack)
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
        egui::ComboBox::from_id_salt("tournament-mode")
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
    egui::CollapsingHeader::new("Pairing options").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Wins required");
            crate::stepper::number(ui, &mut options.match_rules.wins, 1..=5, |value| value);
        });
        ui.checkbox(&mut options.match_rules.spectators, "Allow spectators");
        ui.checkbox(
            &mut options.match_rules.rollbacks,
            "Allow rollbacks by agreement",
        );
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
            ui.weak(format!("{} human seats", options.seats as usize - count));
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
                        egui::ComboBox::from_id_salt("kind")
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
        egui::TextEdit::singleline(&mut options.name)
            .background_color(theme::palette().input)
            .char_limit(80)
            .desired_width(330.0),
    );
    ui.label("Game mode");
    egui::ComboBox::from_id_salt("match-mode")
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
        options.seats = options.seats.clamp(mode.min_seats, mode.max_seats);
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
                ui.label("Attack");
                egui::ComboBox::from_id_salt("match-attack")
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
                ui.label("Range of influence");
                egui::ComboBox::from_id_salt("match-range")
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
    egui::CollapsingHeader::new("Match options").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Wins required");
            crate::stepper::number(ui, &mut options.wins, 1..=5, |value| value);
        });
        ui.checkbox(&mut options.spectators, "Allow spectators");
        ui.checkbox(&mut options.rollbacks, "Allow rollbacks by agreement");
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
                egui::ComboBox::from_id_salt(("emblem-deck", index))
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
                skill: 1,
                deck_index: decks.selected,
            },
        );
        for (index, computer) in computers.iter_mut().enumerate() {
            ui.push_id(("computer-seat", index), |ui| {
                ui.strong(format!("Computer {}", index + 1));
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("kind")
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
    egui::Grid::new("match-rule-options").show(ui, |ui| {
        ui.label("Clock per player");
        egui::ComboBox::from_id_salt("clock")
            .selected_text(clock_label(rules.clock_minutes))
            .show_ui(ui, |ui| {
                for (value, _) in CLOCK_MINUTES {
                    ui.selectable_value(&mut rules.clock_minutes, value, clock_label(value));
                }
            });
        ui.end_row();
        ui.label("Priority buffer");
        egui::ComboBox::from_id_salt("clock-buffer")
            .selected_text(buffer_label(rules.buffer_seconds))
            .show_ui(ui, |ui| {
                for (value, _) in CLOCK_BUFFER {
                    ui.selectable_value(&mut rules.buffer_seconds, value, buffer_label(value));
                }
            });
        ui.end_row();
        for (label, selection, choices) in [
            ("Skill level", &mut rules.skill, SKILL_LEVELS.as_slice()),
            ("Mulligan", &mut rules.mulligan, MULLIGANS.as_slice()),
        ] {
            ui.label(label);
            egui::ComboBox::from_id_salt(label)
                .selected_text(*selection)
                .show_ui(ui, |ui| {
                    for (value, _) in choices {
                        ui.selectable_value(selection, *value, *value);
                    }
                });
            ui.end_row();
        }
        for (label, value, range) in [
            ("Free mulligans", &mut rules.free_mulligans, 0..=20),
            (
                "Maximum quit ratio (%)",
                &mut rules.maximum_quit_ratio,
                0..=100,
            ),
            ("Minimum rating", &mut rules.minimum_rating, 0..=3000),
        ] {
            ui.label(label);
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
    for (label, selection, default, range) in [
        ("Custom starting life", &mut rules.start_life, 20, 1..=1000),
        ("Custom starting hand", &mut rules.start_hand, 7, 0..=40),
    ] {
        ui.horizontal(|ui| {
            let mut enabled = selection.is_some();
            if ui.checkbox(&mut enabled, label).changed() {
                *selection = enabled.then_some(default);
            }
            if let Some(value) = selection {
                crate::stepper::number(ui, value, range, |value| value);
            }
        });
    }
    ui.checkbox(&mut rules.rated, "Rated match");
    ui.checkbox(&mut rules.planechase, "Planechase");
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
            egui::TextEdit::singleline(search)
                .hint_text("Find a set")
                .desired_width(200.0),
        );
    });
    let query = search.trim().to_lowercase();
    crate::theme::dialog_scroll_area(ui, "pool-sets")
        .max_height(180.0)
        .show(ui, |ui| {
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
        egui::TextEdit::singleline(password)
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
                        // The host, then the stock lobby's skill, rating and quit limits.
                        let mut details = vec![format!("Host · {}", table.controller)];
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
                        });
                        if table.can_join() {
                            if ui.add_enabled(!busy, theme::primary("Join")).clicked() {
                                *chosen = Some(true);
                            }
                        } else if table.can_watch()
                            && ui.add_enabled(!busy, egui::Button::new("Watch")).clicked()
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

/// A rating named by `kind` ("Constructed"), with its tier beside it and the tiers explained
/// on hover; a dash for none. One label, so a wrapping row moves the name, the rating and its
/// tier together.
fn rating_cell(ui: &mut egui::Ui, kind: &str, rating: i64) {
    let mut parts = vec![
        RichText::new(format!("{kind} "))
            .small()
            .color(theme::palette().muted),
    ];
    let tier = rating_tier(rating);
    match tier {
        Some((tier, color)) => {
            parts.push(RichText::new(format!("{rating} ")));
            parts.push(RichText::new(tier).small().strong().color(color));
        }
        None => parts.push(RichText::new("—")),
    }
    let mut job = egui::text::LayoutJob::default();
    for part in parts {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    let label = ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
    if tier.is_some() {
        label.on_hover_text(
            "A tier from the rating XMage shows (its rating less twice its uncertainty, so new \
             players start at 800): Bronze, Silver from 1000, Gold from 1200, Platinum from \
             1400, Diamond from 1600, Master from 1800.",
        );
    }
}

#[cfg(test)]
mod rating_tests {
    use super::*;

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
            },
            players: vec![Some("me".into()), Some("Computer".into())],
            flags: vec![String::new(); 2],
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
        );
        let sideboarding = |game| Sideboard {
            game,
            original: crate::deck::Deck::new("Match".into()),
            deck: crate::deck::Deck::new("Match".into()),
            deadline: Instant::now(),
            submitted: false,
            pictures: true,
            details: Default::default(),
        };
        lobby.sideboard = Some(sideboarding(open));
        lobby.on_event(&egui::Context::default(), &store, Event::Returned(None));
        assert!(lobby.sideboard.is_some());
        lobby.sideboard = Some(sideboarding(closed));
        lobby.on_event(&egui::Context::default(), &store, Event::Returned(None));
        assert!(lobby.sideboard.is_none());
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
        lobby.tournament = Some(screen);
        let start = |table: u128, parent: Option<Uuid>, game: u128| crate::game::StartedGame {
            table: Uuid::from_u128(table),
            parent_table: parent,
            game: Uuid::from_u128(game),
            player: Some(Uuid::from_u128(12)),
        };
        lobby.open_game(start(20, None, 21), false, None);
        assert!(
            lobby
                .tournament
                .as_ref()
                .is_some_and(|event| event.draft.is_some()),
            "another table's match"
        );
        lobby.open_game(start(30, Some(tournament), 31), false, None);
        assert!(
            lobby
                .tournament
                .as_ref()
                .is_some_and(|event| event.draft.is_none()),
            "the tournament's own match"
        );
    }

    #[test]
    fn the_lobby_and_tournament_chats_start_with_the_stock_help_once() {
        let (directory, mut lobby) = lobby();
        let store = Store::open(directory.path()).unwrap();
        lobby.server = "xmage.example".into();
        lobby.guest = "Tester".into();
        let line = |message_id| ChatEvent {
            room: Uuid::nil(),
            message_id,
            kind: "TALK".into(),
            sender: "Somebody".into(),
            message: "hi".into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        };
        let context = egui::Context::default();
        lobby.on_event(&context, &store, Event::LobbyChat(line(1)));
        lobby.on_event(&context, &store, Event::LobbyChat(line(2)));
        let kinds: Vec<&str> = lobby
            .lobby_chat
            .messages
            .iter()
            .map(|entry| entry.kind.as_str())
            .collect();
        assert_eq!(
            kinds,
            ["USER_INFO", "TALK", "TALK"],
            "once, before the first line"
        );
        let start = &lobby.lobby_chat.messages[0].message;
        for wanted in [
            "Download pictures…",
            "\\list",
            "Your ignore list on xmage.example: 0",
            "/unignore name",
            "\\w Tester profanity 0",
        ] {
            assert!(start.contains(wanted), "{wanted} in {start}");
        }
        lobby.on_event(&context, &store, Event::TournamentChat(line(1)));
        assert_eq!(
            lobby.tournament_chat.messages[0].message,
            TOURNAMENT_START_MESSAGE
        );
        assert_eq!(lobby.tournament_chat.messages.len(), 2);
    }
}
