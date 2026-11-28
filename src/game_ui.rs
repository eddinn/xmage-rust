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
const DEFAULT_CARD_WIDTH: f32 = 140.0;
/// The right column's width and the gap between the table, its seats and the column.
const COLUMN_WIDTH: f32 = 300.0;
const LAYOUT_GAP: f32 = 10.0;
/// The widest the priority actions are taken to be, and their width before it's measured.
const ACTION_BAR_LIMIT: f32 = 640.0;
const ACTION_BAR_WIDTH: f32 = 460.0;
/// Each seat's sidebar with the player's name, life and counts.
const SIDEBAR_WIDTH: f32 = 168.0;
/// Stack cards shrink to fit the column down to this width; past it the column scrolls.
const STACK_MIN_WIDTH: f32 = 96.0;
/// How long a life total glows and shows its change after it moves.
const LIFE_FLASH_SECONDS: f64 = 1.4;
/// How long a change floats up off a card.
const FLOAT_SECONDS: f32 = 1.6;
/// How long a card takes to fly to a graveyard or exile, and a bolt to its target.
const DEPART_SECONDS: f32 = 0.55;
/// Between cards leaving the stack together, so they go one after another, top first.
const DEPART_STAGGER: f32 = 0.22;

/// How long a cast spell rises to the middle of the table, and holds there.
const CAST_RISE_SECONDS: f32 = 0.25;
const CAST_HOLD_SECONDS: f32 = 0.3;
/// How long an attacker's strike lasts, and the gap between one attacker's and the next.
const STRIKE_SECONDS: f64 = 0.3;
const STRIKE_GAP: f64 = 0.35;

/// A spell you cast, rising from your hand to the middle of the table, then going to the stack.
struct CastFlight {
    stack_id: Uuid,
    card: GameCard,
    start: std::time::Instant,
    /// Where its card was in your hand, when the view that cast it came.
    from: Option<egui::Rect>,
    /// Whether the stack's card has been set to glide in from the middle of the table.
    seeded: bool,
}

/// Where a cast spell holds in the middle of the table: as large as another player's spell
/// shows.
fn cast_centre(table: egui::Rect) -> egui::Rect {
    let width = (table.height() * 0.5).clamp(150.0, 260.0);
    egui::Rect::from_center_size(
        table.center(),
        egui::vec2(width, width * board::CARD_ASPECT),
    )
}

/// The spells you cast between two views: a new object on the stack (not an ability) whose
/// name a card that left your hand has. A spell on the stack has its own object in XMage, so it
/// pairs with the hand card by name: the stack object, the hand card and the spell's card.
fn own_casts(before: &GameView, after: &GameView) -> Vec<(Uuid, Uuid, GameCard)> {
    let mut left_hand: Vec<&GameCard> = before
        .hand
        .iter()
        .filter(|card| !after.hand.iter().any(|now| now.id == card.id))
        .collect();
    let mut found = Vec::new();
    for card in after.stack.iter().filter(|card| !card.ability) {
        if before.stack.iter().any(|old| old.id == card.id) {
            continue;
        }
        if let Some(index) = left_hand.iter().position(|old| old.name == card.name) {
            found.push((card.id, left_hand.remove(index).id, card.clone()));
        }
    }
    found
}

/// The permanents that came down from the stack between two views: each spell that left the
/// stack, paired by name with a permanent new on the battlefield (the permanent and the spell).
fn drops(before: &GameView, after: &GameView) -> Vec<(Uuid, Uuid)> {
    let on_before: HashSet<Uuid> = before
        .players
        .iter()
        .flat_map(|seat| seat.battlefield.iter().map(|card| card.id))
        .collect();
    let mut new: Vec<&GameCard> = after
        .players
        .iter()
        .flat_map(|seat| &seat.battlefield)
        .filter(|card| !on_before.contains(&card.id))
        .collect();
    let mut found = Vec::new();
    for spell in before.stack.iter().filter(|card| !card.ability) {
        if after.stack.iter().any(|now| now.id == spell.id) {
            continue;
        }
        if let Some(index) = new.iter().position(|card| card.name == spell.name) {
            found.push((new.remove(index).id, spell.id));
        }
    }
    found
}

/// The attackers in combat, in order, each with the player or permanent it attacks.
fn attackers_in_order(view: &GameView) -> Vec<(Uuid, Option<Uuid>)> {
    view.combat
        .iter()
        .flat_map(|group| {
            group
                .attackers
                .iter()
                .map(move |card| (card.id, group.defender_id))
        })
        .collect()
}

/// A card leaving for a graveyard or exile, or a bolt from a resolving spell to a target.
struct Departure {
    card: GameCard,
    kind: DepartureKind,
    /// When it starts: a card leaving the stack waits for those above it.
    start: std::time::Instant,
    /// Where the card was last drawn, read once when the flight begins.
    from: Option<egui::Rect>,
    /// Where a bolt lands, read once: its target may leave the table as it resolves.
    to: Option<egui::Rect>,
}

enum DepartureKind {
    /// To this seat's Graveyard or Exile button.
    Zone(Uuid, &'static str),
    /// A bolt to this object or player.
    Bolt(Uuid),
}

/// What left between two views: each permanent, spell or card in your hand that went to a
/// graveyard or exile, flying to that seat's zone; each spell or ability that left the stack
/// with targets sends a bolt to each. What leaves the stack goes one after another, top first.
fn departures(before: &GameView, after: &GameView, now: std::time::Instant) -> Vec<Departure> {
    let mut found = Vec::new();
    let destination = |id: Uuid| {
        after.players.iter().find_map(|seat| {
            if seat.graveyard.iter().any(|card| card.id == id) {
                Some((seat.id, "Graveyard"))
            } else if seat.exile.iter().any(|card| card.id == id) {
                Some((seat.id, "Exile"))
            } else {
                None
            }
        })
    };
    // A spell on the stack has its own object (XMage's `Spell` takes its ability's id), so a
    // spell that resolved is found among the cards new in a graveyard or exile by its name.
    let mut arrivals: Vec<(Uuid, &'static str, &str)> = Vec::new();
    for seat in &after.players {
        let old = before.players.iter().find(|old| old.id == seat.id);
        for (zone, cards, known) in [
            ("Graveyard", &seat.graveyard, old.map(|old| &old.graveyard)),
            ("Exile", &seat.exile, old.map(|old| &old.exile)),
        ] {
            for card in cards {
                if !known.is_some_and(|known| known.iter().any(|was| was.id == card.id)) {
                    arrivals.push((seat.id, zone, card.name.as_str()));
                }
            }
        }
    }
    let still_on_stack = |id: Uuid| after.stack.iter().any(|card| card.id == id);
    let left: Vec<&GameCard> = before
        .stack
        .iter()
        .filter(|card| !still_on_stack(card.id))
        .collect();
    // A spell another object that left the stack targeted was most likely countered, so it
    // sends no bolt to its own targets.
    let countered: HashSet<Uuid> = left
        .iter()
        .flat_map(|card| card.targets.iter().copied())
        .collect();
    // A name is matched only when one spell of it left and one card of it arrived, so two
    // players' spells of the same name never fly to each other's graveyard.
    let once = |name: &str| {
        left.iter()
            .filter(|card| !card.ability && card.name == name)
            .count()
            == 1
            && arrivals
                .iter()
                .filter(|(_, _, known)| *known == name)
                .count()
                == 1
    };
    for (index, card) in before.stack.iter().enumerate() {
        if still_on_stack(card.id) {
            continue;
        }
        let start = now + std::time::Duration::from_secs_f32(DEPART_STAGGER * index as f32);
        let targets: &[Uuid] = if countered.contains(&card.id) {
            &[]
        } else {
            &card.targets
        };
        for target in targets {
            found.push(Departure {
                card: card.clone(),
                kind: DepartureKind::Bolt(*target),
                start,
                from: None,
                to: None,
            });
        }
        let by_name = || {
            if card.ability || !once(&card.name) {
                return None;
            }
            arrivals
                .iter()
                .find(|(_, _, name)| *name == card.name)
                .map(|(seat, zone, _)| (*seat, *zone))
        };
        if let Some((seat, zone)) = destination(card.id).or_else(by_name) {
            found.push(Departure {
                card: card.clone(),
                kind: DepartureKind::Zone(seat, zone),
                start: start + std::time::Duration::from_secs_f32(0.1),
                from: None,
                to: None,
            });
        }
    }
    let elsewhere = before
        .players
        .iter()
        .flat_map(|seat| &seat.battlefield)
        .chain(&before.hand);
    for card in elsewhere {
        if let Some((seat, zone)) = destination(card.id) {
            found.push(Departure {
                card: card.clone(),
                kind: DepartureKind::Zone(seat, zone),
                start: now,
                from: None,
                to: None,
            });
        }
    }
    found
}

/// How long the priority ring takes to travel from one seat to the next.
const PRIORITY_MOVE_SECONDS: f32 = 0.45;
/// How long the Victory or Defeat banner holds before it fades over a second.
const BANNER_SECONDS: f64 = 4.0;

/// A player's last life total and when it last changed, for the life flash.
#[derive(Clone, Copy)]
struct LifeMark {
    value: i64,
    change: i64,
    at: f64,
}

/// What a permanent showed last, to float what changed off it: damage marked, power and
/// toughness, and counters.
#[derive(Clone, PartialEq)]
struct CardNumbers {
    damage: i64,
    stats: String,
    counters: Vec<(String, i64)>,
}

/// The changes worth floating off a card between two of its states, in words a player reads
/// at a glance: "-3" for damage (as damage is life lost), "+2/+2" or "-1/-1" for power and
/// toughness, and "+1 +1/+1" for a counter added. Damage that wears off at the end of the turn
/// and counters removed float nothing.
fn number_changes(before: &CardNumbers, after: &CardNumbers) -> Vec<(String, bool)> {
    let mut changes = Vec::new();
    if after.damage > before.damage {
        changes.push((format!("-{}", after.damage - before.damage), false));
    }
    let numbers = |stats: &str| {
        let (power, toughness) = stats.split_once('/')?;
        Some((
            power.trim().parse::<i64>().ok()?,
            toughness.trim().parse::<i64>().ok()?,
        ))
    };
    if let (Some(old), Some(new)) = (numbers(&before.stats), numbers(&after.stats))
        && old != new
    {
        let (power, toughness) = (new.0 - old.0, new.1 - old.1);
        changes.push((format!("{power:+}/{toughness:+}"), power + toughness >= 0));
    }
    for (name, count) in &after.counters {
        let old = before
            .counters
            .iter()
            .find(|(known, _)| known == name)
            .map_or(0, |(_, count)| *count);
        if *count > old {
            changes.push((format!("+{} {name}", count - old), true));
        }
    }
    changes
}

/// Whether Arena's mute hides a chat line: talk from another player. Your own lines, server
/// notices and whispers stay.
fn muted_line(entry: &ChatEvent, me: Option<&str>) -> bool {
    entry.kind == "TALK" && !entry.sender.is_empty() && Some(entry.sender.as_str()) != me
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
    prompt: Option<Prompt>,
    status: Option<String>,
    ended: bool,
    holding: bool,
    settings: Option<GamePreferences>,
    confirmation: Option<PlayerAction>,
    /// A request XMage asks you to answer, such as a rollback or a request to see your hand.
    request: Option<UserRequest>,
    /// This game's mana payment and hand request settings, from the preferences at first.
    modes: Option<PlayModes>,
    /// Other players' hands you may see, completed from the catalogue.
    hands: Vec<CardZone>,
    /// Catalogue lookups for shown hands, by set and collector number.
    printings: HashMap<(String, String), Option<GameCard>>,
    /// Catalogue lookups for cards a choice names, by name.
    named: HashMap<String, Option<GameCard>>,
    /// The deck you play this game with, when the lobby knows it.
    deck: Option<Deck>,
    /// The words your deck's cards carry (names, types, subtypes, colours), each with how many
    /// cards carry it, read from the catalogue once.
    deck_terms: Option<HashMap<String, u32>>,
    messages: VecDeque<String>,
    error: Option<String>,
    result: Option<GameResult>,
    result_open: bool,
    card_list: Option<CardList>,
    /// The card open in the inspector, kept up to date while it stays in view.
    inspected: Option<GameCard>,
    /// How wide the priority actions were last drawn, to decide where they fit.
    action_width: f32,
    /// Where the ability menu opens for the ability prompt with this ID: at the pointer when
    /// the prompt came, which is on the card that was clicked.
    ability_anchor: Option<(i64, egui::Pos2)>,
    motion: Motion,
    life: HashMap<Uuid, LifeMark>,
    chat_enabled: bool,
    chat_open: bool,
    chat_input: String,
    chat: VecDeque<ChatEvent>,
    log: VecDeque<ChatEvent>,
    log_selected: bool,
    /// MTG Arena's mute: other players' talk in this match is hidden.
    muted: bool,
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
    /// The objects each game log line names, by message, for the card on hover.
    log_links: HashMap<i64, Vec<LogPiece>>,
    keymap: Keymap,
    chord: Chord,
    /// Your saved stops and whether full control overrides them, as the lobby last sent them.
    preferences: GamePreferences,
    full_control: bool,
    /// Whether a text field had the keyboard when the frame began, so the Enter that sends a
    /// chat line doesn't also pass the turn.
    typing: bool,
    /// A question arrived that the lobby may sound when the game isn't in front of you.
    attention: bool,
    /// When the result's banner first showed.
    banner_since: Option<f64>,
    /// Another player's spell to show large for a moment, as MTG Arena shows what an opponent
    /// casts: the object the log names, its name, and when the line arrived.
    reveal: Option<(Option<Uuid>, String, Option<String>, std::time::Instant)>,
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
    /// Where to save the replay, while the save dialog is open.
    replay_file: Option<crate::native_file::Pending>,
    /// What saving the replay did.
    replay_notice: Option<(String, bool)>,
    /// The last view of your turn and how many steps the recording had then, so your next turn
    /// can tell what happened in between.
    turn_base: Option<(Arc<GameView>, usize)>,
    /// Whether the last view was of your turn.
    my_turn: bool,
    /// What happened since your last turn, told when your turn starts, and when it was.
    recap: Option<(crate::recap::Recap, std::time::Instant)>,
    /// The permanents on the battlefield in the last view, and the turn each came in, for the
    /// mark on those that entered this turn.
    on_battlefield: Option<HashSet<Uuid>>,
    entered: HashMap<Uuid, i64>,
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
    /// Cards on their way to a graveyard or exile, and bolts from resolving spells to their
    /// targets, with where each started once known.
    departures: Vec<Departure>,
    /// Your spells rising from your hand to the middle of the table before they go to the stack.
    casts: Vec<CastFlight>,
    /// Cards just drawn, to slide out of your library; permanents come down from the stack,
    /// with the spell they came from.
    pending_slides: Vec<Uuid>,
    pending_drops: Vec<(Uuid, egui::Rect)>,
    /// Attackers striking one at a time at combat damage (attacker, when it strikes), and when
    /// each defender is hit last, so life changes with the hit; the step they were made for.
    strikes: HashMap<Uuid, f64>,
    hits: HashMap<Uuid, f64>,
    strike_step: Option<(i64, String)>,
    /// Combat damage by each commander to each player, by (player, commander card), kept while
    /// the commander is where its text isn't shown (its library, another hand, the stack).
    commander_damage: HashMap<(Uuid, Uuid), (Uuid, String, i64)>,
    /// Priority passing between two seats, and when, for the ring that travels between them.
    priority_move: Option<(Uuid, Uuid, std::time::Instant)>,
    /// Your deck's cards' type lines by name, read from the catalogue once.
    library_types: Option<HashMap<String, String>>,
    /// Passing by yourself when nothing can be played (smart stops), and the prompt it last
    /// answered, so each is answered once.
    smart_stops: bool,
    smart_passed: Option<i64>,
    /// Whether your turn starts with a recap of the others' turns (a setting).
    turn_recap: bool,
    /// Printed power and toughness from the catalogue by set, number and name, for the
    /// permanents XMage sends no printed card for, and the view they were last filled in.
    printed_stats: HashMap<(String, String, String), Option<String>>,
    stats_view: Option<i64>,
    /// The table's deck format, for your record.
    format: String,
    /// The game in numbers, counted when the result arrives.
    stats: Option<crate::match_stats::MatchStats>,
}

/// How long the recap shows and new permanents glow.
const RECAP_SECONDS: u64 = 20;
/// How long a new turn's banner shows, the last part fading.
const TURN_BANNER_SECONDS: f32 = 1.8;
/// How long an announcement stays over a seat, the last part fading.
const ANNOUNCE_SECONDS: f32 = 5.0;
/// How long cards you drew show large before they join the hand.
const DRAWN_SECONDS: f32 = 1.6;
/// How long a new question's glow breathes and new arrows flow before they hold still.
const GLOW_SECONDS: f32 = 4.0;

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
    Leave,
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
            prompt: None,
            status: None,
            ended: false,
            holding: false,
            settings: None,
            confirmation: None,
            request: None,
            modes: None,
            hands: Vec::new(),
            printings: HashMap::new(),
            named: HashMap::new(),
            deck: None,
            deck_terms: None,
            messages: VecDeque::new(),
            error: None,
            result: None,
            result_open: false,
            card_list: None,
            inspected: None,
            action_width: ACTION_BAR_WIDTH,
            ability_anchor: None,
            motion: Motion::default(),
            life: HashMap::new(),
            chat_open: true,
            chat_input: String::new(),
            chat: VecDeque::new(),
            log: VecDeque::new(),
            log_selected: false,
            muted: false,
            shortcuts_open: false,
            auto_paying: false,
            auto_paid: None,
            auto_paid_message: None,
            auto_tap: false,
            log_links: HashMap::new(),
            keymap: Keymap::default(),
            chord: Chord::default(),
            preferences: GamePreferences::default(),
            full_control: false,
            typing: false,
            attention: false,
            banner_since: None,
            reveal: None,
            drawn: None,
            hand_order: Vec::new(),
            drawn_view: None,
            view_at: 0.0,
            recording: crate::replay::Recording::new(&title_for_recording),
            rewind: None,
            replay: false,
            replay_file: None,
            replay_notice: None,
            turn_base: None,
            my_turn: false,
            recap: None,
            on_battlefield: None,
            entered: HashMap::new(),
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
            commander_damage: HashMap::new(),
            casts: Vec::new(),
            pending_slides: Vec::new(),
            pending_drops: Vec::new(),
            strikes: HashMap::new(),
            hits: HashMap::new(),
            strike_step: None,
            departures: Vec::new(),
            library_types: None,
            smart_stops: false,
            smart_passed: None,
            turn_recap: true,
            printed_stats: HashMap::new(),
            stats_view: None,
            format: String::new(),
            stats: None,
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
    pub fn from_replay(recording: crate::replay::Recording) -> Self {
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

    /// A replay opened from a file, not a game on the server.
    pub fn is_replay(&self) -> bool {
        self.replay
    }

    /// Whether a question arrived since the last call, for the stock "feedback needed" sound.
    pub fn take_attention(&mut self) -> bool {
        std::mem::take(&mut self.attention)
    }

    pub fn game(&self) -> Uuid {
        self.start.game
    }

    /// The deck you play with, so choices can put your own cards and types first.
    pub fn set_deck(&mut self, deck: Option<Deck>) {
        self.deck = deck;
        self.deck_terms = None;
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

    pub fn update(&mut self, mut event: GameEvent) {
        if self.start.game != event.game || self.ended {
            return;
        }
        let newest = self.view_id.is_none_or(|latest| event.message_id >= latest);
        if newest {
            let before = self.on_battlefield.clone();
            event.view = mark_entered(&event.view, &mut self.on_battlefield, &mut self.entered);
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
                    if let DepartureKind::Bolt(target) = departure.kind {
                        departure.to = self.motion.last_rect(target);
                    }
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
            for (target, commander, name, amount) in commander_damage(&event.view) {
                self.commander_damage
                    .insert((target, commander), (target, name, amount));
            }
            self.view = Some(Arc::clone(&event.view));
            self.view_id = Some(event.message_id);
            self.recording.record_view(&event.view);
            self.follow_turns(&event.view);
        }
        match event.kind {
            GameUpdate::Init => sounds::play(Sound::GameStarted),
            GameUpdate::Prompt(kind) => {
                self.attention = true;
                if matches!(kind, GamePrompt::Select { combat: None, .. }) {
                    self.holding = false;
                }
                self.prompt = Some(Prompt::new(event.message_id, kind, event.view));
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
                self.request = None;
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
            _ => {}
        }
    }

    pub fn receive_request(&mut self, request: UserRequest) {
        self.request = Some(request);
    }

    pub fn request_replied(&mut self, message_id: i64) {
        if self
            .request
            .as_ref()
            .is_some_and(|request| request.message_id == message_id)
        {
            self.request = None;
        }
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
    }

    pub fn receive_error(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn receive_result(&mut self, result: GameResult) {
        if result.game == self.start.game {
            sounds::play(if result.won {
                Sound::PlayerWon
            } else {
                Sound::PlayerLost
            });
            self.result = Some(result);
            self.result_open = true;
            if let Some(me) = self.start.player {
                let steps: Vec<Arc<GameView>> = self
                    .recording
                    .steps
                    .iter()
                    .map(|step| Arc::clone(&step.view))
                    .collect();
                self.stats = crate::match_stats::stats(&steps, me);
            }
        }
    }

    pub fn show_cards(&mut self, list: CardList) {
        self.card_list = Some(list);
    }

    /// The server's error text plus the latest game log lines, as the stock client reports it.
    fn error_report(&self, error: &str) -> String {
        let mut report = error.trim_end().to_owned();
        let recent = self.log.len().saturating_sub(ERROR_REPORT_LOG_LINES);
        if recent < self.log.len() {
            report.push_str("\n\nLast game log entries:\n");
            for entry in self.log.iter().skip(recent) {
                report.push_str(&entry.message);
                report.push('\n');
            }
        }
        report
    }

    pub fn chat_sent(&mut self) {
        self.chat_input.clear();
    }

    /// A reply from this device, such as to /ignore, shown in the chat without the server.
    pub fn chat_reply(&mut self, text: String) {
        self.chat_input.clear();
        let id = -(self.chat.len() as i64) - 1;
        self.receive_chat(ChatEvent {
            room: Uuid::nil(),
            message_id: id,
            kind: "USER_INFO".into(),
            sender: String::new(),
            message: text,
            sound: None,
        });
    }

    /// The spell a log line says another player cast ("Name casts Card ..."): its object, name
    /// and alternative name, as XMage's `GameLog` names it.
    fn cast_by_another(
        &self,
        pieces: &[LogPiece],
    ) -> Option<(Option<Uuid>, String, Option<String>, std::time::Instant)> {
        let view = self.view.as_ref()?;
        let LogPiece::Text(lead) = pieces.first()? else {
            return None;
        };
        let by_another = view
            .players
            .iter()
            .filter(|player| Some(player.id) != self.start.player)
            .any(|player| lead.starts_with(&format!("{} casts ", player.name)));
        if !by_another {
            return None;
        }
        pieces.iter().find_map(|piece| match piece {
            LogPiece::Object {
                name,
                id,
                alternative,
            } => Some((
                *id,
                name.clone(),
                alternative.clone(),
                std::time::Instant::now(),
            )),
            LogPiece::Text(_) => None,
        })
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

    /// Every other player's hand as a row of card backs peeking in from the far edge of their
    /// seat, as MTG Arena shows the opponent's hand; cards you have been shown (a hand you may
    /// see) lie face up among them. It takes no clicks and covers only the seat's edge.
    fn hand_edges(
        &self,
        ui: &mut egui::Ui,
        view: &GameView,
        player: Option<Uuid>,
        area: egui::Rect,
        images: &mut CardImages,
    ) {
        let seats: Vec<&GamePlayer> = view
            .players
            .iter()
            .filter(|seat| Some(seat.id) != player)
            .collect();
        let count = seats.len() + usize::from(player.is_some());
        let regions = board::seat_regions(area, count, LAYOUT_GAP);
        let painter = ui.painter().clone();
        for (seat, region) in seats.iter().zip(&regions) {
            let shown: &[GameCard] = self
                .hands
                .iter()
                .find(|hand| hand.label == seat.name)
                .map_or(&[], |hand| &hand.cards);
            let total = usize::try_from(seat.hand_count)
                .unwrap_or(0)
                .max(shown.len());
            if total == 0 || seat.left {
                continue;
            }
            // Peeking cards: under a third of each shows below the seat's top edge, beside the
            // sidebar.
            let width = (region.height() * 0.32).clamp(36.0, 64.0);
            let size = egui::vec2(width, width * board::CARD_ASPECT);
            let room = region.width() - SIDEBAR_WIDTH - 3.0 * board::SEAT_MARGIN;
            let cards = total.min(12);
            let step = if cards > 1 {
                ((room * 0.6 - size.x) / (cards - 1) as f32).min(size.x * 0.78)
            } else {
                0.0
            };
            let row = size.x + step * (cards - 1) as f32;
            let left =
                region.left() + SIDEBAR_WIDTH + 2.0 * board::SEAT_MARGIN + (room - row) / 2.0;
            let peek = size.y * 0.3;
            let clip = egui::Rect::from_min_max(
                region.min,
                egui::pos2(region.right(), region.top() + peek + 2.0),
            );
            let painter = painter.with_clip_rect(clip.intersect(ui.clip_rect()));
            for index in 0..cards {
                // A card you know shows its top, where its name is; a back shows its edge.
                let top = if shown.get(index).is_some() {
                    region.top()
                } else {
                    region.top() + peek - size.y
                };
                let rect =
                    egui::Rect::from_min_size(egui::pos2(left + step * index as f32, top), size);
                painter.rect_filled(rect.expand(1.0), 4.0_f32, Color32::from_black_alpha(170));
                match shown.get(index) {
                    Some(card) => {
                        let mut child =
                            ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt((
                                "hand-edge",
                                seat.id,
                                index,
                            )));
                        child.set_clip_rect(clip.intersect(ui.clip_rect()));
                        board::printing_picture(
                            &child,
                            rect,
                            &card.name,
                            (&card.set, &card.number, card.token),
                            images,
                        );
                    }
                    None => board::paint_card_back(&painter, rect),
                }
            }
        }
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
            if let Some(reveal) = self.cast_by_another(&pieces) {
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
        event.message = plain_text(&event.message);
        if game {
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
        } = session;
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
        self.typing = ui.ctx().wants_keyboard_input();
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
            if !self.watching() && !self.replay && ui.button("Phase stops").clicked() {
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
            let leave = if self.replay {
                "Close replay"
            } else if self.watching() {
                "Stop watching"
            } else {
                "Leave match"
            };
            if ui
                .add_enabled(!busy || self.replay, egui::Button::new(leave))
                .clicked()
            {
                action = Some(MatchAction::Leave);
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some(index) = self.rewind
            && !self.recording.steps.is_empty()
        {
            self.show_rewind(ui, index, store, images);
        } else if let Some(view) = self.view.clone() {
            self.show_game(ui, &view, busy, &mut action, store, images);
            if action.is_none()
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
        self.show_card_list(ui.ctx());
        if let Some(request) = &self.request {
            egui::Modal::new(egui::Id::new("user-request")).show(ui.ctx(), |ui| {
                ui.set_max_width(420.0);
                ui.heading(if request.title.is_empty() {
                    "Request"
                } else {
                    &request.title
                });
                if !request.requester.is_empty() {
                    ui.strong(&request.requester);
                }
                ui.label(plain_text(&request.message));
                ui.horizontal(|ui| {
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
        action
    }

    /// Keeps the last view of your turn, and when your next turn starts, tells what happened in
    /// between; keeps who holds priority for the waiting clock.
    fn follow_turns(&mut self, view: &Arc<GameView>) {
        let holder = &view.priority_player;
        if self
            .waiting_for
            .as_ref()
            .is_none_or(|(name, _)| name != holder)
        {
            // Priority passing from one player to another: a ring travels between their seats.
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
        if mine
            && !self.my_turn
            && let Some((base, step)) = &self.turn_base
        {
            let between: Vec<Arc<GameView>> = self
                .recording
                .steps
                .iter()
                .skip(*step)
                .map(|step| Arc::clone(&step.view))
                .collect();
            self.recap = crate::recap::recap(base, view, &between, me)
                .filter(|_| self.turn_recap)
                .map(|recap| (recap, std::time::Instant::now()));
        }
        if mine {
            self.turn_base = Some((Arc::clone(view), self.recording.steps.len()));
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
        if self.ended || self.prompt.is_some() || self.rewind.is_some() {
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

        if !self.typing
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
                    if path.extension().is_none() {
                        path.set_extension(crate::replay::EXTENSION);
                    }
                    self.replay_notice = Some(match self.recording.save(&path) {
                        Ok(()) => (format!("Saved as {}", path.display()), false),
                        Err(error) => (format!("{error:#}"), true),
                    });
                }
            }
        }
        if self.rewind.is_none() {
            self.replay_notice = None;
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
                .on_hover_text("The step after (→)")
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
                self.replay_file = Some(crate::native_file::save(
                    ui.ctx(),
                    "Save the replay",
                    &[("XMage Rust replay", &[crate::replay::EXTENSION])],
                    &crate::replay::file_name(&self.recording),
                ));
            }
            if !self.replay
                && ui
                    .add(theme::primary("Back to the game"))
                    .on_hover_text("Escape")
                    .clicked()
            {
                back = true;
            }
            if let Some((notice, error)) = &self.replay_notice {
                ui.colored_label(if *error { theme::DANGER } else { theme::MUTED }, notice);
            }
        });
        self.rewind = if back { None } else { Some(chosen) };
    }

    fn show_game(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        busy: bool,
        action: &mut Option<MatchAction>,
        store: &Store,
        images: &mut CardImages,
    ) {
        let player = self.start.player;
        let now = ui.ctx().input(|input| input.time);
        if self.drawn_view != self.view_id {
            self.drawn_view = self.view_id;
            self.view_at = now;
            // At combat damage the attackers strike one after another, and each defender's
            // life changes as the last strike at them lands.
            let damage = matches!(view.step.as_str(), "COMBAT_DAMAGE" | "FIRST_COMBAT_DAMAGE");
            let key = (view.turn, view.step.clone());
            if damage
                && crate::effects::moves()
                && self.rewind.is_none()
                && self.strike_step.as_ref() != Some(&key)
            {
                self.strike_step = Some(key);
                self.strikes.clear();
                self.hits.clear();
                let gap = crate::effects::seconds(STRIKE_GAP);
                let length = crate::effects::seconds(STRIKE_SECONDS);
                for (index, (attacker, defender)) in
                    attackers_in_order(view).into_iter().enumerate()
                {
                    let start = now + gap * index as f64;
                    self.strikes.insert(attacker, start);
                    if let Some(defender) = defender {
                        self.hits.insert(defender, start + length * 0.5);
                    }
                }
            }
        }
        let clock_elapsed = now - self.view_at;
        self.motion.begin(now);
        for seat in &view.players {
            let mark = self.life.entry(seat.id).or_insert(LifeMark {
                value: seat.life,
                change: 0,
                at: f64::NEG_INFINITY,
            });
            if mark.value != seat.life {
                // When attackers are striking this player, the change comes with the last hit.
                let at = self
                    .hits
                    .get(&seat.id)
                    .copied()
                    .filter(|hit| *hit > now)
                    .unwrap_or(now);
                *mark = LifeMark {
                    value: seat.life,
                    change: seat.life - mark.value,
                    at,
                };
            }
        }
        // What changed on each permanent since the last view floats off it for a moment.
        let mut still_here = HashSet::new();
        for card in view.players.iter().flat_map(|seat| &seat.battlefield) {
            still_here.insert(card.id);
            let numbers = CardNumbers {
                damage: card.damage,
                stats: card.stats.clone(),
                counters: card.counters.clone(),
            };
            match self.card_numbers.get(&card.id) {
                Some(before) if *before != numbers && crate::effects::fades() => {
                    for (text, good) in number_changes(before, &numbers) {
                        self.floating.push((card.id, text, good, now));
                    }
                }
                _ => {}
            }
            self.card_numbers.insert(card.id, numbers);
        }
        self.card_numbers.retain(|id, _| still_here.contains(id));
        self.floating
            .retain(|(_, _, _, at)| now - at < crate::effects::seconds(f64::from(FLOAT_SECONDS)));
        let mut positions = Positions::default();
        let attackers: HashSet<Uuid> = view
            .combat
            .iter()
            .flat_map(|group| &group.attackers)
            .map(|card| card.id)
            .collect();
        let blockers: HashSet<Uuid> = view
            .combat
            .iter()
            .flat_map(|group| &group.blockers)
            .map(|card| card.id)
            .collect();
        let local = view.players.iter().find(|entry| Some(entry.id) == player);
        let enabled = player.is_some()
            && !busy
            && !self.ended
            && self.settings.is_none()
            && self.confirmation.is_none()
            && self.request.is_none();
        // One fixed line: whose turn it is, the steps, and your priority actions on the right.
        let placed = ui
            .horizontal(|ui| {
                theme::pill(ui, format!("Turn {}", view.turn), theme::ACCENT);
                if !view.active_player.is_empty() {
                    theme::pill(ui, format!("{}'s turn", view.active_player), theme::TEXT);
                }
                if !view.priority_player.is_empty() {
                    theme::pill(
                        ui,
                        format!("Priority · {}", view.priority_player),
                        theme::WARNING,
                    );
                }
                // Full control, holding priority and auto-pass show on their own buttons, so
                // this line keeps its width and the screen never shifts.
                ui.add_space(6.0);
                let marks = local.map(|entry| StopMarks {
                    preferences: self.preferences,
                    own_turn: entry.name == view.active_player,
                    editable: !busy && !self.ended,
                });
                if let Some(changed) = phase_strip(ui, &view.step, marks) {
                    *action = Some(MatchAction::Preferences(changed));
                }
                if player.is_none()
                    && let Some(status) = &self.status
                {
                    theme::pill(ui, status, theme::MUTED);
                }
                // Your actions sit at the right end when there's room for them, measured last
                // frame; a narrow window gives them a row of their own instead of overlapping.
                if player.is_some()
                    && self.rewind.is_none()
                    && ui.available_width() >= self.action_width + 12.0
                {
                    let bar =
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let start = ui.cursor().right();
                            self.action_bar(ui, enabled, view, local, action);
                            start - ui.min_rect().left()
                        });
                    self.action_width = bar.inner.min(ACTION_BAR_LIMIT);
                    true
                } else {
                    false
                }
            })
            .inner;
        // Looking back, the rewind controls take the place of your actions.
        if self.rewind.is_some() {
            self.rewind_controls(ui);
        } else if player.is_some() && !placed {
            ui.horizontal(|ui| {
                let start = ui.cursor().left();
                self.action_bar(ui, enabled, view, local, action);
                self.action_width = (ui.min_rect().right() - start).min(ACTION_BAR_LIMIT);
            });
        }
        ui.add_space(4.0);
        let mut answer = None;

        // The screen is fixed rectangles that never move or resize while the game runs: the
        // table on the left with the seats and your dock, and the right column with the chat
        // and the stack. Only cards move, and they resize to fit their space.
        let area = ui.available_rect_before_wrap();
        let column = egui::Rect::from_min_max(
            egui::pos2(area.right() - COLUMN_WIDTH, area.top()),
            area.max,
        );
        let table = egui::Rect::from_min_max(
            area.min,
            egui::pos2(column.left() - LAYOUT_GAP, area.bottom()),
        );
        let dock = player.map(|_| {
            let height = (table.height() * 0.24).clamp(150.0, 250.0);
            egui::Rect::from_min_max(egui::pos2(table.left(), table.bottom() - height), table.max)
        });
        let seats_area = dock.map_or(table, |dock| {
            egui::Rect::from_min_max(
                table.min,
                egui::pos2(table.right(), dock.top() - LAYOUT_GAP),
            )
        });
        theme::paint_felt(ui.painter(), table);

        // The right column: chat on top, then the stack and revealed cards, as rounded cards.
        let stack_card = if self.chat_open {
            let chat_card = egui::Rect::from_min_size(
                column.min,
                egui::vec2(
                    column.width(),
                    ((column.height() - LAYOUT_GAP) * 0.45).max(150.0),
                ),
            );
            column_card(ui.painter(), chat_card);
            let mut chat_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(chat_card.shrink(12.0))
                    .id_salt("match-chat"),
            );
            chat_ui.set_clip_rect(chat_card.intersect(ui.clip_rect()));
            self.show_chat(&mut chat_ui, busy, action, store, images);
            egui::Rect::from_min_max(
                egui::pos2(column.left(), chat_card.bottom() + LAYOUT_GAP),
                column.max,
            )
        } else {
            column
        };
        column_card(ui.painter(), stack_card);
        // Your spells rise to the middle of the table, and their card on the stack waits until
        // they come down to it; permanents fresh from the stack glide down from it.
        let centre = cast_centre(seats_area);
        let mut cast_hidden = HashSet::new();
        let (rise, hold) = (
            crate::effects::seconds_f32(CAST_RISE_SECONDS),
            crate::effects::seconds_f32(CAST_HOLD_SECONDS),
        );
        for flight in &mut self.casts {
            let age = flight.start.elapsed().as_secs_f32();
            if age < rise + hold && self.rewind.is_none() {
                cast_hidden.insert(flight.stack_id);
            } else if !flight.seeded {
                self.motion.seed(flight.stack_id, centre);
                flight.seeded = true;
            }
        }
        self.casts.retain(|flight| !flight.seeded);
        for (permanent, from) in std::mem::take(&mut self.pending_drops) {
            self.motion.seed(permanent, from);
        }
        {
            let mut stack_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(stack_card.shrink(12.0))
                    .id_salt("match-stack"),
            );
            stack_ui.set_clip_rect(stack_card.shrink(1.0).intersect(ui.clip_rect()));
            let mut stack = BoardInteraction {
                fresh: HashSet::new(),
                landed: HashMap::new(),
                commander_damage: Vec::new(),
                strikes: HashMap::new(),
                hidden: cast_hidden,
                player,
                answer: &mut answer,
                prompt: self.prompt.as_ref().filter(|_| enabled),
                draw: CardDraw {
                    images: &mut *images,
                    positions: &mut positions,
                    motion: &mut self.motion,
                },
                width: DEFAULT_CARD_WIDTH,
                attackers: &attackers,
                blockers: &blockers,
                now,
                life: &self.life,
                clock_elapsed,
                menus: SeatMenus::default(),
                request: None,
            };
            stack.stack_column(&mut stack_ui, view, &self.hands);
        }

        // Your dock: what XMage asks on the left, your hand on the right. While XMage waits
        // for you it takes the stock client's phase tint: blue in a main phase, red in combat,
        // green otherwise.
        let mut hand_rect = None;
        let hint = self.keymap.last_hint(Command::Confirm);
        if let (Some(dock), Some(player_id)) = (dock, player) {
            let waiting = enabled && self.prompt.is_some();
            glass(ui.painter(), dock, false);
            if waiting {
                let breath = 0.5 + 0.5 * (now * 2.2).sin() as f32;
                let tint = phase_tint(&view.step);
                ui.painter()
                    .rect_filled(dock, 14.0_f32, tint.gamma_multiply(0.07 + 0.04 * breath));
                ui.painter().rect_stroke(
                    dock,
                    14.0_f32,
                    egui::Stroke::new(1.5_f32, tint.gamma_multiply(0.45 + 0.3 * breath)),
                    egui::StrokeKind::Inside,
                );
            }
            let inner = dock.shrink(12.0);
            let panel = egui::Rect::from_min_size(
                inner.min,
                egui::vec2((inner.width() * 0.3).clamp(240.0, 400.0), inner.height()),
            );
            ui.painter().vline(
                panel.right() + 8.0,
                inner.y_range(),
                egui::Stroke::new(1.0_f32, Color32::from_white_alpha(16)),
            );
            hand_rect = Some(egui::Rect::from_min_max(
                egui::pos2(panel.right() + 18.0, inner.top()),
                inner.max,
            ));
            let mut prompt_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(panel)
                    .id_salt("match-prompt"),
            );
            prompt_ui.set_clip_rect(panel.expand(4.0).intersect(ui.clip_rect()));
            let clock = self.waiting_clock(view);
            if clock.is_some()
                && let Some((_, since)) = &self.waiting_for
            {
                ui.ctx()
                    .request_repaint_after(until_next_second(since.elapsed().as_secs_f64()));
            }
            // Where passing leads: the object that resolves next, or the next step you stop at.
            let stops = if self.full_control {
                self.preferences.full_control()
            } else {
                self.preferences
            };
            let pass_detail =
                self.prompt
                    .as_ref()
                    .and_then(|prompt| match prompt.view.stack.first() {
                        Some(top) if !top.name.is_empty() => Some(top.name.clone()),
                        Some(_) => None,
                        None => pass_destination(&prompt.view, player_id, &stops),
                    });
            egui::ScrollArea::vertical()
                .id_salt("game-choice")
                .auto_shrink([false, false])
                .show(&mut prompt_ui, |ui| {
                    if let Some(prompt) = &mut self.prompt {
                        mana::label(ui, prompt.message(), |text| RichText::new(text).strong());
                        prompt.controls(
                            ui,
                            player_id,
                            enabled,
                            &hint,
                            pass_detail.as_deref(),
                            &mut answer,
                            action,
                        );
                        if std::mem::take(&mut prompt.auto_pay_clicked) {
                            self.auto_paying = true;
                            self.auto_paid = Some(prompt.id);
                            self.auto_paid_message = Some(prompt.message().to_owned());
                        }
                        if prompt.has_card_choices() {
                            ui.weak("Choose from the cards shown over the table.");
                        }
                    } else if self.replay {
                        ui.weak("A replay: the game as it was saved.");
                    } else if self.rewind.is_some() {
                        ui.weak("Looking back. The game goes on meanwhile.");
                    } else if let Some(status) = &self.status {
                        ui.label(status);
                    } else if clock.is_none() {
                        ui.weak("Waiting for the game…");
                    }
                    // Who you wait for, and for how long, as XMage Nexus shows it.
                    if let Some((text, late)) = &clock {
                        ui.label(RichText::new(text).color(if *late {
                            theme::WARNING
                        } else {
                            theme::MUTED
                        }));
                    }
                    // An auto-pass under way, which Cancel auto-pass (or its key) stops.
                    if !self.ended
                        && let Some(skip) = local.and_then(|entry| entry.skip)
                    {
                        ui.label(
                            RichText::new(format!("Auto-pass: {}", skip.label()))
                                .color(theme::INFO),
                        );
                    }
                    if self.ended && !self.replay {
                        ui.strong("Game ended");
                    }
                });

            // Cards to choose from outside the battlefield, such as a library search, open over
            // the table instead of growing the dock.
            if let Some(prompt) = &mut self.prompt
                && prompt.has_card_choices()
            {
                let message = prompt.message().to_owned();
                let mut draw = CardDraw {
                    images: &mut *images,
                    positions: &mut positions,
                    motion: &mut self.motion,
                };
                // The window keeps within the table; its cards wrap into rows and scroll.
                let width = (seats_area.width() * 0.7).clamp(320.0, 980.0);
                egui::Window::new("Choose")
                    .id(egui::Id::new("prompt-cards"))
                    .default_pos(seats_area.center())
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_width(width)
                    .max_width(width)
                    .max_height(seats_area.height() * 0.85)
                    .show(ui.ctx(), |ui| {
                        ui.label(RichText::new(message).strong());
                        ui.set_max_width(width);
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            prompt.card_choices(ui, enabled, &mut answer, action, &mut draw, 130.0);
                        });
                    });
            }
        }

        let mulligan = enabled
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| matches!(prompt.kind, GamePrompt::Mulligan(_)));
        // The empty table answers a right-click with the game menu; cards and seats drawn
        // after it take their own clicks.
        let felt = ui.interact(
            seats_area,
            egui::Id::new(("table-felt", self.start.game)),
            egui::Sense::click(),
        );
        let fresh = match (self.rewind, self.shown_recap()) {
            (None, Some(recap)) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
                recap.fresh.clone()
            }
            _ => HashSet::new(),
        };
        // Permanents that landed in the last moment get a burst of light, redrawn while it lasts.
        self.landed
            .retain(|_, at| at.elapsed().as_secs_f32() < board::landing_seconds());
        let landed: HashMap<Uuid, f32> = if self.rewind.is_none() {
            self.landed
                .iter()
                .map(|(id, at)| (*id, at.elapsed().as_secs_f32()))
                .collect()
        } else {
            HashMap::new()
        };
        if !landed.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let slides = std::mem::take(&mut self.pending_slides);
        let mut board = BoardInteraction {
            strikes: self.strikes.clone(),
            hidden: HashSet::new(),
            commander_damage: {
                let mut known: Vec<(Uuid, String, i64)> = self
                    .commander_damage
                    .values()
                    .map(|(target, name, amount)| (*target, name.clone(), *amount))
                    .collect();
                known.sort_by(|a, b| a.1.cmp(&b.1));
                known
            },
            fresh,
            landed,
            player,
            answer: &mut answer,
            prompt: self.prompt.as_ref().filter(|_| enabled),
            draw: CardDraw {
                images: &mut *images,
                positions: &mut positions,
                motion: &mut self.motion,
            },
            width: DEFAULT_CARD_WIDTH,
            attackers: &attackers,
            blockers: &blockers,
            now,
            life: &self.life,
            clock_elapsed,
            menus: SeatMenus {
                player_actions: enabled,
                hand_requests: !busy && !self.ended,
                modes: self.modes.unwrap_or_default(),
                shown: view
                    .shown_hands
                    .iter()
                    .map(|hand| hand.label.clone())
                    .collect(),
            },
            request: None,
        };
        board.seats(ui, view, local, seats_area);
        // Cards you just drew slide out of your library into your hand.
        if let Some(me) = player
            && let Some(library) = board.draw.positions.libraries.get(&me).copied()
        {
            for id in &slides {
                board.draw.motion.seed(*id, library);
            }
        }
        // While you decide on a mulligan, the opening hand shows large over the table, as in
        // MTG Arena; the dock keeps the question and its answers.
        if let Some(rect) = hand_rect {
            let rect = if mulligan {
                ui.painter()
                    .rect_filled(seats_area, 14.0_f32, Color32::from_black_alpha(160));
                opening_hand_rect(seats_area, view.hand.len())
            } else {
                rect
            };
            let mut hand_ui =
                ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("match-hand"));
            hand_ui.set_clip_rect(rect.expand(12.0).intersect(ui.clip_rect()));
            hand_ui.label(
                RichText::new(format!(
                    "{} · {}",
                    if mulligan {
                        "OPENING HAND"
                    } else {
                        "YOUR HAND"
                    },
                    view.hand.len()
                ))
                .small()
                .strong()
                .color(theme::MUTED),
            );
            board.hand(&mut hand_ui, &view.hand, &mut self.hand_order);
        }
        ui.allocate_rect(area, egui::Sense::hover());
        if let Some(request) = board.request {
            *action = Some(MatchAction::Player(request));
        }
        self.hand_edges(ui, view, player, seats_area, images);
        // The priority ring travels from the seat that had priority to the one that has it.
        if let Some((from, to, at)) = self.priority_move {
            let length = crate::effects::seconds_f32(PRIORITY_MOVE_SECONDS);
            let age = at.elapsed().as_secs_f32();
            match (positions.players.get(&from), positions.players.get(&to)) {
                (Some(start), Some(end)) if age < length && crate::effects::moves() => {
                    let t = egui::emath::easing::cubic_in_out(age / length);
                    let rect = egui::Rect::from_min_max(
                        start.min.lerp(end.min, t),
                        start.max.lerp(end.max, t),
                    )
                    .expand(6.0);
                    let fade = 1.0 - t * t;
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new(("priority-ring", self.start.game)),
                    ));
                    painter.rect_stroke(
                        rect.expand(3.0),
                        12.0_f32,
                        egui::Stroke::new(
                            6.0_f32,
                            theme::WARNING.gamma_multiply(0.18 * fade + 0.1),
                        ),
                        egui::StrokeKind::Outside,
                    );
                    painter.rect_stroke(
                        rect,
                        10.0_f32,
                        egui::Stroke::new(2.0_f32, theme::WARNING.gamma_multiply(0.5 + 0.5 * fade)),
                        egui::StrokeKind::Outside,
                    );
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(16));
                }
                _ => self.priority_move = None,
            }
        }
        // Cards flying to their graveyard or exile, and bolts from resolving spells.
        if !self.departures.is_empty() && self.rewind.is_none() {
            self.draw_departures(ui, &positions, images);
        }
        // Your spells rising from your hand to the middle of the table.
        if !self.casts.is_empty() && self.rewind.is_none() {
            let (rise, centre) = (
                crate::effects::seconds_f32(CAST_RISE_SECONDS),
                cast_centre(seats_area),
            );
            let mut draw = CardDraw {
                images,
                positions: &mut Positions::default(),
                motion: &mut self.motion,
            };
            for flight in &self.casts {
                let age = flight.start.elapsed().as_secs_f32();
                let from = flight.from.unwrap_or_else(|| {
                    egui::Rect::from_center_size(
                        egui::pos2(seats_area.center().x, seats_area.bottom()),
                        centre.size() * 0.5,
                    )
                });
                let t = egui::emath::easing::cubic_out((age / rise).min(1.0));
                let rect = egui::Rect::from_min_max(
                    from.min.lerp(centre.min, t),
                    from.max.lerp(centre.max, t),
                );
                draw.floating(ui.ctx(), &flight.card, rect, Look::default());
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        // Strikes keep the screen moving while they run.
        let strike_end = crate::effects::seconds(STRIKE_SECONDS);
        if self.strikes.values().any(|start| now < start + strike_end) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        // Changes float up off their cards and fade, several on one card one above another.
        if self.rewind.is_none() && !self.floating.is_empty() {
            let painter = ui
                .ctx()
                .layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new(("floating-numbers", self.start.game)),
                ))
                .with_clip_rect(seats_area);
            let mut stacked: HashMap<Uuid, usize> = HashMap::new();
            for (id, text, good, at) in &self.floating {
                let Some(rect) = positions.cards.get(id) else {
                    continue;
                };
                let age = ((now - at) as f32 / crate::effects::seconds_f32(FLOAT_SECONDS))
                    .clamp(0.0, 1.0);
                let line = stacked.entry(*id).or_default();
                // Rising off the card, or still where it appears when nothing should move.
                let rise = if crate::effects::moves() {
                    26.0 * age
                } else {
                    0.0
                };
                let at = rect.center()
                    - egui::vec2(0.0, rise + 18.0 * *line as f32 + rect.height() * 0.1);
                *line += 1;
                let color = if *good { theme::ACCENT } else { theme::DANGER };
                let fade = 1.0 - age * age;
                let font = egui::FontId::proportional((rect.width() * 0.2).clamp(13.0, 22.0));
                let galley = painter.layout_no_wrap(text.clone(), font, color);
                let plate = egui::Rect::from_center_size(at, galley.size() + egui::vec2(10.0, 4.0));
                painter.rect_filled(plate, 6.0, Color32::from_black_alpha((170.0 * fade) as u8));
                painter.galley(
                    plate.min + egui::vec2(5.0, 2.0),
                    galley,
                    color.gamma_multiply(fade),
                );
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        felt.context_menu(|ui| self.table_menu(ui, view, local, enabled, action));
        if enabled {
            self.ability_menu(ui.ctx(), seats_area, &mut answer);
        }
        self.choice_window(ui.ctx(), seats_area, store, images, enabled, &mut answer);
        // A right-click opens the inspector, which follows the card's state until it is closed.
        let inspected = positions
            .inspected
            .or(self.inspected.as_ref().map(|card| card.id));
        if let Some(id) = inspected
            && let Some(card) = find_card(view, self.prompt.as_ref(), &self.hands, id)
        {
            self.inspected = Some(card.clone());
        }
        self.show_inspector(ui.ctx(), images, seats_area);

        // Arrows go on top of the board and hand but under dialogs and tooltips.
        let arrows = board::arrows(view, &positions);
        let painter = ui.painter();
        // Each ability on the stack is linked to the permanent it comes from, under the arrows.
        for ability in view.stack.iter().filter(|card| card.ability) {
            if let (Some(source), Some(on_stack)) = (
                ability.source.and_then(|id| positions.cards.get(&id)),
                positions.cards.get(&ability.id),
            ) && source.center().distance(on_stack.center()) > 24.0
            {
                board::paint_link(
                    painter,
                    source.center(),
                    egui::pos2(on_stack.left() + 6.0, on_stack.top() + 14.0),
                    theme::ACCENT,
                );
            }
        }
        let mut youngest_arrow = f64::MAX;
        for arrow in &arrows {
            let age = self.motion.arrow_age(arrow.from_id, arrow.to_id);
            youngest_arrow = youngest_arrow.min(age);
            // Without movement an arrow is drawn whole and still.
            if crate::effects::moves() {
                board::paint_arrow(painter, arrow, now, age);
            } else {
                board::paint_arrow(painter, arrow, 0.0, 10.0);
            }
        }
        // MTG Arena's aiming arrow: while you choose a target on the table, an arrow runs from
        // the spell or ability being put on the stack, the newest object there, to the pointer,
        // and onto a legal target under it.
        if enabled
            && let Some(prompt) = &self.prompt
            && !prompt.opens_window()
            && let GamePrompt::Target { targets, .. } = &prompt.kind
            && let Some(source) = view.stack.first()
            && let Some(from) = positions.cards.get(&source.id).map(|rect| rect.center())
            && let Some(pointer) = ui.input(|input| input.pointer.hover_pos())
        {
            let target = targets.iter().find_map(|id| {
                positions
                    .cards
                    .get(id)
                    .or_else(|| positions.players.get(id))
                    .filter(|rect| rect.contains(pointer))
                    .map(|rect| (*id, rect.center()))
            });
            let (to_id, to) = target.unwrap_or((Uuid::nil(), pointer));
            if from.distance(to) > 24.0 {
                let aim = board::Arrow {
                    from_id: source.id,
                    to_id,
                    from,
                    to,
                    color: board::AIM,
                };
                // Fully drawn at once: it follows the pointer rather than growing.
                board::paint_arrow(painter, &aim, now, 10.0);
            }
        }
        // Another player's spell, large over the left of the table for a moment.
        let mut reveal_right = None;
        if let Some((id, name, alternative, since)) = &self.reveal {
            let age = since.elapsed().as_secs_f32();
            if age > REVEAL_SECONDS {
                self.reveal = None;
            } else {
                let card = id
                    .and_then(|id| find_card(view, self.prompt.as_ref(), &self.hands, id))
                    .cloned()
                    .or_else(|| {
                        store
                            .preferred_printing(alternative.as_deref().unwrap_or(name))
                            .ok()
                            .flatten()
                            .map(|(printing, faces)| catalogue_card(&printing, &faces))
                    });
                if let Some(card) = card {
                    // In over a fifth of a second, out over the last half second.
                    let opacity = if crate::effects::fades() {
                        (age / 0.2).min(1.0) * ((REVEAL_SECONDS - age) / 0.5).min(1.0)
                    } else {
                        1.0
                    };
                    let width = (seats_area.height() * 0.5).clamp(150.0, 260.0);
                    let size = egui::vec2(width, width * board::CARD_ASPECT);
                    let at = egui::pos2(
                        seats_area.left() + seats_area.width() * 0.18,
                        seats_area.center().y - size.y / 2.0,
                    );
                    reveal_right = Some(at.x + size.x + 6.0);
                    egui::Area::new(egui::Id::new(("cast-reveal", self.start.game)))
                        .order(egui::Order::Foreground)
                        .fixed_pos(at)
                        .interactable(false)
                        .show(ui.ctx(), |ui| {
                            ui.set_opacity(opacity);
                            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            ui.painter().rect_filled(
                                rect.expand(6.0),
                                width * 0.06,
                                Color32::from_black_alpha(150),
                            );
                            board::printing_picture(
                                ui,
                                rect,
                                &card.name,
                                (&card.set, &card.number, card.token),
                                images,
                            );
                        });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(33));
                }
            }
        }
        // Cards you just drew, large at the right of the table, then into the hand.
        if let Some((cards, since)) = &self.drawn {
            let age = since.elapsed().as_secs_f32();
            let length = crate::effects::seconds_f32(DRAWN_SECONDS);
            if age > length || self.rewind.is_some() || !crate::effects::fades() {
                self.drawn = None;
            } else {
                let opacity = (age / 0.2).min(1.0) * ((length - age) / 0.4).min(1.0);
                let width = (seats_area.height() * 0.42).clamp(130.0, 220.0);
                let size = egui::vec2(width, width * board::CARD_ASPECT);
                let shown = cards.len().min(3);
                let row = size.x * shown as f32 + 12.0 * (shown as f32 - 1.0);
                let at = egui::pos2(
                    seats_area.right() - seats_area.width() * 0.04 - row,
                    seats_area.center().y - size.y / 2.0,
                );
                egui::Area::new(egui::Id::new(("drawn-cards", self.start.game)))
                    .order(egui::Order::Foreground)
                    .fixed_pos(at)
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        ui.set_opacity(opacity);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for card in cards.iter().take(shown) {
                                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                ui.painter().rect_filled(
                                    rect.expand(6.0),
                                    width * 0.06,
                                    Color32::from_black_alpha(150),
                                );
                                board::printing_picture(
                                    ui,
                                    rect,
                                    &card.name,
                                    (&card.set, &card.number, card.token),
                                    images,
                                );
                            }
                        });
                    });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
        // What XMage asks you to do on the table floats in its middle, as MTG Arena's "Choose
        // attackers." does: attackers and blockers, targets you click on the table, and paying
        // mana with your lands. The dock keeps the answers; this takes no clicks.
        if enabled
            && self.rewind.is_none()
            && let Some(prompt) = &self.prompt
            && !prompt.opens_window()
            && !prompt.has_card_choices()
            && matches!(
                prompt.kind,
                GamePrompt::Select {
                    combat: Some(_),
                    ..
                } | GamePrompt::Target { .. }
                    | GamePrompt::Mana { .. }
            )
            && !prompt.message().trim().is_empty()
        {
            // It fades in over a quarter of a second when the question comes.
            let since = match self.instruction_since {
                Some((id, at)) if id == prompt.id => at,
                _ => {
                    self.instruction_since = Some((prompt.id, now));
                    now
                }
            };
            let opacity = if crate::effects::fades() {
                ((now - since) / 0.25).clamp(0.0, 1.0) as f32
            } else {
                1.0
            };
            if opacity < 1.0 {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(33));
            }
            let message = prompt.message().to_owned();
            egui::Area::new(egui::Id::new(("table-instruction", self.start.game)))
                .order(egui::Order::Middle)
                .interactable(false)
                .pivot(egui::Align2::CENTER_CENTER)
                .fixed_pos(seats_area.center())
                .show(ui.ctx(), |ui| {
                    ui.set_opacity(opacity * 0.92);
                    egui::Frame::new()
                        .fill(Color32::from_black_alpha(190))
                        .corner_radius(18.0_f32)
                        .inner_margin(egui::Margin::symmetric(18, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(seats_area.width() * 0.6);
                            mana::label(ui, &message, |text| {
                                RichText::new(text).size(17.0).strong().color(theme::TEXT)
                            });
                        });
                });
        }
        // A new turn's banner slides in across the middle of the table and fades; it takes
        // no clicks. Not over a game looked back on or one that has ended.
        if !self.ended
            && self.rewind.is_none()
            && let Some(banner) = &self.turn_banner
        {
            let age = banner.since.elapsed().as_secs_f32();
            let length = crate::effects::seconds_f32(TURN_BANNER_SECONDS);
            if age < length && crate::effects::fades() {
                let opacity = (age / 0.15).min(1.0) * ((length - age) / 0.4).min(1.0);
                let mut painter = ui.painter().clone();
                painter.multiply_opacity(opacity);
                let slide = if crate::effects::moves() {
                    1.0 - (age / 0.3).min(1.0)
                } else {
                    0.0
                };
                // Beside another player's spell while it shows, so neither hides the other.
                let centre = reveal_right.map_or(seats_area.center().x, |right| {
                    (right + seats_area.right()) / 2.0
                });
                turn_banner(&painter, seats_area, banner, centre - slide * slide * 48.0);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(33));
            } else {
                self.turn_banner = None;
            }
        }
        // Choices and results over each player's seat, as MTG Arena announces them.
        if self.rewind.is_none() {
            self.show_announcements(ui.ctx(), &positions, reveal_right);
        }
        // The result's banner holds for a few seconds and fades, leaving the final board.
        if self.ended
            && let Some(result) = &self.result
        {
            let since = *self.banner_since.get_or_insert(now);
            let opacity = if crate::effects::fades() {
                (1.0 - (now - since - BANNER_SECONDS) as f32).clamp(0.0, 1.0)
            } else if now - since < BANNER_SECONDS {
                1.0
            } else {
                0.0
            };
            if opacity > 0.0 {
                let mut painter = ui.painter().clone();
                painter.multiply_opacity(opacity);
                result_banner(&painter, seats_area, result);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
        // Keep drawing while anything moves; a still board doesn't repaint.
        let flashing = self
            .life
            .values()
            .any(|mark| now - mark.at < crate::effects::seconds(LIFE_FLASH_SECONDS));
        // A question's glow breathes and new arrows flow for a few seconds, then hold still,
        // so a game waiting for you doesn't redraw: under software rendering (as in WSLg) each
        // frame costs tens of milliseconds of CPU.
        let breathing = enabled
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.since.elapsed().as_secs_f32() < GLOW_SECONDS)
            && crate::effects::fades();
        let flowing = youngest_arrow < f64::from(GLOW_SECONDS) && crate::effects::fades();
        // Movement runs at up to 60 frames a second; the glow of arrows and choices at 30.
        if self.motion.animating() || flashing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        } else if flowing || breathing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        // F1 lists the keys, as a help key does, whenever you aren't typing.
        if !self.typing
            && !ui.ctx().wants_keyboard_input()
            && ui.input(|input| input.key_pressed(Key::F1))
        {
            self.shortcuts_open = !self.shortcuts_open;
        }
        // Keys: the stock function keys and MTG Arena's, unless you're typing or a menu or a
        // window of choices has the keyboard.
        let (command, chord) = ui.input(|input| {
            (
                self.keymap.pressed(input),
                self.keymap.chord_released(&mut self.chord, input),
            )
        });
        let free = enabled
            && action.is_none()
            && !self.typing
            && !ui.ctx().wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && !self.prompt.as_ref().is_some_and(Prompt::opens_window);
        match command.or(chord).filter(|_| free) {
            Some(Command::Confirm) => {
                answer = self.prompt.as_ref().and_then(Prompt::confirm_key);
                // On a payment, Space is Auto-pay when the lands can pay it all.
                if answer.is_none()
                    && let (Some(prompt), Some(player_id)) = (&self.prompt, player)
                    && let Some(land) = prompt.auto_pay(player_id)
                {
                    answer = Some(Answer::Choose(land));
                    self.auto_paying = true;
                    self.auto_paid = Some(prompt.id);
                    self.auto_paid_message = Some(prompt.message().to_owned());
                }
            }
            Some(Command::CancelSkip) => {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
            }
            Some(Command::Undo) if self.can_undo(view, local) => {
                *action = Some(MatchAction::Player(PlayerAction::Undo));
            }
            Some(Command::FullControl) => {
                *action = Some(MatchAction::FullControl(!self.full_control));
            }
            Some(command) => {
                if let Some((skip, _)) = SKIPS.iter().find(|(_, key)| *key == command) {
                    *action = Some(MatchAction::Player(*skip));
                }
            }
            None => {}
        }
        // Auto-pay carries on: each new payment prompt gets the plan's next land, once, and
        // any other prompt ends it. With tapping for you on, every payment starts it.
        // A prompt besides a payment ends the payment, so the next cost may start afresh.
        if let Some(prompt) = &self.prompt
            && !matches!(prompt.kind, GamePrompt::Mana { .. })
        {
            self.auto_paid_message = None;
        }
        if self.auto_tap
            && !self.auto_paying
            && let Some(prompt) = &self.prompt
            && let Some(player_id) = player
            && self.auto_paid != Some(prompt.id)
            && self.auto_paid_message.as_deref() != Some(prompt.message())
            && prompt.auto_pay(player_id).is_some()
        {
            self.auto_paying = true;
        }
        if self.auto_paying && answer.is_none() && action.is_none() && enabled {
            match (&self.prompt, player) {
                (Some(prompt), Some(player_id))
                    if matches!(prompt.kind, GamePrompt::Mana { .. }) =>
                {
                    if self.auto_paid_message.as_deref() == Some(prompt.message())
                        && self.auto_paid != Some(prompt.id)
                    {
                        // Asked the same again: the last land didn't pay, so leave it to you.
                        self.auto_paying = false;
                    } else if self.auto_paid != Some(prompt.id) {
                        match prompt.auto_pay(player_id) {
                            Some(land) => {
                                answer = Some(Answer::Choose(land));
                                self.auto_paid = Some(prompt.id);
                                self.auto_paid_message = Some(prompt.message().to_owned());
                            }
                            None => self.auto_paying = false,
                        }
                    }
                }
                (Some(_), _) => self.auto_paying = false,
                (None, _) => {}
            }
        }
        self.show_recap(ui.ctx(), seats_area);
        if action.is_none()
            && let (Some(answer), Some(prompt), Some(player_id)) = (answer, &self.prompt, player)
            && prompt.kind.accepts(&answer, &prompt.view, player_id)
        {
            // Ctrl+click (Cmd+click on macOS) also holds priority, so you keep it after casting
            // or activating, as in the stock client. It's sent before the answer.
            let hold = !self.holding && ui.input(|input| input.modifiers.command);
            *action = Some(if hold {
                MatchAction::ActionThenAnswer {
                    action: PlayerAction::HoldPriority,
                    message_id: prompt.id,
                    answer,
                }
            } else {
                MatchAction::Answer {
                    message_id: prompt.id,
                    answer,
                }
            });
        }
    }

    /// Smart stops, as XMage Nexus and MTG Arena have them: the priority prompt to pass by
    /// yourself, when the setting is on and the server offers nothing to play but tapping
    /// lands for mana (no spell, no land drop, no other ability). Each prompt once, never with
    /// full control or while holding priority.
    fn smart_pass(&self) -> Option<i64> {
        if !self.smart_stops
            || self.full_control
            || self.holding
            || self.ended
            || self.rewind.is_some()
            || self.watching()
        {
            return None;
        }
        let prompt = self.prompt.as_ref()?;
        if self.smart_passed == Some(prompt.id) {
            return None;
        }
        let GamePrompt::Select {
            combat: None,
            special: None,
            ..
        } = &prompt.kind
        else {
            return None;
        };
        let me = self.start.player?;
        let lands: HashSet<Uuid> = prompt
            .view
            .players
            .iter()
            .filter(|player| player.id == me)
            .flat_map(|player| player.battlefield.iter())
            .filter(|card| card.is_land())
            .map(|card| card.id)
            .collect();
        prompt
            .view
            .playable
            .iter()
            .all(|id| lands.contains(id))
            .then_some(prompt.id)
    }

    /// The deck tracker: the cards of your deck not yet seen in your hand, on your battlefield,
    /// in your graveyard, exile or command zone, by type, each with the odds of drawing it next.
    /// Cards that left your library some other way still count, so it is a close guide.
    /// Draws the cards on their way out and the bolts, dropping those done or with nowhere to go.
    fn draw_departures(&mut self, ui: &egui::Ui, positions: &Positions, images: &mut CardImages) {
        let length = crate::effects::seconds_f32(DEPART_SECONDS);
        let now = std::time::Instant::now();
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new(("departures", self.start.game)),
        ));
        let mut draw = CardDraw {
            images,
            positions: &mut Positions::default(),
            motion: &mut self.motion,
        };
        let mut keep = Vec::new();
        for departure in std::mem::take(&mut self.departures) {
            let Some(age) = now.checked_duration_since(departure.start) else {
                keep.push(departure);
                continue;
            };
            let age = age.as_secs_f32();
            if age > length {
                continue;
            }
            let Some(from) = departure.from else {
                continue;
            };
            let t = egui::emath::easing::cubic_in_out(age / length);
            match departure.kind {
                DepartureKind::Zone(seat, zone) => {
                    let Some(to) = positions.zones.get(&(seat, zone)) else {
                        continue;
                    };
                    // The card shrinks into the zone's button as it flies there.
                    let size = from.size() * (1.0 - 0.75 * t);
                    let center = from.center().lerp(to.center(), t);
                    let rect = egui::Rect::from_center_size(center, size);
                    draw.floating(ui.ctx(), &departure.card, rect, Look::default());
                }
                DepartureKind::Bolt(target) => {
                    // Where the target is now, or where it was when it left the table.
                    let Some(to) = positions
                        .cards
                        .get(&target)
                        .or_else(|| positions.players.get(&target))
                        .copied()
                        .or(departure.to)
                    else {
                        continue;
                    };
                    let head = from.center().lerp(to.center(), t);
                    let tail = from.center().lerp(to.center(), (t - 0.18).max(0.0));
                    painter.line_segment(
                        [tail, head],
                        egui::Stroke::new(5.0_f32, theme::WARNING.gamma_multiply(0.35)),
                    );
                    painter.line_segment([tail, head], egui::Stroke::new(2.0_f32, theme::WARNING));
                    painter.circle_filled(head, 6.0, Color32::WHITE.gamma_multiply(0.9));
                    painter.circle_filled(head, 10.0, theme::WARNING.gamma_multiply(0.35));
                    // A burst where it lands.
                    if t > 0.85 {
                        let burst = (t - 0.85) / 0.15;
                        painter.circle_stroke(
                            to.center(),
                            8.0 + 22.0 * burst,
                            egui::Stroke::new(3.0_f32, theme::WARNING.gamma_multiply(1.0 - burst)),
                        );
                    }
                }
            }
            keep.push(departure);
        }
        self.departures = keep;
        if !self.departures.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// The mechanics in play, each with who has it and what it does.
    fn show_mechanics(&self, ui: &mut egui::Ui) {
        let Some(view) = &self.view else {
            return;
        };
        let found = mechanics(view);
        if found.is_empty() {
            ui.weak(
                "Nothing beyond the cards yet. The monarch, the initiative, designations, \
                 poison and other counters, emblems, dungeons and the Ring show here when \
                 they come into play.",
            );
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("mechanics")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for mechanic in found {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&mechanic.name).strong());
                        ui.label(RichText::new(mechanic.holders.join(", ")).color(theme::ACCENT));
                    });
                    if !mechanic.meaning.is_empty() {
                        ui.label(RichText::new(&mechanic.meaning).small().color(theme::MUTED));
                    }
                    ui.add_space(6.0);
                }
            });
    }

    fn show_library(&mut self, ui: &mut egui::Ui, store: &Store) {
        let (Some(deck), Some(view), Some(me)) = (&self.deck, &self.view, self.start.player) else {
            return;
        };
        let Some(mine) = view.players.iter().find(|player| player.id == me) else {
            return;
        };
        if self.ended {
            ui.weak("The game is over.");
            return;
        }
        let types = self.library_types.get_or_insert_with(|| {
            deck.section(Zone::Main)
                .entries
                .iter()
                .filter_map(|entry| {
                    let (_, faces) = store
                        .card_by_printing_full(&entry.set_code, &entry.number)
                        .ok()
                        .flatten()?;
                    Some((
                        entry.name.to_lowercase(),
                        faces.first().map(|face| face.type_line.clone())?,
                    ))
                })
                .collect()
        });
        let (counted, gone) = library_cards(deck, view, mine);
        let left: Vec<(String, u64, String)> = counted
            .into_iter()
            .map(|(name, count)| {
                let kind = types.get(&name.to_lowercase()).cloned().unwrap_or_default();
                (name, count, kind)
            })
            .collect();
        let library = mine.library_count.max(0) as u64;
        let lands: u64 = left
            .iter()
            .filter(|(_, _, kind)| kind.contains("Land"))
            .map(|(_, count, _)| count)
            .sum();
        ui.label(
            RichText::new(format!(
                "{library} cards in your library · about {lands} lands"
            ))
            .strong(),
        );
        let odds = |count: u64| {
            if library == 0 {
                String::new()
            } else {
                format!(
                    "{:.0}%",
                    (count.min(library) as f64 / library as f64) * 100.0
                )
            }
        };
        egui::ScrollArea::vertical()
            .id_salt(("library", self.start.game))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (heading, wanted) in [
                    ("Creatures", "Creature"),
                    ("Lands", "Land"),
                    ("Other spells", ""),
                ] {
                    let rows: Vec<&(String, u64, String)> = left
                        .iter()
                        .filter(|(_, _, kind)| match wanted {
                            "" => !kind.contains("Creature") && !kind.contains("Land"),
                            "Land" => kind.contains("Land") && !kind.contains("Creature"),
                            _ => kind.contains(wanted),
                        })
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    let count: u64 = rows.iter().map(|(_, count, _)| count).sum();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("{} · {count}", heading.to_uppercase()))
                            .small()
                            .strong()
                            .color(theme::MUTED),
                    );
                    egui::Grid::new(("library-rows", heading))
                        .num_columns(3)
                        .spacing([10.0, 2.0])
                        .show(ui, |ui| {
                            for (name, count, _) in rows {
                                ui.label(format!("{count} ×"));
                                ui.label(name);
                                ui.label(RichText::new(odds(*count)).color(theme::MUTED))
                                    .on_hover_text("The chance it is your next draw");
                                ui.end_row();
                            }
                        });
                }
                if !gone.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Drawn or played: {}", gone.join(", ")))
                            .small()
                            .color(theme::MUTED),
                    );
                }
            });
    }

    /// What happened since your last turn, over the top of the table for a while when your
    /// turn starts, as XMage Nexus shows it; × closes it, and the new permanents stop glowing.
    fn show_recap(&mut self, context: &egui::Context, table: egui::Rect) {
        if self.rewind.is_some() {
            return;
        }
        let Some(recap) = self.shown_recap() else {
            return;
        };
        let lines = recap.lines.clone();
        let mut close = false;
        egui::Area::new(egui::Id::new(("turn-recap", self.start.game)))
            // Top right of the table, clear of the opponent's seat and the cards that glow,
            // which fill rows from the left.
            .fixed_pos(egui::pos2(table.right() - 10.0, table.top() + 10.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(context, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::RAISED.gamma_multiply(0.96))
                    .show(ui, |ui| {
                        ui.set_max_width((table.width() * 0.45).max(260.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("SINCE YOUR LAST TURN")
                                    .small()
                                    .strong()
                                    .color(theme::WARNING),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    close = ui
                                        .small_button("×")
                                        .on_hover_text("Close the recap")
                                        .clicked();
                                },
                            );
                        });
                        for line in &lines {
                            ui.label(RichText::new(line).color(theme::TEXT));
                        }
                    });
            });
        if close {
            self.recap = None;
        }
    }

    /// Your priority actions, laid out right to left at the end of the status line.
    fn action_bar(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        view: &GameView,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let priority = self.has_priority_prompt();
        ui.add_enabled_ui(enabled, |ui| {
            ui.menu_button("Game actions", |ui| {
                self.game_menu(ui, view, local, action);
            });
            if ui
                .add(egui::Button::new("Full control").selected(self.full_control))
                .on_hover_text(format!(
                    "Stop at every step of every turn, as MTG Arena's full control does ({}).",
                    self.keymap.hint(Command::FullControl)
                ))
                .clicked()
            {
                *action = Some(MatchAction::FullControl(!self.full_control));
            }
            let hold = if self.holding {
                PlayerAction::ReleasePriority
            } else {
                PlayerAction::HoldPriority
            };
            if ui
                .add_enabled(
                    priority,
                    egui::Button::new(hold.label()).selected(self.holding),
                )
                .on_hover_text(
                    "Keep priority after you cast or activate, to respond to your own spell. \
                     Ctrl+click (Cmd+click on macOS) holds it for one click.",
                )
                .clicked()
            {
                *action = Some(MatchAction::Player(hold));
            }
            if ui
                .button(PlayerAction::CancelSkip.label())
                .on_hover_text(self.keymap.hint(Command::CancelSkip))
                .clicked()
            {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
            }
            let skip = local.and_then(|entry| entry.skip);
            let label = match skip {
                Some(_) => RichText::new("Auto-pass").color(theme::INFO).strong(),
                None => RichText::new("Auto-pass"),
            };
            let menu = ui.menu_button(label, |ui| {
                self.skip_menu(ui, local, action);
            });
            if let Some(skip) = skip {
                menu.response
                    .on_hover_text(format!("Auto-passing: {}", skip.label()));
            }
        });
    }

    /// Whether XMage is asking you to play or pass, outside combat.
    fn has_priority_prompt(&self) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|prompt| matches!(prompt.kind, GamePrompt::Select { combat: None, .. }))
    }

    /// Undo works while you have priority and the stack is empty, as in the stock client.
    fn can_undo(&self, view: &GameView, local: Option<&GamePlayer>) -> bool {
        self.has_priority_prompt()
            && view.stack.is_empty()
            && local.is_some_and(|entry| entry.undo_available)
    }

    /// The skips with their keys, the active one marked.
    fn skip_menu(
        &self,
        ui: &mut egui::Ui,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let active = local.and_then(|entry| entry.skip);
        for (skip, command) in SKIPS {
            let button = egui::Button::selectable(active == Some(skip), skip.label())
                .shortcut_text(self.keymap.hint(command));
            if ui.add(button).on_hover_text(command.label()).clicked() {
                *action = Some(MatchAction::Player(skip));
                ui.close();
            }
        }
    }

    /// Undo, rollback and concede.
    fn game_menu(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        local: Option<&GamePlayer>,
        action: &mut Option<MatchAction>,
    ) {
        let undo = egui::Button::new(PlayerAction::Undo.label())
            .shortcut_text(self.keymap.hint(Command::Undo));
        if ui.add_enabled(self.can_undo(view, local), undo).clicked() {
            *action = Some(MatchAction::Player(PlayerAction::Undo));
            ui.close();
        }
        if view.rollback_allowed && local.is_some_and(|entry| entry.priority) {
            for (turns, label) in [
                "Current turn",
                "Previous turn",
                "Two turns back",
                "Three turns back",
            ]
            .into_iter()
            .enumerate()
            {
                if ui.button(format!("Rollback · {label}")).clicked() {
                    self.confirmation = Some(PlayerAction::Rollback(turns as i32));
                    ui.close();
                }
            }
        }
        if ui.button(PlayerAction::Concede.label()).clicked() {
            self.confirmation = Some(PlayerAction::Concede);
            ui.close();
        }
        ui.separator();
        if ui
            .add(egui::Button::new("Keyboard shortcuts").shortcut_text("F1"))
            .clicked()
        {
            self.shortcuts_open = true;
            ui.close();
        }
    }

    /// The menu of a right-click on the table, as the stock client's battlefield menu: answer
    /// the request, auto-pass, priority, mana payment, auto-answers, decks, and the game.
    fn table_menu(
        &mut self,
        ui: &mut egui::Ui,
        view: &GameView,
        local: Option<&GamePlayer>,
        enabled: bool,
        action: &mut Option<MatchAction>,
    ) {
        let Some(local) = local else {
            return;
        };
        ui.add_enabled_ui(enabled, |ui| {
            let confirm = self
                .prompt
                .as_ref()
                .and_then(|prompt| prompt.confirm_key().map(|answer| (prompt.id, answer)));
            let pass = egui::Button::new("Pass priority, or confirm")
                .shortcut_text(self.keymap.hint(Command::Confirm));
            if ui.add_enabled(confirm.is_some(), pass).clicked()
                && let Some((message_id, answer)) = confirm
            {
                *action = Some(MatchAction::Answer { message_id, answer });
                ui.close();
            }
            let cancel = egui::Button::new(PlayerAction::CancelSkip.label())
                .shortcut_text(self.keymap.hint(Command::CancelSkip));
            if ui.add(cancel).clicked() {
                *action = Some(MatchAction::Player(PlayerAction::CancelSkip));
                ui.close();
            }
            ui.menu_button("Auto-pass", |ui| self.skip_menu(ui, Some(local), action));
            ui.separator();
            let mut holding = self.holding;
            if ui
                .add_enabled(
                    self.has_priority_prompt(),
                    egui::Checkbox::new(&mut holding, "Hold priority"),
                )
                .changed()
            {
                *action = Some(MatchAction::Player(if holding {
                    PlayerAction::HoldPriority
                } else {
                    PlayerAction::ReleasePriority
                }));
                ui.close();
            }
            let mut full = self.full_control;
            if ui
                .checkbox(&mut full, "Full control")
                .on_hover_text(self.keymap.hint(Command::FullControl))
                .changed()
            {
                *action = Some(MatchAction::FullControl(full));
                ui.close();
            }
            if ui.button("Phase stops and priority…").clicked() {
                self.settings = Some(self.preferences);
                ui.close();
            }
            ui.separator();
            let modes = self.modes.unwrap_or_default();
            ui.menu_button("Mana payment", |ui| {
                let toggles: [(bool, Toggle); 3] = [
                    (modes.auto_payment, PlayerAction::AutoPayment),
                    (modes.restricted, PlayerAction::AutoPaymentRestricted),
                    (modes.first_ability, PlayerAction::FirstManaAbility),
                ];
                for (state, toggle) in toggles {
                    let mut checked = state;
                    if ui.checkbox(&mut checked, toggle(true).label()).changed() {
                        *action = Some(MatchAction::Player(toggle(checked)));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Auto-answers", |ui| {
                for reset in [
                    PlayerAction::ResetReplacementChoices,
                    PlayerAction::ResetTriggerOrder,
                    PlayerAction::ResetAutoAnswers,
                ] {
                    if ui.button(reset.label()).clicked() {
                        *action = Some(MatchAction::Player(reset));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Your deck", |ui| {
                for view_action in [
                    PlayerAction::ViewDeck(local.id),
                    PlayerAction::ViewSideboard(local.id),
                ] {
                    if ui.button(view_action.label()).clicked() {
                        *action = Some(MatchAction::Player(view_action));
                        ui.close();
                    }
                }
            });
            ui.separator();
            self.game_menu(ui, view, Some(local), action);
        });
    }

    /// A choice from a list opens in a window over the table, as the stock choice dialog does.
    /// A click selects an item and a double-click or **Choose** confirms it; Up and Down move
    /// the selection, Enter chooses, and Escape cancels when the choice allows it. The search
    /// field filters as you type. Hovering an item shows its hint: a card or dungeon by name, an
    /// object in the game, or text.
    fn choice_window(
        &mut self,
        context: &egui::Context,
        table: egui::Rect,
        store: &Store,
        images: &mut CardImages,
        enabled: bool,
        answer: &mut Option<Answer>,
    ) {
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
        let typing_elsewhere =
            context.wants_keyboard_input() && !context.memory(|memory| memory.has_focus(search_id));
        if enabled && !typing_elsewhere {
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
        let mut chosen: Option<Answer> = None;
        let fresh = context.memory(|memory| memory.data.get_temp::<i64>(search_id) != Some(*id));
        egui::Window::new("Choose")
            .id(egui::Id::new("prompt-choice"))
            .default_pos(table.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .default_width(width)
            .max_width(width)
            .collapsible(false)
            .resizable(false)
            .constrain_to(table)
            .show(context, |ui| {
                ui.set_max_width(width);
                ui.add_enabled_ui(enabled, |ui| {
                    mana::label(ui, &choice.message, |text| RichText::new(text).strong());
                    if !choice.sub_message.is_empty() {
                        mana::label(ui, &choice.sub_message, |text| {
                            RichText::new(text).color(theme::MUTED)
                        });
                    }
                    if choice.search {
                        let field = ui.add(
                            egui::TextEdit::singleline(search)
                                .id(search_id)
                                .hint_text("Search")
                                .desired_width(f32::INFINITY),
                        );
                        if fresh {
                            field.request_focus();
                        }
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .max_height(table.height() * 0.55)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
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
                                        let card = self
                                            .named
                                            .entry(name.clone())
                                            .or_insert_with(|| {
                                                store.card_named(name, dungeon).ok().flatten().map(
                                                    |(printing, faces)| {
                                                        catalogue_card(&printing, &faces)
                                                    },
                                                )
                                            })
                                            .clone();
                                        match card {
                                            Some(card) => row.on_hover_ui(|ui| {
                                                card_preview(ui, &card, images);
                                            }),
                                            None => row,
                                        }
                                    }
                                    Some(ChoiceHint::Object(object)) if row.hovered() => {
                                        match find_card(view, None, &self.hands, *object) {
                                            Some(card) => row.on_hover_ui(|ui| {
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
        context.memory_mut(|memory| memory.data.insert_temp(search_id, *id));
        if chosen.is_some() {
            *answer = chosen;
        }
    }

    /// A card with several spells or abilities offers them in a menu at the pointer, which is
    /// on the card that was clicked, as the stock client's ability picker does. One click
    /// chooses; so do the number keys, and Escape cancels.
    fn ability_menu(
        &mut self,
        context: &egui::Context,
        table: egui::Rect,
        answer: &mut Option<Answer>,
    ) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        let GamePrompt::Ability { message, choices } = &prompt.kind else {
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
        let done = choices.iter().find(|(id, _)| *id == ABILITY_DONE);
        // Keys go to a text field that has focus, such as the chat.
        if !context.wants_keyboard_input() {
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
            if let Some((id, _)) = done
                && context
                    .input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space))
            {
                *answer = Some(Answer::Choose(*id));
            }
            if context.input(|input| input.key_pressed(Key::Escape)) {
                *answer = Some(ability_cancel(choices));
            }
        }
        egui::Area::new(egui::Id::new(("ability-menu", prompt.id)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor + egui::vec2(6.0, 6.0))
            .constrain_to(table)
            .show(context, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(200.0);
                    ui.set_max_width(340.0);
                    mana::label(ui, message, |text| {
                        RichText::new(text).small().color(theme::MUTED)
                    });
                    ui.add_space(4.0);
                    // The server's own Done and Cancel, for the modes of a modal spell, come
                    // last under a line.
                    let (own, closing): (Vec<_>, Vec<_>) = choices
                        .iter()
                        .partition(|(id, _)| *id != ABILITY_DONE && *id != ABILITY_CANCEL);
                    for (id, label) in own {
                        if mana::menu_item(ui, label).clicked() {
                            *answer = Some(Answer::Choose(*id));
                        }
                    }
                    ui.separator();
                    for (id, label) in &closing {
                        if mana::menu_item(ui, label).clicked() {
                            *answer = Some(Answer::Choose(*id));
                        }
                    }
                    if closing.iter().all(|(id, _)| *id != ABILITY_CANCEL)
                        && mana::menu_item(ui, "Cancel").clicked()
                    {
                        *answer = Some(Answer::Boolean(false));
                    }
                });
            });
    }

    /// The card inspector: the card's picture beside its text, abilities explained.
    fn show_inspector(
        &mut self,
        context: &egui::Context,
        images: &mut CardImages,
        area: egui::Rect,
    ) {
        let Some(card) = &self.inspected else {
            return;
        };
        let texture = images.texture(card);
        let mut open = true;
        // Inside the table, sized to fit it, so it never covers your dock and its answers.
        let picture = ((area.height() - 110.0) / board::CARD_ASPECT).clamp(150.0, 320.0);
        egui::Window::new(RichText::new(&card.name).strong())
            .id(egui::Id::new("card-inspector"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(area.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .constrain_to(area)
            .show(context, |ui| {
                ui.horizontal_top(|ui| {
                    if let Some(texture) = &texture {
                        ui.add(
                            egui::Image::new((
                                texture.id(),
                                egui::vec2(picture, (picture * board::CARD_ASPECT).round()),
                            ))
                            .corner_radius(picture * board::CORNER_RADIUS),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        board::card_text(ui, card);
                    });
                });
            });
        if !open || context.input(|input| input.key_pressed(Key::Escape)) {
            self.inspected = None;
        }
    }

    fn show_chat(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        action: &mut Option<MatchAction>,
        store: &Store,
        images: &mut CardImages,
    ) {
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
            let input = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut self.chat_input)
                    .char_limit(500)
                    .hint_text("Message"),
            );
            if ui.input(|state| state.key_pressed(Key::F12)) {
                input.request_focus();
            }
            // Send, and MTG Arena's emotes (sent as ordinary chat so every client shows them)
            // with its mute for this match, beside it.
            let send = ui
                .horizontal(|ui| {
                    let send = ui
                        .add_enabled(
                            !busy && !self.chat_input.trim().is_empty(),
                            egui::Button::new("Send"),
                        )
                        .clicked();
                    if chat {
                        ui.add_enabled_ui(!busy, |ui| {
                            ui.menu_button("Emotes", |ui| {
                                for phrase in EMOTES {
                                    if ui.button(phrase).clicked() {
                                        *action = Some(MatchAction::Chat(phrase.to_owned()));
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                ui.checkbox(&mut self.muted, "Mute opponents")
                                    .on_hover_text(
                                        "Hide what the other players say in this match.",
                                    );
                            });
                        });
                    }
                    send
                })
                .inner;
            let enter = input.lost_focus() && ui.input(|state| state.key_pressed(Key::Enter));
            if (send || enter) && !self.chat_input.trim().is_empty() && !busy {
                *action = Some(MatchAction::Chat(self.chat_input.clone()));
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
        }
        egui::ScrollArea::vertical()
            .id_salt(("match-activity-scroll", self.log_selected))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for entry in entries {
                    if muted && muted_line(entry, me.as_deref()) {
                        continue;
                    }
                    if self.log_selected
                        && let Some(pieces) = self.log_links.get(&entry.message_id)
                        && let Some(view) = &self.view
                    {
                        log_line(
                            ui,
                            pieces,
                            view,
                            self.prompt.as_ref(),
                            &self.hands,
                            store,
                            images,
                        );
                        continue;
                    }
                    if entry.sender.is_empty() || self.log_selected {
                        mana::label(ui, &entry.message, |text| RichText::new(text));
                    } else {
                        crate::profanity::show_line(ui, entry, |ui, text| {
                            mana::label(ui, &text, |text| RichText::new(text));
                        });
                    }
                }
            });
    }

    fn show_dialogs(&mut self, context: &egui::Context, action: &mut Option<MatchAction>) {
        if self.shortcuts_open {
            let modal = egui::Modal::new(egui::Id::new("game-shortcuts")).show(context, |ui| {
                ui.heading("Keyboard shortcuts");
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
                        for command in Command::ALL {
                            ui.label(command.label());
                            let keys = self.keymap.hint(command);
                            ui.label(
                                RichText::new(if keys.is_empty() { "—".into() } else { keys })
                                    .strong(),
                            );
                            ui.end_row();
                        }
                        for (what, keys) in [
                            (
                                "Keep priority after casting",
                                "Ctrl+click (Cmd+click on a Mac)",
                            ),
                            ("Inspect a card, or the table's menu", "Right-click"),
                            ("Write in the chat", "F12"),
                            ("Interface size", "Ctrl and + or −, Ctrl+0"),
                            ("This list", "F1"),
                        ] {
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
            let response = egui::Modal::new(egui::Id::new("phase-stops")).show(context, |ui| {
                ui.heading("Phase stops and priority");
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| {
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
                egui::Modal::new(egui::Id::new("confirm-game-action")).show(context, |ui| {
                    ui.heading(command.label());
                    let message = match command {
                        PlayerAction::Rollback(0) => {
                            "Ask the table to return to the start of the current turn?".into()
                        }
                        PlayerAction::Rollback(turns) => format!(
                            "Ask the table to return to the start of the turn {turns} turns ago?"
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
            let response = egui::Modal::new(egui::Id::new("game-error")).show(context, |ui| {
                ui.heading("XMage reported a game error");
                ui.label(
                    "The server hit an error while running this game. \
                     Copy the report to send it to the server's operators.",
                );
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(error).monospace()).selectable(true));
                    });
                ui.horizontal(|ui| {
                    (
                        ui.button("Copy report").clicked(),
                        ui.button("Close").clicked(),
                    )
                })
                .inner
            });
            if response.inner.0 {
                context.copy_text(self.error_report(error));
            }
            if response.inner.1 || response.should_close() {
                self.error = None;
            }
        } else if let Some(message) = self.messages.front() {
            let response = egui::Modal::new(egui::Id::new("game-message")).show(context, |ui| {
                ui.heading("Game message");
                ui.label(message);
                ui.button("OK").clicked()
            });
            if response.inner || response.should_close() {
                self.messages.pop_front();
            }
        } else if let Some(result) = self.result.as_ref().filter(|_| {
            // At the end of a match the Victory or Defeat banner shows first, as in MTG Arena.
            let now = context.input(|input| input.time);
            self.result_open
                && !(self.ended
                    && self
                        .banner_since
                        .is_none_or(|since| now - since < BANNER_SECONDS + 1.0))
        }) {
            let response = egui::Modal::new(egui::Id::new("game-result")).show(context, |ui| {
                let heading = RichText::new(if result.game_info.is_empty() {
                    "Game over"
                } else {
                    &result.game_info
                })
                .heading();
                ui.label(if result.won {
                    heading.color(Color32::from_rgb(126, 204, 148))
                } else {
                    heading
                });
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
                    if let Some(duration) = result.duration {
                        let seconds = duration.as_secs();
                        ui.label(format!(
                            "Game length · {}:{:02}",
                            seconds / 60,
                            seconds % 60
                        ));
                    }
                });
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
                            row("Damage dealt", stats.damage_dealt.to_string());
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
                                name.push_str(" · left");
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

    fn show_card_list(&mut self, context: &egui::Context) {
        let Some(list) = &self.card_list else {
            return;
        };
        let mut open = true;
        egui::Window::new(&list.title)
            .id(egui::Id::new("match-card-list"))
            .open(&mut open)
            .collapsible(false)
            .default_width(320.0)
            .show(context, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(440.0)
                    .show(ui, |ui| {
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
            });
        if !open {
            self.card_list = None;
        }
    }
}

impl Prompt {
    /// The next land to tap for this payment, when lands that make one kind of mana can pay
    /// all of it (`autopay`); none for anything else.
    fn auto_pay(&self, player: Uuid) -> Option<Uuid> {
        let GamePrompt::Mana {
            message,
            confirm: false,
        } = &self.kind
        else {
            return None;
        };
        let cost = crate::autopay::remaining_cost(message)?;
        let seat = self.view.players.iter().find(|seat| seat.id == player)?;
        let sources: Vec<crate::autopay::Source> = seat
            .battlefield
            .iter()
            .filter(|card| card.is_land() && !card.tapped && self.view.playable.contains(&card.id))
            .filter_map(|card| {
                crate::autopay::land_mana(&card.type_line, &card.rules).map(|(makes, also)| {
                    crate::autopay::Source {
                        id: card.id,
                        makes,
                        also,
                    }
                })
            })
            .collect();
        // The colours of instants and flash cards still in hand stay open where they can.
        let keep: Vec<char> = self
            .view
            .hand
            .iter()
            .filter(|card| {
                card.types.split_whitespace().any(|kind| kind == "INSTANT")
                    || crate::keywords::in_rules(&card.rules, &card.name)
                        .iter()
                        .any(|(keyword, _)| keyword.name == "flash")
            })
            .flat_map(|card| crate::autopay::colours_in(&card.mana))
            .collect();
        crate::autopay::plan(&cost, &sources, &keep)?
            .first()
            .copied()
    }

    fn new(id: i64, kind: GamePrompt, view: Arc<GameView>) -> Self {
        let amounts = match &kind {
            GamePrompt::Amount { range, .. } => vec![range.initial],
            GamePrompt::MultiAmount { amounts, .. } => {
                amounts.iter().map(|amount| amount.initial).collect()
            }
            _ => Vec::new(),
        };
        Self {
            id,
            kind,
            view,
            amounts,
            search: String::new(),
            selected: None,
            special: false,
            order: None,
            auto_pay_clicked: false,
            since: std::time::Instant::now(),
        }
    }

    fn message(&self) -> &str {
        match &self.kind {
            GamePrompt::StartingPlayer(_) => "Choose who plays first",
            GamePrompt::MultiAmount { title, .. } if !title.is_empty() => title,
            GamePrompt::MultiAmount { .. } => "Assign amounts",
            GamePrompt::Mulligan(message)
            | GamePrompt::Other(message)
            | GamePrompt::Question { message, .. }
            | GamePrompt::Target { message, .. }
            | GamePrompt::Select { message, .. }
            | GamePrompt::Mana { message, .. }
            | GamePrompt::Ability { message, .. }
            | GamePrompt::Pile { message, .. }
            | GamePrompt::Amount { message, .. } => message,
            GamePrompt::Choice(choice) => &choice.message,
        }
    }

    fn confirm_key(&self) -> Option<Answer> {
        match &self.kind {
            GamePrompt::Select { .. } => Some(Answer::Boolean(false)),
            GamePrompt::Mulligan(_) => Some(Answer::Boolean(false)),
            // Space never cancels a target choice; it finishes one with targets already picked,
            // and a scry or surveil, where finishing with none keeps every card on top.
            GamePrompt::Target {
                required: false,
                chosen,
                message,
                ..
            } if !chosen.is_empty() || library_split(message).is_some() => {
                Some(Answer::Boolean(false))
            }
            GamePrompt::Question { yes, .. } if yes == "Yes" || yes == "OK" => {
                Some(Answer::Boolean(true))
            }
            GamePrompt::Mana { confirm: true, .. } => Some(Answer::Boolean(true)),
            _ => None,
        }
    }

    /// Whether the prompt opens its own menu or window, which then takes the keys.
    fn opens_window(&self) -> bool {
        matches!(
            self.kind,
            GamePrompt::Ability { .. } | GamePrompt::Choice(_)
        ) || self.has_card_choices()
    }

    /// Whether the prompt offers cards that aren't on the table, which open in a window.
    fn has_card_choices(&self) -> bool {
        match &self.kind {
            GamePrompt::Target { cards, .. } => !cards.is_empty(),
            GamePrompt::Pile { .. } => true,
            _ => false,
        }
    }

    /// The cards this prompt shows, for the inspector.
    fn cards(&self) -> Vec<&GameCard> {
        match &self.kind {
            GamePrompt::Target { cards, .. } => cards.iter().collect(),
            GamePrompt::Pile { piles, .. } => piles.iter().flatten().collect(),
            _ => Vec::new(),
        }
    }

    /// Cards to choose from, or piles to choose between, for the choice window.
    fn card_choices(
        &self,
        ui: &mut egui::Ui,
        enabled: bool,
        answer: &mut Option<Answer>,
        orders: &mut Option<MatchAction>,
        draw: &mut CardDraw<'_>,
        width: f32,
    ) {
        ui.add_enabled_ui(enabled, |ui| match &self.kind {
            // Scry and surveil, as MTG Arena lays them out: what stays on top of your library
            // and what goes to the bottom or your graveyard, a click moving a card across.
            GamePrompt::Target {
                message,
                targets,
                chosen,
                cards,
                ..
            } if library_split(message).is_some() => {
                let (kept, moved) = library_split(message).unwrap_or_default();
                ui.columns(2, |columns| {
                    for ((label, picked), ui) in [(kept, false), (moved, true)]
                        .into_iter()
                        .zip(columns.iter_mut())
                    {
                        let row: Vec<&GameCard> = cards
                            .iter()
                            .filter(|card| chosen.contains(&card.id) == picked)
                            .collect();
                        ui.label(
                            RichText::new(format!("{} · {}", label.to_uppercase(), row.len()))
                                .small()
                                .strong()
                                .color(theme::MUTED),
                        );
                        // Two cards side by side in each half, smaller when the half is narrow.
                        let width = width.min((ui.available_width() - 24.0) / 2.0).max(60.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.set_min_height(width * board::CARD_ASPECT);
                            if row.is_empty() {
                                ui.weak("Click a card to move it here");
                            }
                            for card in row {
                                let look = Look {
                                    selectable: targets.contains(&card.id) || picked,
                                    chosen: picked,
                                    ..Look::default()
                                };
                                if draw.card(ui, card, width, look) {
                                    *answer = Some(Answer::Choose(card.id));
                                }
                            }
                        });
                    }
                });
            }
            GamePrompt::Target { targets, cards, .. } => {
                ui.horizontal_wrapped(|ui| {
                    for card in cards {
                        let selectable = targets.contains(&card.id);
                        ui.vertical(|ui| {
                            let look = Look {
                                selectable,
                                ..Look::default()
                            };
                            if draw.card(ui, card, width, look) {
                                *answer = Some(Answer::Choose(card.id));
                            }
                            // Triggers waiting to be ordered can be ordered the same way from
                            // now on, as in the stock client.
                            if card.ability && selectable {
                                self.trigger_order(ui, card, orders);
                            }
                        });
                    }
                });
            }
            GamePrompt::Pile { piles, .. } => {
                for (index, cards) in piles.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        respond(
                            ui,
                            format!("Pile {} · {} cards", index + 1, cards.len()),
                            Answer::Boolean(index == 0),
                            answer,
                        );
                        ui.horizontal_wrapped(|ui| {
                            for card in cards {
                                draw.card(ui, card, width, Look::default());
                            }
                        });
                    });
                }
            }
            _ => {}
        });
    }

    /// "Always first" and "always last" for a trigger, by this ability or by its rules text.
    fn trigger_order(&self, ui: &mut egui::Ui, card: &GameCard, orders: &mut Option<MatchAction>) {
        ui.menu_button("Order", |ui| {
            let mut choose = |ui: &mut egui::Ui, label: &str, order: MatchAction| {
                if ui.button(label).clicked() {
                    *orders = Some(order);
                    ui.close();
                }
            };
            choose(
                ui,
                PlayerAction::TriggerFirst(card.id).label(),
                MatchAction::ActionThenAnswer {
                    action: PlayerAction::TriggerFirst(card.id),
                    message_id: self.id,
                    answer: Answer::Choose(card.id),
                },
            );
            choose(
                ui,
                PlayerAction::TriggerLast(card.id).label(),
                MatchAction::Player(PlayerAction::TriggerLast(card.id)),
            );
            if !card.first_rule.is_empty() {
                choose(
                    ui,
                    "Always put abilities with this text first",
                    MatchAction::Text {
                        action: TextAction::TriggerName { first: true },
                        text: card.first_rule.clone(),
                        answer: Some((self.id, Answer::Choose(card.id))),
                    },
                );
                choose(
                    ui,
                    "Always put abilities with this text last",
                    MatchAction::Text {
                        action: TextAction::TriggerName { first: false },
                        text: card.first_rule.clone(),
                        answer: None,
                    },
                );
            }
            choose(
                ui,
                PlayerAction::ResetTriggerOrder.label(),
                MatchAction::Player(PlayerAction::ResetTriggerOrder),
            );
        });
    }

    /// The prompt's answers. `pass_detail` says where passing priority leads, under the
    /// main button.
    #[allow(clippy::too_many_arguments)]
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        player: Uuid,
        enabled: bool,
        hint: &str,
        pass_detail: Option<&str>,
        answer: &mut Option<Answer>,
        orders: &mut Option<MatchAction>,
    ) {
        let id = self.id;
        let main = |ui: &mut egui::Ui, label: &str, value: Answer, answer: &mut Option<Answer>| {
            primary_answer(ui, label, None, hint, value, answer);
        };
        ui.add_enabled_ui(enabled, |ui| match &self.kind {
            GamePrompt::StartingPlayer(targets) => {
                ui.horizontal_wrapped(|ui| {
                    for seat in &self.view.players {
                        if targets.contains(&seat.id) {
                            let label = if seat.id == player {
                                "Play first".to_owned()
                            } else if self.view.players.len() == 2 {
                                "Draw first".to_owned()
                            } else {
                                format!("{} plays first", seat.name)
                            };
                            respond(ui, label, Answer::Choose(seat.id), answer);
                        }
                    }
                });
            }
            GamePrompt::Mulligan(_) => {
                ui.horizontal(|ui| {
                    main(ui, "Keep hand", Answer::Boolean(false), answer);
                    respond(ui, "Mulligan", Answer::Boolean(true), answer);
                });
            }
            GamePrompt::Question {
                yes,
                no,
                auto_answer,
                ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    if yes == "Yes" || yes == "OK" {
                        main(ui, yes, Answer::Boolean(true), answer);
                    } else {
                        respond(ui, yes, Answer::Boolean(true), answer);
                    }
                    respond(ui, no, Answer::Boolean(false), answer);
                    // XMage can answer the same question by itself for the rest of the game.
                    if let Some(text) = auto_answer {
                        ui.menu_button("Always", |ui| {
                            for (label, value) in [(yes, true), (no, false)] {
                                if ui.button(format!("Always {label}")).clicked() {
                                    *orders = Some(MatchAction::Text {
                                        action: TextAction::AutoAnswer { yes: value },
                                        text: text.clone(),
                                        answer: Some((id, Answer::Boolean(value))),
                                    });
                                    ui.close();
                                }
                            }
                            if ui.button(PlayerAction::ResetAutoAnswers.label()).clicked() {
                                *orders = Some(MatchAction::Player(PlayerAction::ResetAutoAnswers));
                                ui.close();
                            }
                        });
                    }
                });
            }
            GamePrompt::Target {
                targets,
                required,
                cards,
                chosen,
                ..
            } => {
                // Targets are chosen where they are: players by their seats, permanents and
                // spells on the table, and other cards in the window over the table.
                let seats = self
                    .view
                    .players
                    .iter()
                    .any(|seat| targets.contains(&seat.id));
                if seats || cards.len() < targets.len() {
                    ui.weak(if seats {
                        "Click a highlighted player or card."
                    } else {
                        "Click a highlighted card."
                    });
                }
                // As the stock client labels it: with nothing chosen the answer cancels, which
                // stops a spell being cast, so it isn't on Space; once targets are picked in a
                // choice of several, Done finishes with them.
                if !required {
                    if library_split(self.message()).is_some() {
                        // Scry and surveil: Done with nothing chosen keeps every card on top.
                        main(ui, "Done", Answer::Boolean(false), answer);
                    } else if chosen.is_empty() {
                        respond(ui, "Cancel", Answer::Boolean(false), answer);
                    } else {
                        main(ui, "Done", Answer::Boolean(false), answer);
                    }
                }
            }
            GamePrompt::Select {
                special, combat, ..
            } => {
                ui.horizontal_wrapped(|ui| {
                    primary_answer(
                        ui,
                        pass_label(&self.view, combat.is_some()),
                        pass_detail.filter(|_| combat.is_none()),
                        hint,
                        Answer::Boolean(false),
                        answer,
                    );
                    if let Some(label) = special {
                        respond(ui, label, Answer::Text(Some("special".into())), answer);
                    }
                });
            }
            GamePrompt::Mana { confirm, .. } => {
                let plan = self.auto_pay(player);
                let mut clicked = false;
                ui.horizontal_wrapped(|ui| {
                    if *confirm {
                        main(ui, "Confirm", Answer::Boolean(true), answer);
                    }
                    // MTG Arena taps your lands for you; here the client picks them as clicks
                    // would, when lands that make one kind of mana can pay all of it.
                    if let Some(land) = plan {
                        let before = answer.is_some();
                        main(ui, "Auto-pay", Answer::Choose(land), answer);
                        clicked = !before && answer.is_some();
                    }
                    if self.view.special {
                        respond(
                            ui,
                            "Special action",
                            Answer::Text(Some("special".into())),
                            answer,
                        );
                    }
                    respond(ui, "Cancel payment", Answer::Boolean(false), answer);
                });
                if clicked {
                    self.auto_pay_clicked = true;
                }
            }
            GamePrompt::Ability { choices, .. } => {
                ui.weak("Choose from the menu by the card, or press its number.");
                respond(ui, "Cancel", ability_cancel(choices), answer);
            }
            GamePrompt::Choice(choice) => {
                if !choice.sub_message.is_empty() {
                    mana::label(ui, &choice.sub_message, |text| {
                        RichText::new(text).color(theme::MUTED)
                    });
                }
                ui.weak("Choose in the window over the table.");
                if !choice.required {
                    respond(ui, "Cancel", Answer::Text(None), answer);
                }
            }
            GamePrompt::Pile { .. } => {}
            GamePrompt::Amount { range, .. } => {
                amount_field(ui, range, &mut self.amounts[0]);
                main(ui, "Confirm", Answer::Integer(self.amounts[0]), answer);
                respond(ui, "Cancel", Answer::Boolean(false), answer);
            }
            GamePrompt::MultiAmount {
                range,
                amounts,
                header,
                can_cancel,
                ..
            } => {
                if !header.is_empty() {
                    mana::label(ui, header, |text| RichText::new(text).color(theme::MUTED));
                }
                for (amount, value) in amounts.iter().zip(&mut self.amounts) {
                    amount_field(ui, amount, value);
                }
                // The running total, as the stock dialog counts it: so many out of the most.
                let total: i64 = self.amounts.iter().map(|value| i64::from(*value)).sum();
                let valid = (i64::from(range.min)..=i64::from(range.max)).contains(&total);
                ui.label(
                    RichText::new(if range.min == range.max {
                        format!("{total} out of {}", range.max)
                    } else {
                        format!("{total} out of {} (at least {})", range.max, range.min)
                    })
                    .color(if valid { theme::ACCENT } else { theme::WARNING }),
                );
                if ui
                    .add_enabled(valid, egui::Button::new("Confirm"))
                    .clicked()
                {
                    *answer = Some(Answer::Text(Some(
                        self.amounts
                            .iter()
                            .map(i32::to_string)
                            .collect::<Vec<_>>()
                            .join(" "),
                    )));
                }
                if *can_cancel {
                    respond(ui, "Cancel", Answer::Boolean(false), answer);
                }
            }
            GamePrompt::Other(_) => {
                ui.weak("This XMage prompt is unavailable in the Rust client.");
            }
        });
    }
}

struct BoardInteraction<'a> {
    /// Attackers striking at combat damage, and when each strikes.
    strikes: HashMap<Uuid, f64>,
    /// Cards not to draw this frame, as a spell rising to the middle of the table.
    hidden: HashSet<Uuid>,
    /// Combat damage each commander dealt each player: the player, the commander, the amount.
    commander_damage: Vec<(Uuid, String, i64)>,
    player: Option<Uuid>,
    answer: &'a mut Option<Answer>,
    prompt: Option<&'a Prompt>,
    draw: CardDraw<'a>,
    width: f32,
    attackers: &'a HashSet<Uuid>,
    blockers: &'a HashSet<Uuid>,
    now: f64,
    life: &'a HashMap<Uuid, LifeMark>,
    /// Seconds since the view arrived, for the clock of the player with priority.
    clock_elapsed: f64,
    menus: SeatMenus,
    /// A player action chosen from a seat's menu this frame.
    request: Option<PlayerAction>,
    /// Permanents new since your last turn, glowing while the turn recap shows.
    fresh: HashSet<Uuid>,
    /// Seconds since each permanent landed, for its burst of light.
    landed: HashMap<Uuid, f32>,
}

/// The cards of your deck's main section still to draw, by name with how many, and the names
/// all drawn or played: the deck less what is in your hand, on your battlefield, in your
/// graveyard, exile and command zone (tokens aside).
fn library_cards(
    deck: &Deck,
    view: &GameView,
    mine: &GamePlayer,
) -> (Vec<(String, u64)>, Vec<String>) {
    let mut seen: HashMap<String, u64> = HashMap::new();
    for card in view
        .hand
        .iter()
        .chain(&mine.battlefield)
        .chain(&mine.graveyard)
        .chain(&mine.exile)
        .chain(&mine.command)
        .filter(|card| !card.token)
    {
        *seen.entry(card.name.to_lowercase()).or_default() += 1;
    }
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
struct SeatMenus {
    /// The local player may act: deck views and their own settings.
    player_actions: bool,
    /// Players and spectators may ask another player to show their hand.
    hand_requests: bool,
    modes: PlayModes,
    /// Players whose hands you already see.
    shown: Vec<String>,
}

/// One game's mana payment and hand request settings, which XMage keeps per game.
#[derive(Clone, Copy)]
struct PlayModes {
    auto_payment: bool,
    restricted: bool,
    first_ability: bool,
    hand_requests: bool,
}

impl Default for PlayModes {
    fn default() -> Self {
        Self::from_preferences(&GamePreferences::default())
    }
}

impl PlayModes {
    fn from_preferences(preferences: &GamePreferences) -> Self {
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
    fn seats(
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
        let (attackers, blockers) = (self.attackers, self.blockers);
        let role =
            |id: Uuid| u8::from(attackers.contains(&id)) + 2 * u8::from(blockers.contains(&id));
        let mut smallest = f32::INFINITY;
        for (index, (seat, region)) in seats.iter().zip(&regions).enumerate() {
            let top = index != bottom;
            glass(ui.painter(), *region, seat.active);
            let inner = region.shrink(board::SEAT_MARGIN);
            let sidebar =
                egui::Rect::from_min_size(inner.min, egui::vec2(SIDEBAR_WIDTH, inner.height()));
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
            self.seat_sidebar(&mut side_ui, seat, Some(seat.id) == self.player);
            if let Some(choice) = choice {
                let breath = 0.5 + 0.5 * (self.now * 4.0).sin() as f32;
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
            let width = board::fit_width(field.size(), |width, inner| {
                board::seat_height(width, inner, seat, top, &open, &role)
            });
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
            self.battlefield(&mut seat_ui, seat, top);
        }
        if smallest.is_finite() {
            self.width = smallest;
        }
    }

    /// The right column under the chat: the stack, newest first, then revealed and looked-at
    /// cards. Each section folds; cards shrink to fit the open sections down to a readable
    /// size, and the column scrolls past that.
    fn stack_column(&mut self, ui: &mut egui::Ui, view: &GameView, hands: &[CardZone]) {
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
        let pile_area = egui::vec2(
            ui.available_width() - 6.0,
            (if others_open {
                ui.available_height() * 0.6
            } else {
                ui.available_height()
            } - 34.0 * counts.len() as f32
                - 8.0)
                .max(120.0),
        );
        let mut grid_counts = counts.clone();
        grid_counts[0] = 0;
        let width = board::fit_sections(
            ui.available_size()
                - egui::vec2(0.0, 8.0 + if counts[0] > 0 { pile_area.y } else { 0.0 }),
            &grid_counts,
            34.0,
            150.0,
        )
        .max(STACK_MIN_WIDTH);
        egui::ScrollArea::vertical()
            .id_salt("stack-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, ((title, cards), mut state)) in
                    sections.into_iter().zip(states).enumerate()
                {
                    // The whole title folds the section, not only its triangle.
                    let label =
                        egui::Label::new(RichText::new(title).small().strong().color(theme::MUTED))
                            .sense(egui::Sense::click());
                    let clicked = ui
                        .horizontal(|ui| {
                            state.show_toggle_button(
                                ui,
                                egui::collapsing_header::paint_default_icon,
                            );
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
            });
    }

    /// The stack as a pile, as MTG Arena shows it: the newest object large enough to read at
    /// the bottom, each older one above it showing its name strip. Every card answers clicks
    /// and shows its picture and text on hover as anywhere else.
    fn stack_pile(&mut self, ui: &mut egui::Ui, newest_first: &[&GameCard], area: egui::Vec2) {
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
    fn chosen(&self, id: Uuid) -> bool {
        self.prompt.is_some_and(|prompt| {
            matches!(&prompt.kind, GamePrompt::Target { chosen, .. } if chosen.contains(&id))
        })
    }

    fn legal(&self, id: Uuid) -> bool {
        match (self.prompt, self.player) {
            (Some(prompt), Some(player)) => {
                prompt
                    .kind
                    .accepts(&Answer::Choose(id), &prompt.view, player)
            }
            _ => false,
        }
    }

    fn look(&self, card: &GameCard, battlefield: bool) -> Look {
        Look {
            selectable: self.legal(card.id),
            chosen: self.chosen(card.id),
            attacking: self.attackers.contains(&card.id),
            blocking: self.blockers.contains(&card.id),
            battlefield,
            fresh: battlefield && self.fresh.contains(&card.id),
            landed: self.landed.get(&card.id).copied().filter(|_| battlefield),
            step: 0.0,
            lunge: 0.0,
        }
    }

    /// Your hand as a fan, sized to the dock's height: cards sit side by side while they fit and
    /// overlap evenly as the hand grows. The card under the pointer lifts above its neighbours.
    /// Your hand, in the order you arranged it. Click a card to play it, or drag it onto the
    /// table as in MTG Arena; drop it elsewhere in the hand to move it there, as the stock
    /// client allows. New cards join at the right.
    fn hand(&mut self, ui: &mut egui::Ui, cards: &[GameCard], order: &mut Vec<Uuid>) {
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
        let width = ((room.y - 10.0).max(40.0) / board::CARD_ASPECT)
            .floor()
            .min(200.0);
        let size = board::slot_size(width, false);
        let (_, area) = ui.allocate_space(room);
        let rects: Vec<egui::Rect> = board::fan_offsets(room.x, shown.len(), size.x, 8.0)
            .into_iter()
            .map(|offset| {
                egui::Rect::from_min_size(
                    egui::pos2(area.left() + offset, area.bottom() - size.y),
                    size,
                )
            })
            .collect();
        let pointer = ui.input(|input| input.pointer.latest_pos());
        let raised = ui
            .input(|input| input.pointer.hover_pos())
            .and_then(|pointer| rects.iter().rposition(|rect| rect.contains(pointer)));
        let draw_order = (0..shown.len())
            .filter(|index| Some(*index) != raised)
            .chain(raised);
        let mut dropped = None;
        for index in draw_order {
            let card = shown[index];
            let look = self.look(card, false);
            let (chosen, response) = self.draw.draggable_card_at(ui, rects[index], card, look);
            if chosen {
                *self.answer = Some(Answer::Choose(card.id));
            }
            if response.dragged()
                && let Some(pointer) = pointer
            {
                let lifted = egui::Rect::from_center_size(pointer, rects[index].size() * 1.06);
                self.draw.floating(ui.ctx(), card, lifted, look);
            }
            if response.drag_stopped()
                && let Some(pointer) = pointer
            {
                dropped = Some((index, pointer, look.selectable));
            }
        }
        if let Some((index, pointer, playable)) = dropped {
            if pointer.y < area.top() - 12.0 {
                // Dropped on the table: play it, when XMage lets you.
                if playable {
                    *self.answer = Some(Answer::Choose(shown[index].id));
                }
            } else if area.expand(12.0).contains(pointer) {
                let target = rects
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        (a.center().x - pointer.x)
                            .abs()
                            .total_cmp(&(b.center().x - pointer.x).abs())
                    })
                    .map_or(index, |(target, _)| target);
                let moved = order.remove(index);
                order.insert(target.min(order.len()), moved);
            }
        }
    }

    /// Cards in wrapped rows, bottom-aligned so tapped cards keep their bottom edge.
    fn cards<'card>(
        &mut self,
        ui: &mut egui::Ui,
        cards: impl IntoIterator<Item = &'card GameCard>,
        battlefield: bool,
        width: f32,
    ) {
        let cards: Vec<_> = cards.into_iter().collect();
        let sizes: Vec<_> = cards
            .iter()
            .map(|card| board::slot_size(width, battlefield && card.tapped))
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
    fn battlefield(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, top: bool) {
        for (label, cards) in self.open_zones(ui.ctx(), seat) {
            ui.label(
                RichText::new(label.to_uppercase())
                    .small()
                    .strong()
                    .color(theme::MUTED),
            );
            let width = self.width * board::ZONE_SCALE;
            self.cards(ui, cards, false, width);
        }
        self.permanents(ui, seat, top);
    }

    /// The player's sidebar: who they are, life, library and hand, graveyard and exile, the mana
    /// pool, counters and designations.
    fn seat_sidebar(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, local: bool) {
        // A short seat, as with three or more players in a small window, packs the same
        // details tighter: life beside the name, counts and zones in one block.
        let compact = ui.available_height() < 250.0;
        ui.spacing_mut().item_spacing = if compact {
            egui::vec2(4.0, 4.0)
        } else {
            egui::vec2(6.0, 6.0)
        };
        let avatar = if compact { 30.0 } else { 38.0 };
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
                let (disc, _) =
                    ui.allocate_exact_size(egui::vec2(avatar, avatar), egui::Sense::hover());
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
                if compact {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.life_total(ui, seat, egui::vec2(46.0, 30.0), 24.0);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            identity_text(ui, seat, local, self.clock_elapsed);
                        });
                    });
                    return;
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    identity_text(ui, seat, local, self.clock_elapsed);
                });
            })
            .response
            .rect;

        // The life total, with other players' hands as face-down backs beside it.
        let life_row = if compact {
            identity
        } else {
            ui.horizontal(|ui| {
                self.life_total(ui, seat, egui::vec2(74.0, 34.0), 30.0);
                // XMage sends only the count of another player's hand.
                if !local {
                    hand_backs(ui, seat.hand_count);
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
        // Combat damage from each commander, toward the 21 that loses the game: amber from 12,
        // red from 18, as XMage Nexus warns.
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
            marks.push((format!("{commander} {amount}/21"), tone));
        }
        if seat.wins_needed > 1 {
            marks.push((
                format!("Wins {}/{}", seat.wins, seat.wins_needed),
                theme::TEXT,
            ));
        }
        if compact {
            // One block of counts, zones and marks, and the mana pool only while it holds mana.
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
    fn life_total(&self, ui: &mut egui::Ui, seat: &GamePlayer, size: egui::Vec2, font: f32) {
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
    fn seat_menu(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, local: bool, label: &str) {
        let decks = self.menus.player_actions && (local || !seat.human);
        // Computers always agree; people answer a request XMage shows them.
        let ask = !local
            && !seat.left
            && self.menus.hand_requests
            && !self.menus.shown.contains(&seat.name);
        let own = local && self.menus.player_actions;
        if !(decks || ask || own) {
            return;
        }
        let modes = self.menus.modes;
        let mut chosen = None;
        let menu = ui.menu_button(RichText::new(label).small(), |ui| {
            let mut button = |ui: &mut egui::Ui, action: PlayerAction| {
                if ui.button(action.label()).clicked() {
                    chosen = Some(action);
                    ui.close();
                }
            };
            if decks {
                button(ui, PlayerAction::ViewDeck(seat.id));
                button(ui, PlayerAction::ViewSideboard(seat.id));
            }
            if ask {
                button(ui, PlayerAction::RequestHand(seat.id));
            }
            if own {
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
                    if ui.checkbox(&mut checked, label).changed() {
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
                    if ui.button(action.label()).clicked() {
                        chosen = Some(action);
                        ui.close();
                    }
                }
            }
        });
        if label != "Options" {
            menu.response.on_hover_text("Options");
        }
        if chosen.is_some() {
            self.request = chosen;
        }
    }

    /// The mana pool as six coloured discs with their amounts. While XMage asks you to pay, a
    /// colour you hold breathes and a click spends it.
    fn mana_pool(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, local: bool) {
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
                    let breath = 0.5 + 0.5 * (self.now * 4.0).sin() as f32;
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

    fn permanents(&mut self, ui: &mut egui::Ui, seat: &GamePlayer, top: bool) {
        if seat.battlefield.is_empty() {
            ui.weak("No permanents");
            return;
        }
        let role = |id: Uuid| {
            if self.attackers.contains(&id) {
                1
            } else if self.blockers.contains(&id) {
                2
            } else {
                0
            }
        };
        let mut rows = board::rows(seat, top, role);
        // A bottom seat is laid out from its edge upward, so its rows come in reverse.
        if !top {
            rows.reverse();
        }
        let width = self.width;
        for row in rows {
            let sizes: Vec<_> = row
                .iter()
                .map(|slot| board::slot_rects(slot, width).0)
                .collect();
            let areas = board::flow(ui, &sizes, egui::vec2(10.0, 10.0));
            ui.add_space(4.0);
            for (slot, area) in row.iter().zip(areas) {
                // Attackers step toward the middle of the table: down from the top seat, up
                // from the bottom one.
                // Its attachments, tucked behind it, step with it.
                let step = width * board::CARD_ASPECT * 0.12 * if top { 1.0 } else { -1.0 };
                let attacking = slot
                    .pile
                    .iter()
                    .any(|card| self.attackers.contains(&card.id));
                // At combat damage, each attacker lunges at its defender in its turn.
                let length = crate::effects::seconds(STRIKE_SECONDS);
                let lunge = slot
                    .pile
                    .iter()
                    .find_map(|card| self.strikes.get(&card.id))
                    .map_or(0.0, |start| {
                        let p = ((self.now - start) / length) as f32;
                        if (0.0..1.0).contains(&p) {
                            (p * std::f32::consts::PI).sin() * step * 2.5
                        } else {
                            0.0
                        }
                    });
                let looks: Vec<_> = slot
                    .attachments
                    .iter()
                    .chain(&slot.pile)
                    .map(|card| {
                        let mut look = self.look(card, true);
                        if attacking {
                            look.step = step;
                            look.lunge = lunge;
                        }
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

    fn zones(seat: &GamePlayer) -> Vec<(&'static str, &[GameCard])> {
        let mut zones: Vec<(&'static str, &[GameCard])> =
            vec![("Graveyard", &seat.graveyard), ("Exile", &seat.exile)];
        if !seat.command.is_empty() {
            zones.push(("Command", &seat.command));
        }
        zones
    }

    /// The zones to show open: those the player opened, and any holding a legal choice.
    fn open_zones<'seat>(
        &self,
        context: &egui::Context,
        seat: &'seat GamePlayer,
    ) -> Vec<(&'static str, &'seat [GameCard])> {
        Self::zones(seat)
            .into_iter()
            .filter(|(label, cards)| {
                let opened = context.data(|data| {
                    data.get_temp::<bool>(zone_id(seat.id, label))
                        .unwrap_or(false)
                });
                !cards.is_empty() && (opened || cards.iter().any(|card| self.legal(card.id)))
            })
            .collect()
    }

    fn zone_toggles(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            self.zone_buttons(ui, seat);
        });
    }

    /// The graveyard, exile and command buttons that open those zones on the seat.
    fn zone_buttons(&mut self, ui: &mut egui::Ui, seat: &GamePlayer) {
        for (label, cards) in Self::zones(seat) {
            let id = zone_id(seat.id, label);
            let opened = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(id).unwrap_or(false));
            let mut toggle = ui.add_enabled(
                !cards.is_empty(),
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

fn zone_id(seat: Uuid, label: &str) -> egui::Id {
    egui::Id::new(("seat-zone", seat, label))
}

/// Where the opening hand shows during a mulligan: as large as the table allows, up to the
/// hand's full card size, centred.
fn opening_hand_rect(table: egui::Rect, count: usize) -> egui::Rect {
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

/// A new turn across the middle of the table, as MTG Arena announces it: "Your turn" in the
/// accent colour or "Computer 1's turn", with the turn's number above, centred on `centre`.
fn turn_banner(painter: &egui::Painter, table: egui::Rect, banner: &TurnBanner, centre: f32) {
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
fn result_banner(painter: &egui::Painter, table: egui::Rect, result: &GameResult) {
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
fn phase_tint(step: &str) -> Color32 {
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
fn pass_label(view: &GameView, combat: bool) -> &'static str {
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

/// The view with the permanents that came onto the battlefield this turn marked, from the
/// battlefield of the view before: a permanent that wasn't there before entered in this view's
/// turn. One that changes sides keeps its object and isn't new; one that leaves and comes back
/// is. The first view marks nothing, so a game joined midway shows no marks for what was
/// already there.
fn mark_entered(
    view: &Arc<GameView>,
    seen: &mut Option<HashSet<Uuid>>,
    entered: &mut HashMap<Uuid, i64>,
) -> Arc<GameView> {
    let now: HashSet<Uuid> = view
        .players
        .iter()
        .flat_map(|player| player.battlefield.iter().map(|card| card.id))
        .collect();
    if let Some(before) = seen.as_ref() {
        for id in now.difference(before) {
            entered.insert(*id, view.turn);
        }
    }
    entered.retain(|id, _| now.contains(id));
    *seen = Some(now);
    let new_this_turn = |card: &GameCard| entered.get(&card.id) == Some(&view.turn);
    if !view
        .players
        .iter()
        .flat_map(|player| &player.battlefield)
        .any(new_this_turn)
    {
        return Arc::clone(view);
    }
    let mut marked = (**view).clone();
    for card in marked
        .players
        .iter_mut()
        .flat_map(|player| player.battlefield.iter_mut())
    {
        card.entered = entered.get(&card.id) == Some(&view.turn);
    }
    Arc::new(marked)
}

/// The cards that came into your hand from your library between two views: new in the hand
/// and seen nowhere else before (a card returned from the table or a graveyard keeps its object
/// and isn't one). Only while the game is under way, so the opening hand and mulligans, which
/// show large already, aren't.
fn drawn_cards(before: &GameView, after: &GameView) -> Vec<GameCard> {
    if before.step.is_empty() || after.step.is_empty() {
        return Vec::new();
    }
    // As many as your library shrank by: a card returned from the stack (whose spell had its
    // own object) or the command zone came from elsewhere.
    let library = |view: &GameView| {
        view.players
            .iter()
            .find(|player| Some(player.id) == view.player)
            .map(|player| player.library_count)
    };
    let drawn = match (library(before), library(after)) {
        (Some(before), Some(after)) => usize::try_from(before - after).unwrap_or(0),
        _ => return Vec::new(),
    };
    let known: HashSet<Uuid> = before
        .hand
        .iter()
        .chain(&before.stack)
        .chain(before.players.iter().flat_map(|player| {
            player
                .battlefield
                .iter()
                .chain(&player.graveyard)
                .chain(&player.exile)
                .chain(&player.command)
        }))
        .map(|card| card.id)
        .collect();
    // A spell that left the stack and a card of its name in your hand: returned, not drawn.
    let mut returned: Vec<&str> = before
        .stack
        .iter()
        .filter(|card| !card.ability && !after.stack.iter().any(|now| now.id == card.id))
        .map(|card| card.name.as_str())
        .collect();
    let mut cards = Vec::new();
    for card in after
        .hand
        .iter()
        .filter(|card| !known.contains(&card.id) && !card.face_down)
    {
        if let Some(index) = returned.iter().position(|name| *name == card.name) {
            returned.remove(index);
            continue;
        }
        cards.push(card.clone());
    }
    cards.truncate(drawn);
    cards
}

/// For XMage's scry and surveil choices (`PlayerImpl.scry` and `surveil` ask for the cards
/// "to PUT on the BOTTOM of your library (Scry)" or "into your GRAVEYARD (Surveil)"), the names
/// of the two rows: the cards that stay on top, and the ones you choose to move.
fn library_split(message: &str) -> Option<(&'static str, &'static str)> {
    if message.contains("(Scry)") {
        Some(("Stay on top", "To the bottom"))
    } else if message.contains("(Surveil)") {
        Some(("Stay on top", "Into your graveyard"))
    } else {
        None
    }
}

/// Combat damage each commander dealt each player in a Commander game, read from the lines
/// XMage's `CommanderInfoWatcher` adds to a commander's rules ("Commander did 7 combat damage
/// to player Bob."), in every zone the view shows but the stack (where a spell has an object of
/// its own): the player, the commander's card, its name, the amount. Two commanders of one name
/// stay apart, by their cards.
fn commander_damage(view: &GameView) -> Vec<(Uuid, Uuid, String, i64)> {
    let mut found: Vec<(Uuid, Uuid, String, i64)> = Vec::new();
    let cards = view
        .players
        .iter()
        .flat_map(|seat| {
            seat.battlefield
                .iter()
                .chain(&seat.command)
                .chain(&seat.graveyard)
                .chain(&seat.exile)
        })
        .chain(&view.hand);
    for card in cards {
        for line in card.rules.lines() {
            let Some((_, rest)) = line.split_once(" did ") else {
                continue;
            };
            let Some((amount, player)) = rest.split_once(" combat damage to player ") else {
                continue;
            };
            let Ok(amount) = amount.trim().parse::<i64>() else {
                continue;
            };
            let player = player.trim().trim_end_matches('.');
            let Some(target) = view.players.iter().find(|seat| seat.name == player) else {
                continue;
            };
            // A commander shown twice (a card in two views) counts once.
            if !found
                .iter()
                .any(|(id, commander, _, _)| *id == target.id && *commander == card.id)
            {
                found.push((target.id, card.id, card.name.clone(), amount));
            }
        }
    }
    found
}

/// A mechanic in play beyond the cards: its name, who has it, and what it does.
#[derive(Debug, PartialEq)]
struct Mechanic {
    name: String,
    holders: Vec<String>,
    meaning: String,
}

/// The mechanics in play, from the view: the monarch and the initiative, each designation
/// (such as the city's blessing), counters on players (poison, energy, experience, rad and the
/// like), and what sits in command zones besides commanders (emblems, dungeons, the Ring,
/// planes), each with its holders and its meaning.
fn mechanics(view: &GameView) -> Vec<Mechanic> {
    let mut found: Vec<Mechanic> = Vec::new();
    let mut add = |name: String, holder: String, meaning: &str| match found
        .iter_mut()
        .find(|known| known.name == name)
    {
        Some(known) => {
            if !known.holders.contains(&holder) {
                known.holders.push(holder);
            }
        }
        None => found.push(Mechanic {
            name,
            holders: vec![holder],
            meaning: meaning.to_owned(),
        }),
    };
    for seat in &view.players {
        if seat.monarch {
            add(
                "The monarch".into(),
                seat.name.clone(),
                "Draws a card at the end of their turn. A player who deals combat damage to \
                 the monarch becomes the monarch.",
            );
        }
        if seat.initiative {
            add(
                "The initiative".into(),
                seat.name.clone(),
                "Ventures into the Undercity on taking it and at the start of their upkeep. A \
                 player who deals combat damage to them takes it.",
            );
        }
        for designation in &seat.designations {
            let meaning = match designation.to_lowercase().as_str() {
                name if name.contains("blessing") => {
                    "Ascend: kept for the rest of the game once they control ten permanents."
                }
                _ => "",
            };
            add(designation.clone(), seat.name.clone(), meaning);
        }
        for (counter, count) in &seat.counters {
            let meaning = match counter.to_lowercase().as_str() {
                "poison" => "A player with ten or more poison counters loses the game.",
                "energy" => "Paid as {E} by the cards that use it.",
                "experience" => "Counted by the cards that care about experience.",
                "rad" => {
                    "At the start of their precombat main phase they mill that many cards and \
                     lose 1 life and a rad counter for each nonland card milled."
                }
                "ticket" => "Paid by Attractions and other cards that use tickets.",
                _ => "",
            };
            add(
                format!("{} counters", title_word(counter)),
                format!("{} ({count})", seat.name),
                meaning,
            );
        }
        for object in &seat.command {
            let kind = object.type_line.to_lowercase();
            let commander = object.types.split_whitespace().any(|kind| {
                matches!(
                    kind,
                    "CREATURE" | "PLANESWALKER" | "INSTANT" | "SORCERY" | "ARTIFACT"
                )
            }) && !kind.contains("emblem");
            if commander || object.name.is_empty() {
                continue;
            }
            let first = object.rules.lines().next().unwrap_or_default();
            add(object.name.clone(), seat.name.clone(), first);
        }
    }
    found
}

/// The turn's steps in XMage's order, as the game view names them.
const TURN_STEPS: [&str; 13] = [
    "UNTAP",
    "UPKEEP",
    "DRAW",
    "PRECOMBAT_MAIN",
    "BEGIN_COMBAT",
    "DECLARE_ATTACKERS",
    "DECLARE_BLOCKERS",
    "FIRST_COMBAT_DAMAGE",
    "COMBAT_DAMAGE",
    "END_COMBAT",
    "POSTCOMBAT_MAIN",
    "END_TURN",
    "CLEANUP",
];

/// Where passing priority leads with an empty stack, as MTG Arena names it under its main
/// button ("To combat", "End turn"). Read the way XMage's `HumanPlayer` plays the turn: the next
/// step that has one of your stops for this turn; the attack on your turn while a creature of
/// yours is untapped, free of summoning sickness (haste counts, as XMage sends it) and without
/// defender; blocks and damage once creatures attack, where XMage always stops; otherwise the
/// end of your turn, or whose turn comes next. XMage has the last word: an effect can still keep
/// a creature from attacking.
fn pass_destination(view: &GameView, me: Uuid, stops: &GamePreferences) -> Option<String> {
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
fn primary_answer(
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
        let breath = 0.5 + 0.5 * (ui.input(|input| input.time) * 2.2).sin() as f32;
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

fn respond(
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

fn amount_field(ui: &mut egui::Ui, amount: &Amount, value: &mut i32) {
    ui.horizontal(|ui| {
        mana::label(ui, &amount.label, |text| RichText::new(text));
        ui.add(egui::DragValue::new(value).range(amount.min..=amount.max));
    });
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
const AUTO_TARGET: [(&str, &str); 3] = [
    ("None", "You choose every target yourself."),
    (
        "Most",
        "Everything except effects that hurt you, such as discarding, destroying, sacrificing \
         or exiling something of yours.",
    ),
    ("All", "Every target with only one possible choice."),
];

/// The stock client's sounds for what changed between two views (`BattlefieldPanel`,
/// `CardPanel` and `CombatManager`): one for permanents that entered, an artifact before a
/// creature before anything else; one when a creature left; one for tapping; and one each when
/// attackers or blockers are declared.
fn view_sounds(before: &GameView, after: &GameView) -> Vec<Sound> {
    let permanents = |view: &GameView| -> HashMap<Uuid, (bool, bool, bool)> {
        view.players
            .iter()
            .flat_map(|player| &player.battlefield)
            .map(|card| {
                let types = card.types.to_ascii_lowercase();
                (
                    card.id,
                    (
                        types.contains("artifact"),
                        types.contains("creature"),
                        card.tapped,
                    ),
                )
            })
            .collect()
    };
    let (old, new) = (permanents(before), permanents(after));
    let entered: Vec<_> = new
        .iter()
        .filter(|(id, _)| !old.contains_key(id))
        .map(|(_, kind)| *kind)
        .collect();
    let mut sounds = Vec::new();
    if entered.iter().any(|(artifact, _, _)| *artifact) {
        sounds.push(Sound::AddArtifact);
    } else if entered.iter().any(|(_, creature, _)| *creature) {
        sounds.push(Sound::Summon);
    } else if !entered.is_empty() {
        sounds.push(Sound::AddPermanent);
    }
    if old
        .iter()
        .any(|(id, (_, creature, _))| *creature && !new.contains_key(id))
    {
        sounds.push(Sound::CreatureDied);
    }
    if new
        .iter()
        .any(|(id, (_, _, tapped))| *tapped && old.get(id).is_some_and(|(_, _, was)| !was))
    {
        sounds.push(Sound::TapPermanent);
    }
    let count = |view: &GameView, blockers: bool| -> usize {
        view.combat
            .iter()
            .map(|group| {
                if blockers {
                    group.blockers.len()
                } else {
                    group.attackers.len()
                }
            })
            .sum()
    };
    if count(after, false) > count(before, false) {
        sounds.push(Sound::Attack);
    }
    if count(after, true) > count(before, true) {
        sounds.push(Sound::Block);
    }
    sounds
}

/// Your stops as the phase strip shows them.
#[derive(Clone, Copy)]
struct StopMarks {
    preferences: GamePreferences,
    /// Whether the turn under way is yours; a click on a step changes its stop for that turn.
    own_turn: bool,
    editable: bool,
}

/// The turn's steps as a track with the current step highlighted. With your stops, as MTG
/// Arena's phase bar shows them, an amber mark under a step stops there on your turn and a
/// blue mark over it stops there on opponents' turns. A click on a step changes its stop for
/// the turn under way and a right-click offers both, which become your saved phase stops.
fn phase_strip(ui: &mut egui::Ui, step: &str, marks: Option<StopMarks>) -> Option<GamePreferences> {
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
fn column_card(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 14.0_f32, theme::SURFACE);
    painter.rect_stroke(
        rect,
        14.0_f32,
        egui::Stroke::new(1.0_f32, theme::BORDER),
        egui::StrokeKind::Inside,
    );
}

/// A small fan of face-down card backs, one per card in a player's hand (up to seven).
fn hand_backs(ui: &mut egui::Ui, count: i64) {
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
fn glass(painter: &egui::Painter, rect: egui::Rect, active: bool) {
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

fn mana_fill(color: ManaColor) -> Color32 {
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
fn title_word(word: &str) -> String {
    let lower = word.to_lowercase();
    let mut characters = lower.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

/// A card anywhere in the game view or the current prompt, by id.
/// The words a card carries for choices: its name, its card types and subtypes, and its
/// colours, lowercased. "Legendary Creature — Human Soldier" gives creature, human and soldier.
fn card_terms(name: &str, type_line: &str, mana: &str) -> Vec<String> {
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
fn deck_terms(deck: &Deck, store: &Store) -> HashMap<String, u32> {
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
fn seen_terms(view: &GameView) -> HashSet<String> {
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
fn choice_order(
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
fn catalogue_card(printing: &Printing, faces: &[Face]) -> GameCard {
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
/// one to see the card, as it is in the game when it is still there, otherwise its printing
/// from the catalogue.
fn log_line(
    ui: &mut egui::Ui,
    pieces: &[LogPiece],
    view: &GameView,
    prompt: Option<&Prompt>,
    hands: &[CardZone],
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
                        let card = id
                            .and_then(|id| find_card(view, prompt, hands, id))
                            .cloned()
                            .or_else(|| {
                                store
                                    .preferred_printing(alternative.as_deref().unwrap_or(name))
                                    .ok()
                                    .flatten()
                                    .map(|(printing, faces)| catalogue_card(&printing, &faces))
                            });
                        match card {
                            Some(card) => card_preview(ui, &card, images),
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
fn card_preview(ui: &mut egui::Ui, card: &GameCard, images: &mut CardImages) {
    ui.set_max_width(260.0);
    if let Some(texture) = images.texture(card) {
        let width = 240.0;
        ui.add(
            egui::Image::new(&texture)
                .fit_to_exact_size(egui::vec2(width, width * board::CARD_ASPECT))
                .corner_radius(width * 0.045),
        );
    } else {
        // The picture is still loading; ask for another frame while the tooltip is open.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    board::card_text(ui, card);
}

/// The ability menu's entries for finishing and cancelling the modes of a modal spell, which
/// XMage adds itself (`Modes.CHOOSE_OPTION_DONE_ID` and `CHOOSE_OPTION_CANCEL_ID`).
const ABILITY_DONE: Uuid = Uuid::from_u128(0x33e72ad6_17ae_4bfb_a097_6e7aa06b49e9);
const ABILITY_CANCEL: Uuid = Uuid::from_u128(0x0125bd0c_5610_4eba_bc80_fc6d0a7b9de6);

/// Cancels an ability choice: by the server's own Cancel entry when it sent one, which also
/// clears the modes chosen so far, otherwise as the stock picker closes.
fn ability_cancel(choices: &[(Uuid, String)]) -> Answer {
    if choices.iter().any(|(id, _)| *id == ABILITY_CANCEL) {
        Answer::Choose(ABILITY_CANCEL)
    } else {
        Answer::Boolean(false)
    }
}

fn find_card<'a>(
    view: &'a GameView,
    prompt: Option<&'a Prompt>,
    hands: &'a [CardZone],
    id: Uuid,
) -> Option<&'a GameCard> {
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
        .chain(prompt.into_iter().flat_map(Prompt::cards))
        .chain(hands.iter().flat_map(|hand| &hand.cards))
        .find(|card| card.id == id)
}

/// "4 card types: Artifact, Creature, Instant, Land" for a graveyard.
fn graveyard_types(cards: &[GameCard]) -> String {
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
fn until_next_second(elapsed: f64) -> std::time::Duration {
    std::time::Duration::from_secs_f64((1.0 - elapsed.max(0.0).fract()).max(0.02))
}

fn clock(seat: &GamePlayer, elapsed: f64) -> Option<(i64, bool)> {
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
fn identity_text(ui: &mut egui::Ui, seat: &GamePlayer, local: bool, elapsed: f64) {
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
            ("Left the game", theme::DANGER)
        } else if seat.priority {
            ("Priority", theme::WARNING)
        } else if seat.active {
            ("Active turn", theme::ACCENT)
        } else if seat.human {
            ("Waiting", theme::MUTED)
        } else {
            ("Computer", theme::MUTED)
        };
        let (state, tone) = match clock(seat, elapsed) {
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
                (
                    format!("{state} · {}:{:02}", seconds / 60, seconds % 60),
                    tone,
                )
            }
            None => (state.to_owned(), tone),
        };
        ui.add(egui::Label::new(RichText::new(state).small().color(tone)).truncate());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Choice;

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
        panel.follow_turns(&mine);
        assert_eq!(panel.waiting_clock(&mine), None, "your own priority");
        let theirs = view(2, 2, "Computer 1", 20);
        panel.recording.record_view(&theirs);
        panel.follow_turns(&theirs);
        assert_eq!(
            panel.waiting_clock(&theirs),
            Some(("Waiting for Computer 1 · 0:00".to_owned(), false))
        );
        assert!(panel.recap.is_none());
        let back = view(3, 1, "You", 17);
        panel.follow_turns(&back);
        assert_eq!(
            panel.shown_recap().map(|recap| recap.lines.clone()),
            Some(vec!["You lost 3 life (17 now)".to_owned()]),
            "your turn starts with what happened"
        );
        // With the recap turned off, the next turn starts without one.
        panel.recap = None;
        panel.turn_recap = false;
        let theirs = view(4, 2, "Computer 1", 17);
        panel.recording.record_view(&theirs);
        panel.follow_turns(&theirs);
        let back = view(5, 1, "You", 14);
        panel.follow_turns(&back);
        assert!(panel.recap.is_none(), "the recap is a setting");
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
}

#[cfg(test)]
mod phase_strip_tests {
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
        let wall = GameCard {
            id: Uuid::from_u128(11),
            name: "Wall of Stone".into(),
            types: "CREATURE".into(),
            rules: "Defender".into(),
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
        let main = view("PRECOMBAT_MAIN", true, Vec::new());
        assert_eq!(to(&main, &stops).as_deref(), Some("To main 2"));
        let main = view("PRECOMBAT_MAIN", true, vec![bears.clone()]);
        assert_eq!(to(&main, &stops).as_deref(), Some("To attack"));
        let main = view("PRECOMBAT_MAIN", true, vec![wall]);
        assert_eq!(to(&main, &stops).as_deref(), Some("To main 2"), "defender");
        let mut sick = bears.clone();
        sick.summoning_sickness = true;
        let main = view("PRECOMBAT_MAIN", true, vec![sick]);
        assert_eq!(
            to(&main, &stops).as_deref(),
            Some("To main 2"),
            "summoning sick"
        );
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
            commander_damage(&view),
            [
                (
                    Uuid::from_u128(2),
                    nil,
                    "Atraxa, Praetors' Voice".to_owned(),
                    13
                ),
                (
                    Uuid::from_u128(3),
                    nil,
                    "Atraxa, Praetors' Voice".to_owned(),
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
        let bob: Vec<i64> = commander_damage(&two)
            .into_iter()
            .filter(|(target, ..)| *target == Uuid::from_u128(2))
            .map(|(.., amount)| amount)
            .collect();
        assert_eq!(bob, [13, 7]);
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
    fn countered_and_ambiguous_spells_send_nothing_astray() {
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
        // Counterspell (60) counters a Shock (50) aimed at Bob.
        let before = GameView {
            stack: vec![
                card(60, "Counterspell", vec![Uuid::from_u128(50)]),
                card(50, "Shock", vec![bob]),
            ],
            players: vec![seat(ann, Vec::new()), seat(bob, Vec::new())],
            ..GameView::default()
        };
        let after = GameView {
            players: vec![
                seat(ann, vec![card(61, "Counterspell", Vec::new())]),
                seat(bob, vec![card(51, "Shock", Vec::new())]),
            ],
            ..GameView::default()
        };
        let found = departures(&before, &after, std::time::Instant::now());
        assert!(
            !found
                .iter()
                .any(|d| matches!(d.kind, DepartureKind::Bolt(target) if target == bob)),
            "the countered Shock doesn't hit Bob"
        );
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
                    DepartureKind::Bolt(target) => format!("bolt to {}", target.as_u128()),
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
                (10, "bolt to 20".to_owned(), 0.0),
                (10, "Graveyard".to_owned(), 0.1),
                (11, "Exile".to_owned(), 0.32),
                (30, "Graveyard".to_owned(), 0.54),
                (20, "Graveyard".to_owned(), 0.0),
            ]
        );
    }

    #[test]
    fn casts_drops_and_strikes_are_found_between_views() {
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
        let combat = GameView {
            combat: vec![
                crate::game::CombatGroup {
                    attackers: vec![named(40, "A"), named(41, "B")],
                    defender_id: Some(Uuid::from_u128(2)),
                    ..Default::default()
                },
                crate::game::CombatGroup {
                    attackers: vec![named(42, "C")],
                    defender_id: Some(Uuid::from_u128(3)),
                    ..Default::default()
                },
            ],
            ..GameView::default()
        };
        assert_eq!(
            attackers_in_order(&combat)
                .iter()
                .map(|(attacker, defender)| (attacker.as_u128(), defender.map(|id| id.as_u128())))
                .collect::<Vec<_>>(),
            [(40, Some(2)), (41, Some(2)), (42, Some(3))]
        );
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
}
