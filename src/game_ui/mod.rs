use crate::theme::ShowScroll;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, RichText};
use uuid::Uuid;

use crate::board::{self, CardDraw, Look, Positions};
use crate::card_images::CardImages;
use crate::catalogue::{Face, Printing, Store};
use crate::deck::{Deck, Zone};
use crate::game::{
    Amount, Answer, CardList, CardZone, ChoiceHint, ChoiceItem, GameCard, GameEvent, GamePlayer,
    GamePreferences, GamePrompt, GameResult, GameUpdate, GameView, LogPiece, ManaColor,
    PlayerAction, STOPS, StartedGame, TextAction, log_pieces, plain_text,
};
use crate::keys::{Chord, Command, Keymap};
use crate::mana;
use crate::motion::Motion;
use crate::sounds::{self, Sound};
use crate::theme;

use crate::wire::{ChatEvent, UserRequest};

const ERROR_REPORT_LOG_LINES: usize = 20;
/// A game error's type and title, as stock's error dialog names it.
const GAME_ERROR_TYPE: &str = "SERVER - game error";
/// The game chat's box, which keeps the keyboard under this id whatever else changes.
const CHAT_INPUT: &str = "match-chat-input";
/// An F6 auto-pass kept across a disconnect, as XMage never sends it back: whose it is, and
/// where it runs.
pub struct StackSkip {
    pub game: Uuid,
    player: Uuid,
    runs: SkipTurn,
}

/// The turn an F6 auto-pass runs in, and the last step seen of it, by its place in
/// `TURN_STEPS`: an earlier one tells of a rollback, also one while you were away.
#[derive(Clone, Copy)]
struct SkipTurn {
    turn: i64,
    step: Option<usize>,
}

impl SkipTurn {
    fn step(view: &GameView) -> Option<usize> {
        TURN_STEPS.iter().position(|step| *step == view.step)
    }
}

/// The list of keys (F1).
const SHORTCUTS: &str = "game-shortcuts";
const DEFAULT_CARD_WIDTH: f32 = 140.0;
/// The right column's width and the gap between the table, its seats and the column.
const COLUMN_WIDTH: f32 = 300.0;
const LAYOUT_GAP: f32 = 10.0;
/// Each seat's sidebar with the player's name, life and counts.
const SIDEBAR_WIDTH: f32 = 168.0;
/// Stack cards shrink to fit the column down to this width; past it the column scrolls.
const STACK_MIN_WIDTH: f32 = 96.0;
/// How long a life total glows and shows its change after it moves.
const LIFE_FLASH_SECONDS: f64 = 1.4;
/// How long a change floats up off a card.
const FLOAT_SECONDS: f32 = 1.6;
/// How long a card takes to fly to a graveyard or exile.
const DEPART_SECONDS: f32 = 0.55;
/// Between cards leaving the stack together, so they go one after another, top first.
const DEPART_STAGGER: f32 = 0.22;

/// How long a cast spell rises to the middle of the table, and holds there.
const CAST_RISE_SECONDS: f32 = 0.25;
const CAST_HOLD_SECONDS: f32 = 0.3;

mod changes;
mod dialogs;
mod hints;
#[cfg(test)]
mod phase_strip_tests;
mod prompt;
mod seats;
mod table;
#[cfg(test)]
mod tests;
mod widgets;

use changes::*;
use seats::*;
pub use widgets::game_preferences_form;
use widgets::*;
pub(crate) use widgets::{card_preview, catalogue_card, preview_width};

/// Whether Arena's mute hides a chat line: talk from another player. Your own lines, server
/// notices and whispers stay.
fn muted_line(entry: &ChatEvent, me: Option<&str>) -> bool {
    entry.kind == "TALK" && !entry.sender.is_empty() && Some(entry.sender.as_str()) != me
}

/// Whether a chat line comes from a player muted on their own.
fn muted_player(entry: &ChatEvent, muted: &HashSet<String>) -> bool {
    entry.kind == "TALK" && muted.contains(&entry.sender)
}

/// A choice from another player's seat menu about what they say.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SeatTalk {
    /// Hide (true) or show again what the player says in this match.
    Mute(String, bool),
    /// Put the player on your ignore list for this server (true), or take them off.
    Ignore(String, bool),
}

/// How long another player's spell shows large after they cast it.
const REVEAL_SECONDS: f32 = 2.2;

/// MTG Arena's emotes, as plain chat lines.
const EMOTES: [&str; 8] = [
    "Hello!",
    "Good luck, have fun!",
    "Nice!",
    "Thanks!",
    "Oops!",
    "Thinking…",
    "Your turn.",
    "Good game!",
];

pub struct MatchPanel {
    start: StartedGame,
    title: String,
    view: Option<Arc<GameView>>,
    view_id: Option<i64>,
    /// Live transition, independent of the bounded replay history. Unknown if we joined late.
    eliminated_on: Option<i64>,
    prompt: Option<Prompt>,
    /// The exact creature confirmed at priority, even if another copy is tapped.
    confirmed_blocker: Option<Uuid>,
    status: Option<String>,
    ended: bool,
    holding: bool,
    /// The turn you auto-pass with F6, skipping the stack: `PlayerView` has no field for that
    /// skip, so the client puts it on your seat itself.
    skipping_stack: Option<SkipTurn>,
    /// The turn F6 was last pressed in, until XMage has it.
    stack_skip_asked: Option<i64>,
    settings: Option<GamePreferences>,
    confirmation: Option<PlayerAction>,
    /// Requests XMage asks you to answer, such as a rollback or a request to see your hand,
    /// oldest first. Stock opens a dialog for each, so none replaces another.
    requests: VecDeque<UserRequest>,
    /// This game's mana payment and hand request settings, from the preferences at first.
    modes: Option<PlayModes>,
    /// Other players' hands you may see, completed from the catalogue.
    hands: Vec<CardZone>,
    /// Catalogue lookups for shown hands, by set and collector number.
    printings: HashMap<(String, String), Option<GameCard>>,
    /// Catalogue lookups for cards a choice names, by name.
    named: HashMap<String, Option<GameCard>>,
    /// Every card this game has shown, so a card named out of view shows in its printing.
    seen: SeenCards,
    /// The deck you play this game with, when the lobby knows it.
    deck: Option<Deck>,
    /// The words your deck's cards carry (names, types, subtypes, colours), each with how many
    /// cards carry it, read from the catalogue once.
    deck_terms: Option<HashMap<String, u32>>,
    messages: VecDeque<String>,
    /// How many messages have been dismissed: the next message's dialog is never the last one's,
    /// so it opens afresh even with the same words (Fable, 2026-12-07: OK seemed to do nothing).
    messages_dismissed: u64,
    error: Option<String>,
    result: Option<GameResult>,
    result_open: bool,
    card_list: Option<CardList>,
    /// The card open in the inspector, kept up to date while it stays in view.
    inspected: Option<GameCard>,
    /// Where the ability menu opens for the ability prompt with this ID: at the pointer when
    /// the prompt came, which is on the card that was clicked.
    ability_anchor: Option<(i64, egui::Pos2)>,
    /// The ability menu's lit entry (the prompt's id and the entry's place), moved by the
    /// mouse wheel and the arrow keys as in the stock picker.
    ability_highlight: Option<(i64, usize)>,
    motion: Motion,
    life: HashMap<Uuid, LifeMark>,
    chat_enabled: bool,
    chat_open: bool,
    pub(crate) outbox: crate::chat_text::Outbox,
    chat: VecDeque<ChatEvent>,
    log: VecDeque<ChatEvent>,
    /// The whole game log as the server worded it, for the log saved at the game's end.
    saved_log: Vec<crate::auto_saves::LogLine>,
    /// The open card hints helper windows, and how many were opened, to number the next.
    hint_windows: Vec<hints::HintsWindow>,
    /// Whether the server runs in test mode (see [`MatchAction::Cheat`]).
    test_mode: bool,
    hint_windows_made: u32,
    log_selected: bool,
    /// MTG Arena's mute: other players' talk in this match is hidden.
    muted: bool,
    /// Players muted one by one, by name, for this match.
    muted_players: HashSet<String>,
    /// The players on your ignore list for this server, as the lobby keeps it.
    ignored: Vec<String>,
    /// Whether the list of keyboard shortcuts is open (F1).
    shortcuts_open: bool,
    /// MTG Arena's tapping for you: while on, each payment prompt is answered with the next
    /// land of the plan, once per prompt, until another kind of prompt comes.
    auto_paying: bool,
    auto_paid: Option<i64>,
    /// The payment message last answered by Auto-pay. The same message again means the payment
    /// didn't move on, as when XMage turned a land down, so Auto-pay stops rather than repeat.
    auto_paid_message: Option<String>,
    /// Tapping for every payment without Auto-pay, from the session.
    auto_tap: bool,
    /// The spell or ability last cast or activated with Shift held: its payment is yours to
    /// make, without tapping for you, until the next one.
    pay_yourself: bool,
    /// The objects each game log line names, by message, for the card on hover.
    log_links: HashMap<i64, Vec<LogPiece>>,
    keymap: Keymap,
    chord: Chord,
    /// While Alt+1 is held, the "use the first mana ability" mode it turned on, and the mode
    /// to go back to on release, as the stock client's Alt+1.
    first_ability_held: Option<bool>,
    /// Your saved stops and whether full control overrides them, as the lobby last sent them.
    preferences: GamePreferences,
    full_control: bool,
    /// What had the keyboard when the frame began, so the Enter that sends a chat line doesn't
    /// also pass the turn or answer a window. egui takes the keyboard from a text field before
    /// the frame of an Escape, so that one still counts.
    typing: Option<egui::Id>,
    /// The text field with the keyboard at the end of the last frame.
    typed_in: Option<egui::Id>,
    /// Whether a menu was open when the frame began: the key that closes it is the menu's.
    menu_open: bool,
    /// A question arrived that the lobby may sound when the game isn't in front of you.
    attention: bool,
    /// The game has just started, for the stock "Your game has started!" blink.
    started: bool,
    /// When the result's banner first showed.
    banner_since: Option<f64>,
    /// Another player's spell to show large for a moment, as MTG Arena shows what an opponent
    /// casts.
    reveal: Option<Reveal>,
    /// Cards you just drew, shown large at the right of the table for a moment, as MTG Arena
    /// shows a drawn card before it joins the hand.
    drawn: Option<(Vec<GameCard>, std::time::Instant)>,
    /// Your hand's order as you arranged it.
    hand_order: Vec<Uuid>,
    /// The view last drawn and when it arrived, so clocks count down between views.
    drawn_view: Option<i64>,
    view_at: f64,
    /// This game as the client saw it, step by step, for rewinding and replay files.
    recording: crate::replay::Recording,
    /// The step shown while looking back; none for the live game.
    rewind: Option<usize>,
    /// A replay opened from a file: always looking back, with no game on a server.
    replay: bool,
    pub server_replay: Option<crate::server_replay::Playback>,
    /// Where to save the replay, while the save dialog is open.
    replay_file: Option<crate::native_file::Pending>,
    /// What saving the replay did.
    replay_notice: crate::notice::Held<(String, bool)>,
    /// The last view of your turn that asked you something, so your next turn can tell what
    /// happened since. Views of your turn that ask nothing (you auto-passed) don't move it: a
    /// spell the computer cast in your main phase while you passed on to your next turn went
    /// unseen, so the recap tells it.
    turn_base: Option<Arc<GameView>>,
    /// The views with combat since `turn_base`, for what was attacked with (the recap reads
    /// nothing else from them). Kept apart from the replay's recording, which keeps one view a
    /// step and drops steps in a long game.
    since_base: Vec<Arc<GameView>>,
    /// The spells other players cast since `turn_base`, from the log: caster and spell. XMage
    /// often sends no view with such a spell on the stack (while you auto-pass, the computer's
    /// spells resolve unseen), but the log tells each. A spell told before the base moved was
    /// on the stack while you were asked, so it goes with the move, unless it is still there.
    casts_told: Vec<(String, String)>,
    /// Whether the last view was of your turn.
    my_turn: bool,
    /// Your turn began and hasn't asked you anything yet: the recap is made at its first
    /// question, so what happened before it (a spell in your upkeep while you passed) is told.
    recap_due: bool,
    /// What happened since your last turn, told when your turn starts, and when it was.
    recap: Option<(crate::recap::Recap, std::time::Instant)>,
    /// The permanents on the battlefield in the last view, and the turn each came in, for the
    /// mark on those that entered this turn.
    on_battlefield: Option<HashSet<Uuid>>,
    entered: HashMap<Uuid, i64>,
    /// The names each player's command zone has shown as commanders this game, to mark their
    /// commanders on the battlefield.
    commander_names: HashMap<Uuid, HashSet<String>>,
    /// When each permanent landed on the battlefield, for a short burst of light.
    landed: HashMap<Uuid, std::time::Instant>,
    /// The question shown in the middle of the table, and when it came.
    instruction_since: Option<(i64, f64)>,
    /// Each permanent's numbers last seen, and the changes floating off cards: the card, the
    /// words, whether it's good for the card, and when.
    card_numbers: HashMap<Uuid, CardNumbers>,
    floating: Vec<(Uuid, String, bool, f64)>,
    /// The latest turn seen, and the banner that announced it.
    seen_turn: i64,
    /// Choices and results from the game log, shown over their player's seat for a moment.
    announcements: Vec<(Uuid, String, std::time::Instant)>,
    turn_banner: Option<TurnBanner>,
    /// Who holds priority and since when, for the waiting clock.
    waiting_for: Option<(String, std::time::Instant)>,
    /// Whether the side panel shows your library (the deck tracker) instead of chat or log.
    library_open: bool,
    /// Whether the side panel shows the mechanics in play.
    mechanics_open: bool,
    /// Cards on their way to a graveyard or exile, with where each started once known.
    departures: Vec<Departure>,
    /// Your spells rising from your hand to the middle of the table before they go to the stack.
    casts: Vec<CastFlight>,
    /// Cards just drawn, to slide out of your library; permanents come down from the stack,
    /// with the spell they came from.
    pending_slides: Vec<Uuid>,
    pending_drops: Vec<(Uuid, egui::Rect)>,
    commander_damage: CommanderDamage,
    /// Priority passing between two seats, and when, for the ring to fade in on the new holder.
    priority_move: Option<(Uuid, Uuid, std::time::Instant)>,
    /// Your deck's cards' type lines by name, read from the catalogue once.
    library_types: Option<HashMap<String, String>>,
    /// Smart stops and the last prompt already passed or left for a manual choice.
    smart_stops: bool,
    smart_passed: Option<i64>,
    /// The choice of targets you just finished with Done (its prompt, message, targets and
    /// those chosen), and the prompt that asked the same again, to answer Done for you.
    /// XMage 1.4.63 asks a choice of several targets once more after Done whenever the round
    /// before added one (`TargetImpl.chooseTarget` stops only on a round that adds none, a
    /// workaround its code marks), so Fireball's Done took two clicks, in the stock client too.
    done_sent: Option<(i64, DoneTargets)>,
    done_again: Option<i64>,
    /// Cancel attack under way: the attackers taken back so far. XMage takes one back per
    /// click and asks for attackers again (`HumanPlayer.selectAttackers`), so each new
    /// question takes back the next; one XMage kept (it must attack) is tried once, and any
    /// other question ends it.
    cancelling_attack: Option<Vec<Uuid>>,
    /// The next attacker to take back, with the question it answers.
    cancel_next: Option<(i64, Uuid)>,
    /// Attackers XMage kept when Cancel attack tried them (they must attack), until attackers
    /// are no longer asked for: Cancel attack doesn't offer to take back only them.
    kept_attacking: Vec<Uuid>,
    /// Whether your turn starts with a recap of the others' turns (a setting).
    turn_recap: bool,
    /// Whether the auto-passes show as buttons over the game's buttons (a setting).
    auto_pass_buttons: bool,
    /// Printed power and toughness from the catalogue by set, number and name, for the
    /// permanents XMage sends no printed card for, and the view they were last filled in.
    printed_stats: HashMap<(String, String, String), Option<String>>,
    stats_view: Option<i64>,
    /// The table's deck format, for your record.
    format: String,
    /// The game in numbers, counted when the result arrives.
    stats: Option<crate::match_stats::MatchStats>,
    /// Spells you cast, counted from the log's "Name casts ..." lines: most are cast and
    /// resolved within one step, so the recorded steps rarely show them on the stack, and a
    /// spell cast from elsewhere than your hand (a cascade's, a flashback) left no hand card to
    /// count by.
    spells_cast: usize,
    /// Creatures that died, yours and the opponents', counted between each view and the next:
    /// one cast and killed in the same main phase shows in no step's last view, which is all
    /// the recording keeps.
    creatures_died: (usize, usize),
}

/// How long the recap shows and new permanents glow.
const RECAP_SECONDS: u64 = 20;
/// How long a new turn's banner shows, the last part fading.
const TURN_BANNER_SECONDS: f32 = 1.8;
/// Another player's spell shown large for a moment.
struct Reveal {
    /// The object the log line names: the spell, which XMage gives an object of its own.
    id: Option<Uuid>,
    /// The card's name, as the log names it.
    name: String,
    /// When the line arrived, or, once the card shows, when it first did.
    since: std::time::Instant,
    /// Whether it has shown yet: it waits a moment for the game to show the card.
    shown: bool,
}

/// How long a spell another player casts waits for the game to show it, so it shows in the
/// printing played; past this, it shows in the catalogue's.
const REVEAL_WAIT: std::time::Duration = std::time::Duration::from_millis(700);

/// How long an announcement stays over a seat, the last part fading.
const ANNOUNCE_SECONDS: f32 = 5.0;
/// How long cards you drew show large before they join the hand.
const DRAWN_SECONDS: f32 = 1.6;
/// How long a new question's glow breathes and new arrows flow before they hold still.
const GLOW_SECONDS: f32 = 4.0;
/// The last part of that time, over which the breathing and flowing ease out.
const SETTLE_SECONDS: f32 = 0.8;

/// How lively a glow or arrow `age` seconds old still is: fully at first, easing to nothing at
/// the end of [`GLOW_SECONDS`]. Once still, a glow looks the same whenever the screen is next
/// drawn, so a late redraw (the clock's, a pointer move) can't make it jump.
fn liveliness(age: f32) -> f32 {
    let left = ((GLOW_SECONDS - age) / SETTLE_SECONDS).clamp(0.0, 1.0);
    left * left * (3.0 - 2.0 * left)
}

fn glow_id() -> egui::Id {
    egui::Id::new("game-glow-liveliness")
}

/// The width of plain buttons with these labels side by side on one line, as egui lays them.
fn buttons_width<'a>(ui: &egui::Ui, labels: impl IntoIterator<Item = &'a str>) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let padding = 2.0 * ui.spacing().button_padding.x;
    let gap = ui.spacing().item_spacing.x;
    let widths: Vec<f32> = labels
        .into_iter()
        .map(|label| {
            let text =
                ui.painter()
                    .layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::WHITE);
            text.size().x + padding
        })
        .collect();
    widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32
}

/// Puts a row of buttons `width` wide at the right end of a wrapping row when it fits beside
/// what's there, else at the right of a line of its own, and in a window too narrow even for
/// that, wrapped from the left over as many lines as it needs: never over the row's start or
/// past the window's edge. `add` lays the buttons, right to left when told.
fn right_or_own_line(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui, bool)) {
    // In a wrapping row, `available_width` is the whole row's: the room left on this line is
    // the room before the wrap. A point spare covers rounding.
    if ui.available_size_before_wrap().x < width + 1.0 {
        ui.end_row();
        if ui.available_size_before_wrap().x < width + 1.0 {
            add(ui, false);
            return;
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        add(ui, true);
    });
}

/// A breathing glow's strength this frame, 0 to 1, swinging `speed` radians a second around
/// the middle while the question is new and holding at the middle after.
fn breath(ui: &egui::Ui, speed: f64) -> f32 {
    let lively = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(glow_id()))
        .unwrap_or(0.0);
    let time = ui.input(|input| input.time);
    0.5 + 0.5 * lively * (time * speed).sin() as f32
}

/// A new turn as the banner across the table announces it.
struct TurnBanner {
    turn: i64,
    player: String,
    mine: bool,
    since: std::time::Instant,
}

/// What the lobby tells a match each frame.
pub struct MatchSession<'a> {
    pub busy: bool,
    pub preferences: GamePreferences,
    pub full_control: bool,
    pub keymap: &'a Keymap,
    /// Tap lands for every payment they can make, as MTG Arena does, without Auto-pay.
    pub auto_tap: bool,
    /// Pass by yourself at a stop where nothing can be played, as MTG Arena does.
    pub smart_stops: bool,
    /// Start your turn with a recap of the other players' turns.
    pub turn_recap: bool,
    /// The auto-passes as buttons over the game's buttons instead of in the Auto-pass menu.
    pub auto_pass_buttons: bool,
    /// The players on your ignore list for this server.
    pub ignored: Vec<String>,
    /// Whether the server runs in test mode, where the stock client has its cheat button.
    pub test_mode: bool,
}

/// A player action that turns a mode on or off.
type Toggle = fn(bool) -> PlayerAction;

/// The skips in the stock client's order (F4 to F11), with the commands that run them.
const SKIPS: [(PlayerAction, Command); 7] = [
    (PlayerAction::NextTurn, Command::NextTurn),
    (PlayerAction::EndStep, Command::EndStep),
    (PlayerAction::NextTurnSkipStack, Command::NextTurnSkipStack),
    (PlayerAction::NextMain, Command::NextMain),
    (PlayerAction::OwnTurn, Command::OwnTurn),
    (PlayerAction::StackResolved, Command::StackResolved),
    (PlayerAction::BeforeOwnTurn, Command::BeforeOwnTurn),
];

/// The server reports denials in the game log, without a separate reply ID.
enum RollbackStatus {
    Idle,
    Requested { after: i64 },
    Denied(String),
}

struct Prompt {
    id: i64,
    /// When the question came, so its glow breathes only for a moment.
    since: std::time::Instant,
    kind: GamePrompt,
    view: Arc<GameView>,
    amounts: Vec<i32>,
    search: String,
    /// The item selected in a choice window, by key.
    selected: Option<String>,
    /// The choice window's special checkbox, such as "remember this choice".
    special: bool,
    /// The choice window's items in display order, each with its group: from your deck, seen
    /// this game, or the rest.
    order: Option<Vec<(Group, usize)>>,
    /// Set when Auto-pay answered this payment, so the next ones are paid the same way.
    auto_pay_clicked: bool,
    /// A potential blocker's ability is only proposed until confirmed. Replacing the
    /// question discards the click, including its Shift and hold-priority modifiers.
    pending_activation: Option<(Uuid, egui::Modifiers)>,
    /// XMage can consume the bookmark but send an unchanged view, still offering Undo.
    undo_requested_at: Option<i64>,
    /// Offer the shortcut once. The Game actions menu still allows an intentional retry.
    rollback: RollbackStatus,
    /// Set when Cancel attack took back the first attacker, so the next questions of
    /// attackers take back the rest ([`MatchPanel::cancelling_attack`]).
    cancel_attack_clicked: bool,
    /// Attackers XMage kept when Cancel attack tried them ([`MatchPanel::kept_attacking`]).
    kept_attacking: Vec<Uuid>,
    /// The question's words with the objects it names, for the card on hover.
    links: Vec<LogPiece>,
}

/// Where a choice item belongs in the list.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Group {
    Deck,
    Seen,
    Rest,
}

impl Group {
    fn heading(self) -> &'static str {
        match self {
            Self::Deck => "Your deck",
            Self::Seen => "Seen this game",
            Self::Rest => "All others",
        }
    }
}

pub enum MatchAction {
    /// The stock cheat button of a server in test mode (`cheatShow`): at your next priority
    /// XMage offers the groups of cards in its `config/init.txt` to put into the game.
    Cheat,
    Answer {
        message_id: i64,
        answer: Answer,
    },
    Player(PlayerAction),
    /// Stop at every step of every turn (MTG Arena's full control), or go back to your stops.
    FullControl(bool),
    /// A button on a request XMage asked you to answer.
    Request {
        message_id: i64,
        button: usize,
    },
    /// A player action with text, optionally followed by an answer to the current prompt.
    Text {
        action: TextAction,
        text: String,
        answer: Option<(i64, Answer)>,
    },
    ActionThenAnswer {
        action: PlayerAction,
        message_id: i64,
        answer: Answer,
    },
    Preferences(GamePreferences),
    Chat(String),
    Ignore(String, bool),
    Leave,
    /// Close a game that has ended, as the stock client's Close game: only its window goes;
    /// XMage is told nothing, and the match's next game opens by itself.
    Close,
}

impl MatchPanel {
    pub fn new(start: StartedGame, title: String, chat_enabled: bool) -> Self {
        let title_for_recording = title.clone();
        Self {
            start,
            title,
            chat_enabled,
            view: None,
            view_id: None,
            eliminated_on: None,
            prompt: None,
            confirmed_blocker: None,
            status: None,
            ended: false,
            holding: false,
            skipping_stack: None,
            stack_skip_asked: None,
            settings: None,
            confirmation: None,
            requests: VecDeque::new(),
            modes: None,
            hands: Vec::new(),
            printings: HashMap::new(),
            named: HashMap::new(),
            seen: SeenCards::default(),
            deck: None,
            deck_terms: None,
            messages: VecDeque::new(),
            messages_dismissed: 0,
            error: None,
            result: None,
            result_open: false,
            card_list: None,
            inspected: None,
            ability_anchor: None,
            ability_highlight: None,
            motion: Motion::default(),
            life: HashMap::new(),
            chat_open: true,
            outbox: Default::default(),
            chat: VecDeque::new(),
            log: VecDeque::new(),
            saved_log: Vec::new(),
            log_selected: false,
            muted: false,
            muted_players: HashSet::new(),
            ignored: Vec::new(),
            shortcuts_open: false,
            hint_windows: Vec::new(),
            test_mode: false,
            hint_windows_made: 0,
            auto_paying: false,
            auto_paid: None,
            auto_paid_message: None,
            auto_tap: false,
            pay_yourself: false,
            log_links: HashMap::new(),
            keymap: Keymap::default(),
            chord: Chord::default(),
            first_ability_held: None,
            preferences: GamePreferences::default(),
            full_control: false,
            typing: None,
            typed_in: None,
            menu_open: false,
            attention: false,
            started: false,
            banner_since: None,
            reveal: None,
            drawn: None,
            hand_order: Vec::new(),
            drawn_view: None,
            view_at: 0.0,
            recording: crate::replay::Recording::new(&title_for_recording),
            rewind: None,
            replay: false,
            server_replay: None,
            replay_file: None,
            replay_notice: Default::default(),
            turn_base: None,
            since_base: Vec::new(),
            recap_due: false,
            casts_told: Vec::new(),
            my_turn: false,
            recap: None,
            on_battlefield: None,
            entered: HashMap::new(),
            commander_names: HashMap::new(),
            landed: HashMap::new(),
            instruction_since: None,
            card_numbers: HashMap::new(),
            floating: Vec::new(),
            seen_turn: 0,
            announcements: Vec::new(),
            turn_banner: None,
            waiting_for: None,
            library_open: false,
            mechanics_open: false,
            priority_move: None,
            commander_damage: CommanderDamage::default(),
            casts: Vec::new(),
            pending_slides: Vec::new(),
            pending_drops: Vec::new(),
            departures: Vec::new(),
            library_types: None,
            smart_stops: false,
            smart_passed: None,
            done_sent: None,
            done_again: None,
            cancelling_attack: None,
            cancel_next: None,
            kept_attacking: Vec::new(),
            turn_recap: true,
            auto_pass_buttons: false,
            printed_stats: HashMap::new(),
            stats_view: None,
            format: String::new(),
            stats: None,
            spells_cast: 0,
            creatures_died: (0, 0),
        }
    }

    pub fn format(&self) -> &str {
        &self.format
    }

    /// The table's deck format, for your record.
    pub fn set_format(&mut self, format: String) {
        self.format = format;
    }

    /// The game for your record, when you played in it.
    pub fn game_record(&self, result: &GameResult) -> Option<crate::catalogue::GameRecord> {
        if self.watching() || self.replay || result.game != self.start.game {
            return None;
        }
        let opponents: Vec<&str> = result
            .players
            .iter()
            .filter(|player| !player.local)
            .map(|player| player.name.as_str())
            .collect();
        Some(crate::catalogue::GameRecord {
            finished: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs() as i64),
            deck: self.deck.as_ref().map_or_else(
                || "A deck not saved here".to_owned(),
                |deck| deck.name.clone(),
            ),
            format: if self.format.is_empty() {
                "Unknown format".to_owned()
            } else {
                self.format.clone()
            },
            opponents: opponents.join(", "),
            won: result.won,
            turns: self.view.as_ref().map_or(0, |view| view.turn),
            seconds: result
                .duration
                .map_or(0, |duration| duration.as_secs() as i64),
        })
    }

    /// A replay opened from a file, shown from its first step.
    pub fn from_replay(mut recording: crate::replay::Recording) -> Self {
        // Older files kept only the visible cards. Reconstruct in chronological
        // order so moving the slider backwards cannot show a later hit.
        if recording
            .steps
            .iter()
            .all(|step| step.view.commander_damage.is_empty())
        {
            let mut damage = CommanderDamage::default();
            let mut lines = recording.log.iter().enumerate().peekable();
            for step in &mut recording.steps {
                damage.record(&mut step.view);
                // Each recorded step includes log lines received before the next view.
                while let Some((_, line)) = lines.next_if(|(i, _)| *i < step.log) {
                    damage.note_log(line);
                }
            }
        }
        let player = recording.steps.last().and_then(|step| step.view.player);
        let start = StartedGame {
            table: Uuid::nil(),
            parent_table: None,
            game: Uuid::new_v4(),
            player: player.or(Some(Uuid::nil())),
        };
        let mut panel = Self::new(start, format!("Replay: {}", recording.title), false);
        panel.view = recording.steps.last().map(|step| Arc::clone(&step.view));
        panel.recording = recording;
        panel.rewind = Some(0);
        panel.replay = true;
        panel.ended = true;
        panel.log_selected = true;
        panel
    }

    /// As with local files, a distinct tab id keeps the original game independent.
    pub fn from_server_replay(game: Uuid, title: &str) -> Self {
        let mut panel = Self::from_replay(crate::replay::Recording::new(title));
        panel.rewind = None;
        panel.start.player = None;
        panel.server_replay = Some(crate::server_replay::Playback::new(game));
        panel
    }

    pub fn replay_frame(&mut self, view: Arc<GameView>) {
        if let Some(playback) = &mut self.server_replay {
            playback.waiting = false;
            self.view = Some(view);
        }
    }

    /// Both local and server-saved replays are read-only.
    pub fn is_replay(&self) -> bool {
        self.replay
    }

    /// A player may be about to sideboard. Spectators receive no match
    /// summary and their watch ends with this game, even in a best-of-three.
    pub fn finished_tab(&self) -> bool {
        if self.watching() {
            return self.ended && !self.is_replay();
        }
        self.result.is_some() && self.match_over()
    }

    pub fn has_live_table(&self) -> bool {
        !self.is_replay() && !self.finished_tab()
    }

    /// Whether a question arrived since the last call, for the stock "feedback needed" sound.
    pub fn take_attention(&mut self) -> bool {
        std::mem::take(&mut self.attention)
    }

    /// Whether the game started since last asked.
    pub fn take_started(&mut self) -> bool {
        std::mem::take(&mut self.started)
    }

    pub fn game(&self) -> Uuid {
        self.start.game
    }

    /// The deck you play with, so choices can put your own cards and types first.
    pub fn set_deck(&mut self, deck: Option<Deck>) {
        self.deck = deck;
        self.deck_terms = None;
    }

    pub fn name_sideboard_cards(&self, offer: &mut Deck) {
        if let Some(deck) = &self.deck {
            offer.fill_missing_names(deck);
        }
    }

    #[cfg(test)]
    pub(crate) fn submitted_deck(&self) -> Option<&str> {
        self.deck.as_ref().map(|deck| deck.name.as_str())
    }

    pub fn parent_table(&self) -> Option<Uuid> {
        self.start.parent_table
    }

    pub fn table(&self) -> Uuid {
        self.start.table
    }

    /// XMage is waiting for this player's answer.
    pub fn waiting_for_you(&self) -> bool {
        self.prompt.is_some() && !self.watching() && !self.ended
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn watching(&self) -> bool {
        self.start.player.is_none()
    }

    // A player who is out still receives live views and the match result. Keep
    // their identity for the result, but retire their last outstanding question.
    fn local_out(&self) -> bool {
        self.view.as_ref().is_some_and(|view| {
            view.players
                .iter()
                .any(|seat| Some(seat.id) == self.start.player && seat.left)
        })
    }

    pub fn update(&mut self, mut event: GameEvent) {
        if self.start.game != event.game || self.ended {
            return;
        }
        let newest = self.view_id.is_none_or(|latest| event.message_id >= latest);
        if newest {
            if self
                .view
                .as_ref()
                .is_some_and(|old| old.step != event.view.step || old.turn != event.view.turn)
            {
                self.confirmed_blocker = None;
                if matches!(self.confirmation, Some(PlayerAction::Rollback(_))) {
                    self.confirmation = None;
                }
            }
            if self
                .prompt
                .as_ref()
                .is_some_and(|p| p.kind.priority_expired(&p.view, &event.view))
            {
                self.prompt = None;
                self.attention = false;
                self.status = None;
            }
            // Taking or losing control of another player's turn, told as the stock client's
            // message.
            let controlled = self
                .view
                .as_ref()
                .is_some_and(|view| view.controls_other_turn);
            if event.view.controls_other_turn != controlled && !self.watching() {
                self.messages.push_back(
                    if event.view.controls_other_turn {
                        "You control another player's turn. Their hand shows in the column \
                         beside the table."
                    } else {
                        "You no longer control another player's turn."
                    }
                    .to_owned(),
                );
            }
            let before = self.on_battlefield.clone();
            event.view = mark_entered(&event.view, &mut self.on_battlefield, &mut self.entered);
            event.view = mark_commanders(&event.view, &mut self.commander_names);
            if let (Some(before), Some(now)) = (&before, &self.on_battlefield) {
                let at = std::time::Instant::now();
                for id in now.difference(before) {
                    self.landed.insert(*id, at);
                }
            }
            if let Some(previous) = &self.view
                && crate::effects::moves()
            {
                // Where each card starts is taken now, from the frame before the view changes:
                // once the new view is drawn, a card may already sit in its destination.
                let mut new = departures(previous, &event.view, std::time::Instant::now());
                for departure in &mut new {
                    departure.from = self.motion.last_rect(departure.card.id);
                }
                self.departures
                    .extend(new.into_iter().filter(|d| d.from.is_some()));
                if self.departures.len() > 40 {
                    self.departures.drain(..self.departures.len() - 40);
                }
            }
            if let Some(previous) = &self.view
                && crate::effects::moves()
            {
                let now = std::time::Instant::now();
                for (stack_id, hand_id, card) in own_casts(previous, &event.view) {
                    self.casts.push(CastFlight {
                        stack_id,
                        card,
                        start: now,
                        from: self.motion.last_rect(hand_id),
                        seeded: false,
                    });
                }
                for (permanent, spell) in drops(previous, &event.view) {
                    if let Some(from) = self.motion.last_rect(spell) {
                        self.pending_drops.push((permanent, from));
                    }
                }
                self.pending_slides.extend(
                    drawn_cards(previous, &event.view)
                        .iter()
                        .map(|card| card.id),
                );
            }
            if let Some(previous) = &self.view {
                let cards = drawn_cards(previous, &event.view);
                if !cards.is_empty() {
                    self.drawn = Some((cards, std::time::Instant::now()));
                }
            }
            if let Some(previous) = &self.view {
                for sound in view_sounds(previous, &event.view) {
                    sounds::play(sound);
                }
            }
            self.commander_damage.record(&mut event.view);
            if let (Some(previous), Some(me)) = (&self.view, self.start.player) {
                if let Some(now) = event.view.players.iter().find(|seat| seat.id == me) {
                    if !now.left {
                        self.eliminated_on = None;
                    } else if previous
                        .players
                        .iter()
                        .any(|seat| seat.id == me && !seat.left)
                    {
                        self.eliminated_on = Some(event.view.turn);
                    }
                }
                let (mine, theirs) = crate::match_stats::deaths(previous, &event.view, me);
                self.creatures_died.0 += mine;
                self.creatures_died.1 += theirs;
            }
            let asked = matches!(
                event.kind,
                GameUpdate::Prompt(GamePrompt::Select { combat: None, .. })
            );
            self.keep_stack_skip(&mut event.view, asked);
            self.seen.record_view(&event.view);
            self.view = Some(Arc::clone(&event.view));
            self.view_id = Some(event.message_id);
            self.recording.record_view(&event.view);
            self.follow_turns(&event.view, matches!(event.kind, GameUpdate::Prompt(_)));
        }
        let out = self.local_out();
        if out {
            self.prompt = None;
            self.attention = false;
            self.auto_paying = false;
            self.cancelling_attack = None;
            self.cancel_next = None;
        }
        match event.kind {
            GameUpdate::Init => {
                sounds::play(Sound::GameStarted);
                self.started = true;
            }
            GameUpdate::Prompt(kind) if !out => {
                self.attention = true;
                // The same choice of targets again, right after Done: answered Done again.
                self.done_again = self
                    .done_sent
                    .take()
                    .filter(|(id, done)| *id != event.message_id && done.asks_again(&kind))
                    .map(|_| event.message_id);
                self.cancel_next = None;
                let back = self
                    .start
                    .player
                    .filter(|_| kind.declares_attackers())
                    .map(|me| kind.taken_back(&event.view, me));
                if back.is_none() {
                    self.kept_attacking.clear();
                }
                if let Some(taken) = &mut self.cancelling_attack {
                    let back = back.clone().unwrap_or_default();
                    match back.iter().find(|id| !taken.contains(id)) {
                        Some(&attacker) => {
                            taken.push(attacker);
                            self.cancel_next = Some((event.message_id, attacker));
                        }
                        None => {
                            // Each was tried: those still attacking XMage kept.
                            self.kept_attacking = back;
                            self.cancelling_attack = None;
                        }
                    }
                }
                if matches!(kind, GamePrompt::Select { combat: None, .. }) {
                    self.holding = false;
                }
                let mut prompt = Prompt::new(event.message_id, kind, event.view);
                prompt.links = event.links;
                prompt.kept_attacking.clone_from(&self.kept_attacking);
                self.seen.record(prompt.cards());
                self.prompt = Some(prompt);
                self.status = None;
            }
            GameUpdate::Status(message) if newest => self.status = Some(message),
            GameUpdate::Personal(message) => {
                if !message.trim().is_empty() && self.messages.len() < 16 {
                    self.messages.push_back(message);
                }
            }
            GameUpdate::End(message) => {
                self.ended = true;
                self.status = Some(message);
                self.prompt = None;
                self.requests.clear();
            }
            _ => {}
        }
    }

    pub fn answered(&mut self, id: i64) {
        if self.prompt.as_ref().is_some_and(|prompt| prompt.id == id) {
            self.prompt = None;
            self.status = None;
        }
    }

    /// Record the request when queued. A callback can arrive before ActionSent,
    /// and by then a different prompt may already be on screen.
    pub fn action_queued(&mut self, action: PlayerAction) {
        if action == PlayerAction::NextTurnSkipStack {
            self.stack_skip_asked = self.view.as_ref().map(|view| view.turn);
        }
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        match action {
            PlayerAction::Undo => {
                prompt.undo_requested_at = Some(self.view_id.unwrap_or(prompt.id))
            }
            PlayerAction::Rollback(_) => {
                // A manual retry can share this prompt with the previous denial.
                let after = self
                    .log
                    .iter()
                    .map(|line| line.message_id)
                    .fold(self.view_id.unwrap_or(prompt.id).max(prompt.id), i64::max);
                prompt.rollback = RollbackStatus::Requested { after };
            }
            _ => {}
        }
    }

    pub fn action_sent(&mut self, action: PlayerAction) {
        let modes = self.modes.get_or_insert_with(PlayModes::default);
        if SKIPS.iter().any(|(skip, _)| *skip == action) {
            sounds::play(Sound::SkipButton);
        } else if action == PlayerAction::CancelSkip {
            sounds::play(Sound::SkipCancelled);
        }
        match action {
            PlayerAction::HoldPriority => self.holding = true,
            PlayerAction::ReleasePriority => self.holding = false,
            PlayerAction::AutoPayment(on) => modes.auto_payment = on,
            PlayerAction::AutoPaymentRestricted(on) => modes.restricted = on,
            PlayerAction::FirstManaAbility(on) => modes.first_ability = on,
            PlayerAction::HandRequests(on) => modes.hand_requests = on,
            // XMage answers a cancel with nothing (`GameController.sendPlayerAction`), so the
            // table and the question in the dock would show the auto-pass until it next asks.
            PlayerAction::CancelSkip => {
                self.skipping_stack = None;
                self.show_skip(None);
            }
            PlayerAction::NextTurnSkipStack => {
                // Over already when the next turn's view came before XMage's answer.
                let asked = self.stack_skip_asked.take();
                self.skipping_stack = self
                    .view
                    .as_ref()
                    .filter(|view| asked == Some(view.turn))
                    .map(|view| SkipTurn {
                        turn: view.turn,
                        step: SkipTurn::step(view),
                    });
                if self.skipping_stack.is_some() {
                    self.show_skip(Some(action));
                }
            }
            // Any other skip replaces it, save the one for the stack when XMage finds that
            // empty (`PlayerImpl.sendPlayerAction`): see `keep_stack_skip`.
            PlayerAction::StackResolved => {}
            _ if PlayerAction::SKIPS.contains(&action) => self.skipping_stack = None,
            _ => {}
        }
    }

    /// Puts an auto-pass on your seat, or takes it off, at once: on the table and on the
    /// question in the dock.
    fn show_skip(&mut self, skip: Option<PlayerAction>) {
        let me = self.start.player;
        let asked = self.prompt.as_mut().map(|prompt| &mut prompt.view);
        for view in self.view.as_mut().into_iter().chain(asked) {
            for seat in &mut Arc::make_mut(view).players {
                if Some(seat.id) == me {
                    seat.skip = skip;
                }
            }
        }
    }

    /// Keeps the F6 auto-pass on your seat in a new view until XMage ends it: with the turn
    /// (`PlayerImpl.endOfTurn`), with another skip, with a rollback of the turn, which goes
    /// back before its first main phase (an extra combat doesn't), or by itself, as when you
    /// won't lose floating mana. While it runs, XMage asks for your priority only as you are
    /// attacked (`HumanPlayer.priority`), so `asked` anywhere else tells that it is over.
    fn keep_stack_skip(&mut self, view: &mut Arc<GameView>, asked: bool) {
        const MAIN_1: usize = 3;
        let (Some(runs), Some(me)) = (&mut self.skipping_stack, self.start.player) else {
            return;
        };
        let turn = runs.turn;
        let before = std::mem::replace(&mut runs.step, SkipTurn::step(view));
        let rolled_back =
            matches!((runs.step, before), (Some(now), Some(before)) if now < before.min(MAIN_1));
        let seat = |id: bool| {
            view.players
                .iter()
                .filter(move |seat| (seat.id == me) == id)
        };
        // Another player's priority, when you answer for them, doesn't touch your own skip.
        let mine = asked && !seat(false).any(|other| other.priority);
        let attacked = view.step == "DECLARE_ATTACKERS" && !seat(true).any(|seat| seat.active);
        // F10 replaces it only with something on the stack, so its own mark tells. Any other
        // mark is from a view sent before F6 arrived.
        let resolving = seat(true).any(|seat| seat.skip == Some(PlayerAction::StackResolved));
        if view.turn != turn || rolled_back || resolving || (mine && !attacked) {
            self.skipping_stack = None;
            return;
        }
        for seat in &mut Arc::make_mut(view).players {
            if seat.id == me {
                seat.skip = Some(PlayerAction::NextTurnSkipStack);
            }
        }
    }

    pub fn receive_request(&mut self, mut request: UserRequest) {
        // GameSessionPlayer puts the recipient in the stock rollback title.
        // The separate relatedUserName already identifies the actual requester.
        if request.title.starts_with("Request by ") && request.is_rollback() {
            request.title = "Rollback request".into();
        }
        request.enqueue(&mut self.requests);
    }

    pub fn request_replied(&mut self, message_id: i64) {
        self.requests
            .retain(|request| request.message_id != message_id);
    }

    /// Fills in shown hands from the catalogue: XMage sends only each card's printing.
    fn resolve_hands(&mut self, view: &GameView, store: &Store) {
        let printings = &mut self.printings;
        self.hands = view
            .shown_hands
            .iter()
            .map(|hand| CardZone {
                label: hand.label.clone(),
                cards: hand
                    .cards
                    .iter()
                    .map(|card| {
                        let printing = printings
                            .entry((card.set.clone(), card.number.clone()))
                            .or_insert_with(|| {
                                store
                                    .card_by_printing(&card.set, &card.number)
                                    .ok()
                                    .flatten()
                                    .map(|(name, faces)| {
                                        let face = faces.first();
                                        GameCard {
                                            art_name: name.clone(),
                                            name,
                                            type_line: face
                                                .map(|face| face.type_line.clone())
                                                .unwrap_or_default(),
                                            mana: face
                                                .map(|face| face.mana_cost.clone())
                                                .unwrap_or_default(),
                                            rules: face
                                                .map(|face| face.rules.clone())
                                                .unwrap_or_default(),
                                            stats: face
                                                .map(|face| face.stats.replace(' ', ""))
                                                .unwrap_or_default(),
                                            // A split card lies on its side when enlarged.
                                            rotate: face.is_some_and(|face| face.sideways),
                                            ..GameCard::default()
                                        }
                                    })
                            });
                        match printing {
                            Some(known) => GameCard {
                                id: card.id,
                                set: card.set.clone(),
                                number: card.number.clone(),
                                ..known.clone()
                            },
                            None => GameCard {
                                name: format!("{} #{}", card.set, card.number),
                                ..card.clone()
                            },
                        }
                    })
                    .collect(),
            })
            .collect();
        self.seen
            .record(self.hands.iter().flat_map(|hand| &hand.cards));
    }

    /// Whether the match is decided, as XMage's end-of-game summary tells: it names the
    /// match's winner once there is one, by wins or because the others quit (stock
    /// GameEndView: "You won the match!", "<name> won the match!"), and a player may have the
    /// wins it needs. Without a summary, after an ended game, it is taken as over.
    pub fn match_over(&self) -> bool {
        self.result.as_ref().is_none_or(GameResult::match_over)
    }

    /// A game error from the server, kept as stock's error report: the header, the server's
    /// text and the latest game log lines.
    pub fn receive_error(&mut self, message: String) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        self.error = Some(self.error_report(&message, now));
    }

    pub fn receive_result(&mut self, mut result: GameResult) {
        if result.game == self.start.game {
            sounds::play(if result.won {
                Sound::PlayerWon
            } else {
                Sound::PlayerLost
            });
            self.result_open = true;
            if let Some(me) = self.start.player {
                let steps: Vec<Arc<GameView>> = self
                    .recording
                    .steps
                    .iter()
                    .map(|step| Arc::clone(&step.view))
                    .collect();
                self.stats =
                    crate::match_stats::stats(&steps, me, self.spells_cast, self.creatures_died);
                // Stock uses the final turn even for players eliminated earlier.
                // Keep custom results (including loss reasons) verbatim.
                if !result.won
                    && let Some(stats) = &self.stats
                    && let Some(turn) = self.eliminated_on
                    && turn < stats.turns
                    && result.game_info == format!("You lost the game on turn {}.", stats.turns)
                {
                    result.game_info = format!(
                        "You lost on turn {turn}. The game ended on turn {}.",
                        stats.turns
                    );
                }
            }
            self.result = Some(result);
        }
    }

    pub fn show_cards(&mut self, list: CardList) {
        self.card_list = Some(list);
    }

    /// The report of a game error, as stock's error dialog words it: the error's type, the
    /// client's version, the system and the time, then the server's text and the latest game
    /// log lines.
    fn error_report(&self, error: &str, now_millis: i64) -> String {
        let time = crate::clock::local(now_millis, "%Y-%m-%dT%H:%M:%S").unwrap_or_default();
        let mut report = format!(
            "Error type: {GAME_ERROR_TYPE}\n\nClient version: xmage-rust {} (XMage {})\n\
             System: {} {}\nTime: {time}\n\n{}",
            env!("CARGO_PKG_VERSION"),
            crate::client::VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH,
            error.trim_end()
        );
        let recent = self.log.len().saturating_sub(ERROR_REPORT_LOG_LINES);
        if recent < self.log.len() {
            report.push_str("\nLast game logs:\n");
            // Each line with its time and turn, as stock reads them off the log pane, one to a
            // line with none after the last.
            let lines: Vec<String> = self
                .log
                .iter()
                .skip(recent)
                .map(|entry| {
                    crate::auto_saves::line_stamp(entry.time.as_deref(), entry.turn.as_deref())
                        + &entry.message
                })
                .collect();
            report.push_str(&lines.join("\n"));
        }
        report
    }

    /// A reply from this device, such as to /ignore, shown in the chat without the server.
    pub fn chat_reply(&mut self, text: String) {
        let id = crate::chat_text::local_id(&self.chat);
        self.receive_chat(ChatEvent {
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

    /// Whether a log line says you cast a spell ("Name casts Card ...").
    fn cast_by_you(&self, pieces: &[LogPiece]) -> bool {
        let (Some(view), Some(me)) = (self.view.as_ref(), self.start.player) else {
            return false;
        };
        let Some(LogPiece::Text(lead)) = pieces.first() else {
            return false;
        };
        view.players
            .iter()
            .find(|player| player.id == me)
            .is_some_and(|player| lead.starts_with(&format!("{} casts ", player.name)))
    }

    /// The spell a log line says another player cast ("Name casts Card ..."): who cast it, and
    /// its object, name and alternative name, as XMage's `GameLog` names it.
    fn cast_by_another(&self, pieces: &[LogPiece]) -> Option<(String, Reveal)> {
        let view = self.view.as_ref()?;
        let LogPiece::Text(lead) = pieces.first()? else {
            return None;
        };
        let caster = view
            .players
            .iter()
            .filter(|player| Some(player.id) != self.start.player)
            .find(|player| lead.starts_with(&format!("{} casts ", player.name)))?
            .name
            .clone();
        let reveal = pieces.iter().find_map(|piece| match piece {
            LogPiece::Object {
                name,
                id,
                alternative,
            } => Some(Reveal {
                id: *id,
                name: alternative.clone().unwrap_or_else(|| name.clone()),
                since: std::time::Instant::now(),
                shown: false,
            }),
            LogPiece::Text(_) => None,
        })?;
        Some((caster, reveal))
    }

    /// XMage sends a permanent's printed card only to its controller (and for tokens), so other
    /// players' creatures get their printed power and toughness from the catalogue, by the
    /// printing's face of the same name: a copy of another card has no such face and stays
    /// untinted. Once for each view that arrives.
    fn fill_printed_stats(&mut self, store: &Store) {
        let Some(view) = &self.view else {
            return;
        };
        if self.stats_view == self.view_id {
            return;
        }
        self.stats_view = self.view_id;
        let wanted = |card: &GameCard| {
            card.original_stats.is_none()
                && !card.face_down
                && !card.token
                && !card.set.is_empty()
                && card.stats.contains('/')
        };
        if !view
            .players
            .iter()
            .flat_map(|player| &player.battlefield)
            .any(wanted)
        {
            return;
        }
        let mut filled = (**view).clone();
        for card in filled
            .players
            .iter_mut()
            .flat_map(|player| player.battlefield.iter_mut())
            .filter(|card| wanted(card))
        {
            let key = (card.set.clone(), card.number.clone(), card.name.clone());
            let printed = self
                .printed_stats
                .entry(key)
                .or_insert_with(|| {
                    let (_, faces) = store
                        .card_by_printing(&card.set, &card.number)
                        .ok()
                        .flatten()?;
                    let face = faces.iter().find(|face| face.name == card.name)?;
                    let stats = face.stats.replace(' ', "");
                    stats.contains('/').then_some(stats)
                })
                .clone();
            card.original_stats = printed;
        }
        self.view = Some(Arc::new(filled));
    }

    /// A choice or result the log line tells, kept to show over its player's seat.
    fn announce(&mut self, pieces: &[LogPiece]) {
        let Some(view) = &self.view else {
            return;
        };
        let line: String = pieces
            .iter()
            .map(|piece| match piece {
                LogPiece::Text(text) => text.as_str(),
                LogPiece::Object { name, .. } => name.as_str(),
            })
            .collect();
        let players: Vec<(Uuid, &str)> = view
            .players
            .iter()
            .map(|player| (player.id, player.name.as_str()))
            .collect();
        let Some((player, text)) = crate::announce::announcement(&line, &players) else {
            return;
        };
        let now = std::time::Instant::now();
        self.announcements
            .retain(|(_, _, at)| at.elapsed().as_secs_f32() < ANNOUNCE_SECONDS);
        // XMage tells a mulligan twice ("decides to take mulligan", then "mulligans down to 6
        // cards"); the second says it all.
        let follows = text.starts_with("Mulligan to") || text == "Free mulligan";
        if follows
            && let Some(last) = self
                .announcements
                .iter_mut()
                .rev()
                .find(|(id, _, _)| *id == player)
            && last.1 == "Mulligan"
        {
            *last = (player, text, now);
            return;
        }
        self.announcements.push((player, text, now));
        if self.announcements.len() > 12 {
            self.announcements.remove(0);
        }
    }

    /// Opens another card hints helper, as the stock player panel's hints button does: up to
    /// five, then the last one comes to the front instead.
    pub(super) fn open_hints(&mut self) {
        if self.hint_windows.len() >= hints::MOST_WINDOWS {
            if let Some(last) = self.hint_windows.last_mut() {
                last.raise = true;
            }
            return;
        }
        self.hint_windows_made += 1;
        self.hint_windows.push(hints::HintsWindow {
            number: self.hint_windows_made,
            ..hints::HintsWindow::default()
        });
    }

    /// Whether this frame's keys belong to something over or beside the game: a dialog, a menu,
    /// or a field other than `own` that you were typing in as the frame began.
    fn keys_taken(&self, context: &egui::Context, own: Option<egui::Id>) -> bool {
        self.menu_open || crate::theme::modal_open(context) || self.typing_beside(context, own)
    }

    /// Whether a field other than `own` has the keyboard, or had it as the frame began.
    fn typing_beside(&self, context: &egui::Context, own: Option<egui::Id>) -> bool {
        let focused = context.memory(|memory| memory.focused());
        [self.typing, focused]
            .into_iter()
            .flatten()
            .any(|field| Some(field) != own)
    }

    /// The chat key (stock F12): into the chat's box, opening the chat, unless a dialog or a
    /// window of choices waits for an answer; out of it when the box has the keyboard. It works while
    /// typing, as stock's does.
    fn chat_key(&mut self, context: &egui::Context) {
        if context.input(|input| self.keymap.pressed(input) == Some(Command::Chat)) {
            self.toggle_chat(context);
        }
    }

    /// Into the chat's box or out of it, for the chat key or a chord bound to it.
    pub(super) fn toggle_chat(&mut self, context: &egui::Context) {
        let input = egui::Id::new(CHAT_INPUT);
        if context.memory(|memory| memory.has_focus(input)) {
            context.memory_mut(|memory| memory.surrender_focus(input));
        } else if self.chat_enabled
            && !self.prompt.as_ref().is_some_and(Prompt::opens_window)
            && !egui::Popup::is_any_open(context)
            && !crate::theme::modal_open(context)
        {
            // The Chat tab, as its click chooses it.
            self.chat_open = true;
            self.log_selected = false;
            self.library_open = false;
            self.mechanics_open = false;
            context.memory_mut(|memory| memory.request_focus(input));
        }
    }

    /// Saves the game's log as the stock client does when a game ends, when that is on; what
    /// went wrong, if anything.
    pub fn save_log(&self, result: &crate::game::GameResult) -> Option<String> {
        if self.replay {
            return None;
        }
        let start = result.game_times.map_or_else(
            || {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis() as i64)
            },
            |(start, _)| start,
        );
        crate::auto_saves::save_game_log(
            &self.saved_log,
            start,
            &result.game_type,
            result.games_in_match,
        )?
        .err()
    }

    /// The F6 auto-pass running in this game, to keep across a disconnect.
    pub fn stack_skip(&self) -> Option<StackSkip> {
        Some(StackSkip {
            game: self.start.game,
            player: self.start.player?,
            runs: self.skipping_stack?,
        })
    }

    /// Goes on showing the auto-pass kept, when it is this game's and seat's; the next view
    /// ends it if its turn is over.
    pub fn resume_stack_skip(&mut self, skip: &StackSkip) {
        if self.start.game == skip.game && self.start.player == Some(skip.player) {
            self.skipping_stack = Some(skip.runs);
        }
    }

    /// Mutes follow the open match tab. Only a reconnect to the same game and seat
    /// inherits chat history and unsent lines.
    pub(crate) fn restore_chat(&mut self, previous: &mut Self) {
        if self.table() != previous.table() || self.watching() != previous.watching() {
            return;
        }
        self.muted = previous.muted;
        self.muted_players = std::mem::take(&mut previous.muted_players);
        if self.game() == previous.game() && self.start.player == previous.start.player {
            self.outbox = std::mem::take(&mut previous.outbox);
            self.chat = std::mem::take(&mut previous.chat);
            crate::chat_text::archive(&mut self.chat);
            self.skipping_stack = previous.skipping_stack;
        }
    }

    pub fn receive_chat(&mut self, mut event: ChatEvent) {
        let game = event.kind == "GAME";
        let known = if game { &self.log } else { &self.chat };
        if known
            .iter()
            .any(|entry| entry.message_id == event.message_id)
        {
            return;
        }
        if let Some(sound) = event.sound.as_deref().and_then(Sound::of_chat) {
            sounds::play(sound);
        }
        if game {
            let pieces = log_pieces(&event.message);
            if self.cast_by_you(&pieces) {
                self.spells_cast += 1;
            }
            if let Some((caster, reveal)) = self.cast_by_another(&pieces) {
                let shown = pieces.iter().find_map(|piece| match piece {
                    LogPiece::Object { name, .. } => Some(name.clone()),
                    LogPiece::Text(_) => None,
                });
                if let Some(spell) = shown {
                    self.casts_told.push((caster, spell));
                }
                self.reveal = Some(reveal);
            }
            self.announce(&pieces);
            if pieces
                .iter()
                .any(|piece| matches!(piece, LogPiece::Object { .. }))
            {
                self.log_links.insert(event.message_id, pieces);
            }
        }
        let entries = if game { &mut self.log } else { &mut self.chat };
        if entries.len() >= 300
            && let Some(old) = entries.pop_front()
        {
            self.log_links.remove(&old.message_id);
        }
        if game {
            self.saved_log.push(crate::auto_saves::LogLine {
                time: event.time.clone(),
                turn: event.turn.clone(),
                html: event.message.clone(),
                colour: event.colour.clone(),
            });
        }
        event.message = plain_text(&event.message);
        if game {
            // GameController.sendPlayerAction calls informPlayers with a coloured
            // player name. Only a later GAME line for this match can settle a request.
            if let Some(prompt) = &mut self.prompt
                && let RollbackStatus::Requested { after } = prompt.rollback
                && event.message_id > after
                && let Some(name) = event
                    .message
                    .trim()
                    .strip_prefix("Rollback request denied by ")
                && prompt.view.players.iter().any(|seat| {
                    Some(seat.id) != self.start.player && seat.name == name && !name.is_empty()
                })
            {
                prompt.rollback = RollbackStatus::Denied(name.to_owned());
            }
            self.commander_damage.note_log(&event);
            self.recording.record_log(&event);
        }
        entries.push_back(event);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: MatchSession<'_>,
        store: &Store,
        images: &mut CardImages,
    ) -> Option<MatchAction> {
        let MatchSession {
            busy,
            preferences,
            full_control,
            keymap,
            auto_tap,
            smart_stops,
            turn_recap,
            auto_pass_buttons,
            ignored,
            test_mode,
        } = session;
        self.test_mode = test_mode;
        self.auto_pass_buttons = auto_pass_buttons;
        self.ignored = ignored;
        self.auto_tap = auto_tap;
        self.smart_stops = smart_stops;
        // Turned off mid-game, the recap showing goes too.
        if !turn_recap {
            self.recap = None;
        }
        self.turn_recap = turn_recap;
        self.preferences = preferences;
        self.full_control = full_control;
        if self.keymap != *keymap {
            self.keymap = keymap.clone();
        }
        self.chat_key(ui.ctx());
        // A sideboard XMage lets you see opens on its seat as pictures, as stock's window of
        // them; asked again, it closes.
        if let Some(player) = self.card_list.as_ref().and_then(|list| list.sideboard_of) {
            self.card_list = None;
            let id = seats::zone_id(player, seats::SIDEBOARD);
            ui.ctx().data_mut(|data| {
                let open = data.get_temp::<bool>(id).unwrap_or(false);
                data.insert_temp(id, !open);
            });
        }
        let escaped = self
            .typed_in
            .filter(|_| ui.input(|input| input.key_pressed(egui::Key::Escape)));
        self.typing = ui.memory(|memory| memory.focused()).or(escaped);
        self.menu_open = egui::Popup::is_any_open(ui.ctx());
        let mut action = None;
        self.modes
            .get_or_insert_with(|| PlayModes::from_preferences(&preferences));
        self.fill_printed_stats(store);
        if let Some(view) = self.view.clone() {
            self.resolve_hands(&view, store);
            if self.deck_terms.is_none()
                && let Some(deck) = &self.deck
            {
                self.deck_terms = Some(deck_terms(deck, store));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.heading(&self.title)
                .on_hover_text(format!("Game {}", self.start.game));
            if !self.watching()
                && !self.local_out()
                && !self.replay
                && ui.button("Phase stops").clicked()
            {
                self.settings = Some(preferences);
            }
            ui.toggle_value(&mut self.chat_open, "Chat and log");
            if self.result.is_some() && ui.button("Game result").clicked() {
                self.result_open = true;
            }
            if !self.replay {
                let steps = self.recording.steps.len();
                if ui
                    .add_enabled(
                        steps > 1,
                        egui::Button::selectable(self.rewind.is_some(), "Rewind"),
                    )
                    .on_hover_text(
                        "Look back over this game step by step, and save it as a replay. The \
                         game goes on meanwhile.",
                    )
                    .clicked()
                {
                    self.rewind = match self.rewind {
                        Some(_) => None,
                        None => Some(steps.saturating_sub(2)),
                    };
                }
            }
            // A game that has ended closes without a word to XMage; leaving one under way is
            // under Game actions, with its warning.
            if self.replay {
                if ui.button("Close replay").clicked() {
                    action = Some(MatchAction::Leave);
                }
            } else if self.ended {
                let label = if self.match_over() {
                    "Close match"
                } else {
                    "Close game"
                };
                if ui
                    .add(theme::primary(label))
                    .on_hover_text(
                        "Close this finished game's window. A match with games left opens its \
                         next game by itself.",
                    )
                    .clicked()
                {
                    action = Some(MatchAction::Close);
                }
            } else if self.watching()
                && ui
                    .add_enabled(!busy, egui::Button::new("Stop watching"))
                    .clicked()
            {
                action = Some(MatchAction::Leave);
            }
            if busy {
                ui.spinner();
            }
            // The auto-passes on buttons of their own, over the game's buttons at the right,
            // when the setting asks for them instead of the Auto-pass menu.
            if self.auto_pass_buttons
                && let Some(player) = self.start.player
                && !self.ended
                && !self.local_out()
                && !self.replay
                && self.rewind.is_none()
            {
                let active = self.view.as_ref().and_then(|view| {
                    view.players
                        .iter()
                        .find(|entry| entry.id == player)
                        .and_then(|entry| entry.skip)
                });
                let width = buttons_width(ui, SKIPS.iter().map(|(skip, _)| skip.label()));
                right_or_own_line(ui, width, |ui, right_to_left| {
                    self.skip_buttons(ui, active, right_to_left, &mut action);
                });
            }
        });
        if let Some(index) = self.rewind
            && !self.recording.steps.is_empty()
        {
            self.show_rewind(ui, index, store, images);
        } else if let Some(view) = self.view.clone() {
            self.show_game(ui, &view, busy, &mut action, store, images);
            self.note_done(action.as_ref());
            // A click of yours besides Cancel attack's own ends it: what you chose then stays.
            if let (Some(taken), Some(sent)) = (&self.cancelling_attack, &action)
                && !matches!(sent, MatchAction::Answer {
                    answer: Answer::Choose(id),
                    ..
                } if taken.last() == Some(id))
            {
                self.cancelling_attack = None;
                self.cancel_next = None;
            }
            if action.is_none()
                && !busy
                && let Some(again) = self.done_again.take()
                && self
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.id == again)
            {
                action = Some(MatchAction::Answer {
                    message_id: again,
                    answer: Answer::Boolean(false),
                });
            } else if action.is_none()
                && !busy
                && let Some((question, attacker)) = self.cancel_next
                && self
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.id == question)
            {
                self.cancel_next = None;
                action = Some(MatchAction::Answer {
                    message_id: question,
                    answer: Answer::Choose(attacker),
                });
            } else if action.is_none()
                && !busy
                && let Some(prompt) = self.smart_pass()
            {
                self.smart_passed = Some(prompt);
                action = Some(MatchAction::Answer {
                    message_id: prompt,
                    answer: Answer::Boolean(false),
                });
            }
        } else {
            ui.horizontal(|ui| {
                if self
                    .server_replay
                    .as_ref()
                    .is_some_and(|p| p.done.is_some())
                {
                    return;
                }
                ui.spinner();
                ui.label("Waiting for XMage to initialize the game…");
            });
        }
        if let Some(list) = &mut self.card_list {
            list.resolve(|set, number| {
                store
                    .card_by_printing(set, number)
                    .ok()
                    .flatten()
                    .map(|(name, _)| name)
            });
        }
        self.show_card_list(ui.ctx(), store);
        if let Some(view) = self.view.clone() {
            let game = (&*view, self.prompt.as_ref(), &self.hands[..], &self.seen);
            self.hint_windows
                .retain_mut(|window| window.show(ui.ctx(), game, (store, images)));
        }
        if let Some(request) = self.requests.front() {
            // A retry may replace an offer between mouse down and mouse up.
            let modal = egui::Id::new(("user-request", request.game, request.message_id));
            egui::Modal::new(modal).show(ui.ctx(), |ui| {
                ui.set_max_width(crate::theme::dialog_width(ui, 420.0));
                // The words scroll in a small window, the buttons staying in sight under them.
                let room = (ui.ctx().content_rect().height() - 150.0).max(80.0);
                crate::theme::dialog_scroll_area(ui, "user-request-words")
                    .max_height(room)
                    .show_scroll(ui, |ui| {
                        ui.heading(if request.title.is_empty() {
                            "Request"
                        } else {
                            &request.title
                        });
                        if !request.requester.is_empty() {
                            ui.strong(&request.requester);
                        }
                        if self.requests.len() > 1 {
                            ui.weak(format!(
                                "{} more waiting after this one",
                                self.requests.len() - 1
                            ));
                        }
                        bold_label(ui, &request.message);
                    });
                ui.horizontal_wrapped(|ui| {
                    for (button, (label, _)) in request.buttons.iter().enumerate() {
                        if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                            action = Some(MatchAction::Request {
                                message_id: request.message_id,
                                button,
                            });
                        }
                    }
                });
            });
        } else {
            self.show_dialogs(ui.ctx(), &mut action);
        }
        // A message queued while a request was out goes once the server has answered.
        if action.is_none()
            && !busy
            && let Some(text) = self.outbox.take_next()
        {
            action = Some(MatchAction::Chat(text));
        }
        self.typed_in = ui
            .memory(|memory| memory.focused())
            .filter(|id| egui::TextEdit::load_state(ui.ctx(), *id).is_some());
        action
    }

    /// Keeps the choice of targets this frame's answer finishes with Done, for the same
    /// question asked again (see `done_sent`).
    fn note_done(&mut self, action: Option<&MatchAction>) {
        let message_id = match action {
            Some(
                MatchAction::Answer {
                    message_id,
                    answer: Answer::Boolean(false),
                }
                | MatchAction::ActionThenAnswer {
                    message_id,
                    answer: Answer::Boolean(false),
                    ..
                },
            ) => *message_id,
            _ => return,
        };
        if let Some(prompt) = &self.prompt
            && prompt.id == message_id
            && let Some(done) = DoneTargets::of(&prompt.kind)
        {
            self.done_sent = Some((message_id, done));
        }
    }

    /// Keeps the last view of your turn that asked you something (`prompted`), and when your
    /// next turn starts, tells what happened since; keeps who holds priority for the waiting
    /// clock.
    fn follow_turns(&mut self, view: &Arc<GameView>, prompted: bool) {
        let holder = &view.priority_player;
        if self
            .waiting_for
            .as_ref()
            .is_none_or(|(name, _)| name != holder)
        {
            // Priority passing from one player to another: the ring fades in on the new holder's seat.
            let seat_of = |name: &str| {
                view.players
                    .iter()
                    .find(|player| player.name == name)
                    .map(|player| player.id)
            };
            if let (Some((before, _)), Some(to)) = (&self.waiting_for, seat_of(holder))
                && let Some(from) = seat_of(before)
                && from != to
            {
                self.priority_move = Some((from, to, std::time::Instant::now()));
            }
            self.waiting_for = Some((holder.clone(), std::time::Instant::now()));
        }
        // A new turn is announced across the table, as MTG Arena does.
        if view.turn > self.seen_turn {
            self.seen_turn = view.turn;
            if !view.active_player.is_empty() {
                self.turn_banner = Some(TurnBanner {
                    turn: view.turn,
                    player: view.active_player.clone(),
                    mine: view.players.iter().any(|player| {
                        Some(player.id) == self.start.player && player.name == view.active_player
                    }),
                    since: std::time::Instant::now(),
                });
            }
        }
        let Some(me) = self.start.player else {
            return;
        };
        let mine = view
            .players
            .iter()
            .any(|player| player.id == me && player.active);
        if self.turn_base.is_some() && !view.combat.is_empty() {
            self.since_base.push(Arc::clone(view));
        }
        if mine && !self.my_turn {
            self.recap_due = true;
        }
        if mine
            && prompted
            && std::mem::take(&mut self.recap_due)
            && let Some(base) = &self.turn_base
        {
            self.recap = crate::recap::recap(base, view, &self.since_base, &self.casts_told, me)
                .filter(|_| self.turn_recap)
                .map(|recap| (recap, std::time::Instant::now()));
        }
        if mine && prompted {
            self.since_base.clear();
            // A spell still on the stack hasn't done anything in the base: if it resolves
            // after your last question of the turn, its damage is told with its cast.
            let mut on_stack: Vec<&str> =
                view.stack.iter().map(|card| card.name.as_str()).collect();
            self.casts_told.retain(|(_, spell)| {
                match on_stack.iter().position(|name| name == spell) {
                    Some(index) => {
                        on_stack.remove(index);
                        true
                    }
                    None => false,
                }
            });
            self.turn_base = Some(Arc::clone(view));
        }
        self.my_turn = mine;
    }

    /// The latest announcements, up to three a seat, beside each player's name and life as a
    /// bubble that takes no clicks; each line fades on its own.
    /// While another player's spell shows large (its right edge `reveal_right`), the bubbles
    /// move beside it, so neither covers the other.
    fn show_announcements(
        &mut self,
        context: &egui::Context,
        positions: &Positions,
        reveal_right: Option<f32>,
    ) {
        self.announcements
            .retain(|(_, _, at)| at.elapsed().as_secs_f32() < ANNOUNCE_SECONDS);
        if self.announcements.is_empty() {
            return;
        }
        let mut seats: Vec<Uuid> = Vec::new();
        for (player, _, _) in &self.announcements {
            if !seats.contains(player) {
                seats.push(*player);
            }
        }
        for player in seats {
            let Some(seat) = positions.players.get(&player) else {
                continue;
            };
            let lines: Vec<(&str, f32)> = self
                .announcements
                .iter()
                .filter(|(id, _, _)| *id == player)
                .map(|(_, text, at)| {
                    let age = at.elapsed().as_secs_f32();
                    let opacity = if crate::effects::fades() {
                        (age / 0.15).min(1.0) * ((ANNOUNCE_SECONDS - age) / 0.8).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    (text.as_str(), opacity)
                })
                .collect();
            let shown = &lines[lines.len().saturating_sub(3)..];
            let bubble = shown
                .iter()
                .map(|(_, opacity)| *opacity)
                .fold(0.0, f32::max);
            let left = reveal_right.map_or(seat.right(), |right| right.max(seat.right())) + 10.0;
            egui::Area::new(egui::Id::new(("announce", self.start.game, player)))
                .order(egui::Order::Middle)
                .fixed_pos(egui::pos2(left, seat.top()))
                .interactable(false)
                .show(context, |ui| {
                    ui.set_opacity(bubble);
                    egui::Frame::new()
                        .fill(Color32::from_black_alpha(220))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            theme::ACCENT.gamma_multiply(0.6),
                        ))
                        .corner_radius(10.0_f32)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_max_width(240.0);
                            for (text, opacity) in shown {
                                ui.label(
                                    RichText::new(*text).color(
                                        theme::TEXT.gamma_multiply(opacity / bubble.max(0.01)),
                                    ),
                                );
                            }
                        });
                });
        }
        context.request_repaint_after(std::time::Duration::from_millis(50));
    }

    /// The recap while it shows.
    fn shown_recap(&self) -> Option<&crate::recap::Recap> {
        self.recap
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs() < RECAP_SECONDS)
            .map(|(recap, _)| recap)
    }

    /// "Waiting for Computer 1 · 0:23" while someone else holds priority, and whether they
    /// have taken a minute or more.
    fn waiting_clock(&self, view: &GameView) -> Option<(String, bool)> {
        if self.ended || self.local_out() || self.prompt.is_some() || self.rewind.is_some() {
            return None;
        }
        let (name, since) = self.waiting_for.as_ref()?;
        let own = view
            .players
            .iter()
            .find(|player| Some(player.id) == self.start.player)
            .map(|player| player.name.as_str());
        if name.is_empty() || Some(name.as_str()) == own {
            return None;
        }
        let seconds = since.elapsed().as_secs();
        Some((
            format!("Waiting for {name} · {}:{:02}", seconds / 60, seconds % 60),
            seconds >= 60,
        ))
    }

    /// The game at an earlier step, read-only, with the game log up to then and the rewind
    /// controls in place of your actions. A new view of the live game keeps arriving underneath.
    fn show_rewind(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        store: &Store,
        images: &mut CardImages,
    ) {
        let last = self.recording.steps.len() - 1;
        let index = index.min(last);
        self.rewind = Some(index);
        let step = self.recording.steps[index].clone();
        let live_view = self.view.replace(Arc::clone(&step.view));
        let live_prompt = self.prompt.take();
        let earlier: VecDeque<ChatEvent> = self.recording.log[..step.log].iter().cloned().collect();
        let live_log = std::mem::replace(&mut self.log, earlier);
        let mut ignored = None;
        self.show_game(ui, &step.view, true, &mut ignored, store, images);
        self.view = live_view;
        self.prompt = live_prompt;
        self.log = live_log;

        if !self.keys_taken(ui.ctx(), None)
            && let Some(index) = self.rewind
        {
            ui.ctx().input(|input| {
                if input.key_pressed(egui::Key::ArrowLeft) {
                    self.rewind = Some(index.saturating_sub(1));
                }
                if input.key_pressed(egui::Key::ArrowRight) {
                    self.rewind = Some((index + 1).min(last));
                }
                if input.key_pressed(egui::Key::Escape) && !self.replay {
                    self.rewind = None;
                }
            });
        }
        if let Some(pending) = &self.replay_file {
            match pending.answer() {
                crate::native_file::Answer::Waiting => {}
                crate::native_file::Answer::Cancelled => self.replay_file = None,
                crate::native_file::Answer::Chosen(mut path) => {
                    self.replay_file = None;
                    // The dialog asked about replacing the name chosen, not this one.
                    let named = path.extension().is_none();
                    if named {
                        path.set_extension(crate::replay::EXTENSION);
                    }
                    self.replay_notice.set(if named && path.exists() {
                        (
                            format!(
                                "{} exists already; save again and choose another name.",
                                path.display()
                            ),
                            true,
                        )
                    } else {
                        match self.recording.save(&path) {
                            Ok(()) => (format!("Saved as {}", path.display()), false),
                            Err(error) => (format!("{error:#}"), true),
                        }
                    });
                }
            }
        }
        if self.rewind.is_none() {
            self.replay_notice.clear();
        }
    }

    /// Back, a slider and forward over the game's steps, the step shown, Save replay… and Back
    /// to the game.
    fn rewind_controls(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.rewind else {
            return;
        };
        let last = self.recording.steps.len().saturating_sub(1);
        let index = index.min(last);
        let mut chosen = index;
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(chosen > 0, egui::Button::new("◀"))
                .on_hover_text("The step before (←)")
                .clicked()
            {
                chosen -= 1;
            }
            ui.add(
                egui::Slider::new(&mut chosen, 0..=last)
                    .show_value(false)
                    .trailing_fill(true),
            );
            if ui
                .add_enabled(chosen < last, egui::Button::new("▶"))
                .on_hover_text("The step after (Right arrow key)")
                .clicked()
            {
                chosen += 1;
            }
            if let Some(step) = self.recording.steps.get(index) {
                ui.label(RichText::new(crate::replay::step_label(&step.view)).strong());
            }
            ui.weak(format!("step {} of {}", index + 1, last + 1));
            if ui
                .add_enabled(
                    self.replay_file.is_none(),
                    egui::Button::new("Save replay…"),
                )
                .on_hover_text(
                    "Keep this game as a file, to open later with Open replay… in the lobby. It \
                     holds what you saw, your own hand included.",
                )
                .clicked()
            {
                let filters = [("XMage Rust replay", &[crate::replay::EXTENSION][..])];
                let name = crate::replay::file_name(&self.recording);
                // In the replays folder, made when first used.
                let folder = crate::locations::remembered(crate::locations::Place::Replays)
                    .filter(|folder| std::fs::create_dir_all(folder).is_ok());
                self.replay_file = Some(match folder {
                    Some(folder) => crate::native_file::save_in(
                        ui.ctx(),
                        "Save the replay",
                        &filters,
                        &name,
                        &folder,
                    ),
                    None => crate::native_file::save(ui.ctx(), "Save the replay", &filters, &name),
                });
            }
            if !self.replay
                && ui
                    .add(theme::primary("Back to the game"))
                    .on_hover_text("Escape")
                    .clicked()
            {
                back = true;
            }
        });
        // Saved, or why not, in a strip of its own under the controls.
        let shown = self.replay_notice.shown(theme::DANGER, theme::MUTED);
        if crate::notice::strip(ui, ("replay-notice", self.start.game), shown).over {
            self.replay_notice.clear();
        }
        self.rewind = if back { None } else { Some(chosen) };
    }
}

/// A choice of targets finished with Done: what it asked, among which, and what was chosen.
#[derive(Debug, Clone, PartialEq)]
struct DoneTargets {
    message: String,
    targets: Vec<Uuid>,
    chosen: Vec<Uuid>,
}

impl DoneTargets {
    /// The choice a Done finishes: one of several targets with some already chosen.
    fn of(kind: &GamePrompt) -> Option<Self> {
        match kind {
            GamePrompt::Target {
                message,
                targets,
                chosen,
                ..
            } if !chosen.is_empty() => Some(Self {
                message: message.clone(),
                targets: targets.clone(),
                chosen: chosen.clone(),
            }),
            _ => None,
        }
    }

    /// Whether `kind` asks the very same again.
    fn asks_again(&self, kind: &GamePrompt) -> bool {
        Self::of(kind).as_ref() == Some(self)
    }
}

/// A server message with its bold words bold, as the stock client's HTML labels show requests
/// ("Allow user <b>Rude</b> for this match to see your hand cards?"). The interface's fonts have
/// no bold face, so a bold word is drawn again a pixel to the right, in the strong text colour,
/// with a pixel of room after it, as a bold face is wider.
fn bold_label(ui: &mut egui::Ui, html: &str) {
    let runs = crate::game::bold_runs(html);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.available_width();
    let (plain, strong) = (ui.visuals().text_color(), ui.visuals().strong_text_color());
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let job = |only_bold: bool| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = width;
        let mut after_bold = false;
        for (text, bold) in &runs {
            let color = match (*bold, only_bold) {
                (true, _) => strong,
                (false, false) => plain,
                (false, true) => egui::Color32::TRANSPARENT,
            };
            let room = if after_bold { pixel } else { 0.0 };
            job.append(text, room, egui::TextFormat::simple(font.clone(), color));
            after_bold = *bold;
        }
        job
    };
    let painter = ui.painter().clone();
    let galley = painter.layout_job(job(false));
    let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    // Read out as the label it replaces.
    let said: String = runs.iter().map(|(text, _)| text.as_str()).collect();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &said));
    painter.galley(rect.min, galley, plain);
    if runs.iter().any(|(_, bold)| *bold) {
        let again = painter.layout_job(job(true));
        painter.galley(rect.min + egui::vec2(pixel, 0.0), again, plain);
    }
}
