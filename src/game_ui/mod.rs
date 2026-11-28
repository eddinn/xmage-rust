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
/// How long a card takes to fly to a graveyard or exile.
const DEPART_SECONDS: f32 = 0.55;
/// Between cards leaving the stack together, so they go one after another, top first.
const DEPART_STAGGER: f32 = 0.22;

/// How long a cast spell rises to the middle of the table, and holds there.
const CAST_RISE_SECONDS: f32 = 0.25;
const CAST_HOLD_SECONDS: f32 = 0.3;
/// How long an attacker's strike lasts, and the gap between one attacker's and the next.
const STRIKE_SECONDS: f64 = 0.3;
const STRIKE_GAP: f64 = 0.35;

mod changes;
mod dialogs;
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
    /// Cards on their way to a graveyard or exile, with where each started once known.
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

    /// Whether the match is decided: a player has the wins it needs, as XMage's end-of-game
    /// summary tells; without one, after an ended game, it is taken as over.
    fn match_over(&self) -> bool {
        self.result.as_ref().is_none_or(|result| {
            result.wins_needed > 0
                && result
                    .players
                    .iter()
                    .any(|player| player.wins >= result.wins_needed)
        })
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
            if let Some((notice, error)) = &self.replay_notice {
                ui.colored_label(if *error { theme::DANGER } else { theme::MUTED }, notice);
            }
        });
        self.rewind = if back { None } else { Some(chosen) };
    }
}
