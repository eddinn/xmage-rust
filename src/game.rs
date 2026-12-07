use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::java::Value;
use crate::wire::read_uuid;

#[derive(Debug, Clone, Copy)]
pub struct StartedGame {
    pub table: Uuid,
    pub parent_table: Option<Uuid>,
    pub game: Uuid,
    pub player: Option<Uuid>,
}

#[derive(Debug)]
pub struct GameEvent {
    pub game: Uuid,
    pub message_id: i64,
    pub view: Arc<GameView>,
    pub kind: GameUpdate,
}

#[derive(Debug)]
pub enum GameUpdate {
    Init,
    View,
    Status(String),
    Personal(String),
    Prompt(GamePrompt),
    End(String),
}

#[derive(Debug, Clone)]
pub enum GamePrompt {
    StartingPlayer(Vec<Uuid>),
    Mulligan(String),
    Question {
        message: String,
        yes: String,
        no: String,
        /// The question as XMage remembers it for "always yes" or "always no".
        auto_answer: Option<String>,
    },
    Target {
        message: String,
        targets: Vec<Uuid>,
        /// Targets already picked in a choice of several (`chosenTargets`).
        chosen: Vec<Uuid>,
        cards: Vec<GameCard>,
        required: bool,
    },
    Select {
        message: String,
        combat: Option<Vec<Uuid>>,
        special: Option<String>,
    },
    Mana {
        message: String,
        confirm: bool,
    },
    Ability {
        message: String,
        choices: Vec<(Uuid, String)>,
    },
    Choice(Choice),
    Pile {
        message: String,
        piles: [Vec<GameCard>; 2],
    },
    Amount {
        message: String,
        range: Amount,
    },
    MultiAmount {
        range: Amount,
        amounts: Vec<Amount>,
        /// The stock dialog's title and header, such as the spell dividing damage.
        title: String,
        header: String,
        /// Whether XMage lets you cancel; the stock dialog hides Cancel otherwise.
        can_cancel: bool,
    },
    Other(String),
}

/// A choice from a list, as the stock client's choice dialog shows it.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub message: String,
    pub sub_message: String,
    /// In the server's order, or sorted as it asks.
    pub items: Vec<ChoiceItem>,
    pub required: bool,
    /// XMage turns search off for a few short lists.
    pub search: bool,
    /// A checkbox such as "remember this choice", which sends the answer with a `#` prefix.
    pub special: Option<ChoiceSpecial>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceItem {
    pub key: String,
    pub label: String,
    pub hint: Option<ChoiceHint>,
}

/// What hovering an item shows.
#[derive(Debug, Clone, PartialEq)]
pub enum ChoiceHint {
    Text(String),
    /// A card by name.
    Card(String),
    /// A dungeon by name.
    Dungeon(String),
    /// A card or permanent in the game.
    Object(Uuid),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceSpecial {
    pub text: String,
    pub hint: String,
    /// The box may be ticked with nothing chosen.
    pub can_be_empty: bool,
}

#[derive(Debug, Clone)]
pub enum Answer {
    Choose(Uuid),
    Boolean(bool),
    Integer(i32),
    Text(Option<String>),
    Mana(ManaColor),
}

#[derive(Debug, Clone)]
pub struct Amount {
    pub label: String,
    pub min: i32,
    pub max: i32,
    pub initial: i32,
}

#[derive(Debug, Clone, Copy)]
pub enum ManaColor {
    White,
    Blue,
    Black,
    Red,
    Green,
    Colorless,
}

impl ManaColor {
    pub const ALL: [Self; 6] = [
        Self::White,
        Self::Blue,
        Self::Black,
        Self::Red,
        Self::Green,
        Self::Colorless,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::White => "WHITE",
            Self::Blue => "BLUE",
            Self::Black => "BLACK",
            Self::Red => "RED",
            Self::Green => "GREEN",
            Self::Colorless => "COLORLESS",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::White => "W",
            Self::Blue => "U",
            Self::Black => "B",
            Self::Red => "R",
            Self::Green => "G",
            Self::Colorless => "C",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerAction {
    NextTurn,
    EndStep,
    NextMain,
    OwnTurn,
    StackResolved,
    BeforeOwnTurn,
    CancelSkip,
    HoldPriority,
    ReleasePriority,
    Undo,
    Rollback(i32),
    ApproveRollback,
    DenyRollback,
    Concede,
    ViewDeck(Uuid),
    ViewSideboard(Uuid),
    NextTurnSkipStack,
    /// Ask a player to show you their hand.
    RequestHand(Uuid),
    /// Let the user who asked see your hand; XMage names them by user ID.
    AllowHand(Uuid),
    RevokeHand,
    HandRequests(bool),
    AutoPayment(bool),
    AutoPaymentRestricted(bool),
    FirstManaAbility(bool),
    ResetReplacementChoices,
    ResetTriggerOrder,
    ResetAutoAnswers,
    /// Always put this triggered ability first or last when ordering triggers.
    TriggerFirst(Uuid),
    TriggerLast(Uuid),
}

impl PlayerAction {
    pub const SKIPS: [Self; 6] = [
        Self::NextTurn,
        Self::EndStep,
        Self::NextMain,
        Self::OwnTurn,
        Self::StackResolved,
        Self::BeforeOwnTurn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NextTurn => "PASS_PRIORITY_UNTIL_NEXT_TURN",
            Self::EndStep => "PASS_PRIORITY_UNTIL_TURN_END_STEP",
            Self::NextMain => "PASS_PRIORITY_UNTIL_NEXT_MAIN_PHASE",
            Self::OwnTurn => "PASS_PRIORITY_UNTIL_MY_NEXT_TURN",
            Self::StackResolved => "PASS_PRIORITY_UNTIL_STACK_RESOLVED",
            Self::BeforeOwnTurn => "PASS_PRIORITY_UNTIL_END_STEP_BEFORE_MY_NEXT_TURN",
            Self::CancelSkip => "PASS_PRIORITY_CANCEL_ALL_ACTIONS",
            Self::HoldPriority => "HOLD_PRIORITY",
            Self::ReleasePriority => "UNHOLD_PRIORITY",
            Self::Undo => "UNDO",
            Self::Rollback(_) => "ROLLBACK_TURNS",
            Self::ApproveRollback => "ADD_PERMISSION_TO_ROLLBACK_TURN",
            Self::DenyRollback => "DENY_PERMISSION_TO_ROLLBACK_TURN",
            Self::Concede => "CONCEDE",
            Self::ViewDeck(_) => "VIEW_LIMITED_DECK",
            Self::ViewSideboard(_) => "VIEW_SIDEBOARD",
            Self::NextTurnSkipStack => "PASS_PRIORITY_UNTIL_NEXT_TURN_SKIP_STACK",
            Self::RequestHand(_) => "REQUEST_PERMISSION_TO_SEE_HAND_CARDS",
            Self::AllowHand(_) => "ADD_PERMISSION_TO_SEE_HAND_CARDS",
            Self::RevokeHand => "REVOKE_PERMISSIONS_TO_SEE_HAND_CARDS",
            Self::HandRequests(true) => "PERMISSION_REQUESTS_ALLOWED_ON",
            Self::HandRequests(false) => "PERMISSION_REQUESTS_ALLOWED_OFF",
            Self::AutoPayment(true) => "MANA_AUTO_PAYMENT_ON",
            Self::AutoPayment(false) => "MANA_AUTO_PAYMENT_OFF",
            Self::AutoPaymentRestricted(true) => "MANA_AUTO_PAYMENT_RESTRICTED_ON",
            Self::AutoPaymentRestricted(false) => "MANA_AUTO_PAYMENT_RESTRICTED_OFF",
            Self::FirstManaAbility(true) => "USE_FIRST_MANA_ABILITY_ON",
            Self::FirstManaAbility(false) => "USE_FIRST_MANA_ABILITY_OFF",
            Self::ResetReplacementChoices => "RESET_AUTO_SELECT_REPLACEMENT_EFFECTS",
            Self::ResetTriggerOrder => "TRIGGER_AUTO_ORDER_RESET_ALL",
            Self::ResetAutoAnswers => "REQUEST_AUTO_ANSWER_RESET_ALL",
            Self::TriggerFirst(_) => "TRIGGER_AUTO_ORDER_ABILITY_FIRST",
            Self::TriggerLast(_) => "TRIGGER_AUTO_ORDER_ABILITY_LAST",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NextTurn => "Next turn",
            Self::EndStep => "End step",
            Self::NextMain => "Next main",
            Self::OwnTurn => "Your next turn",
            Self::StackResolved => "Stack resolves",
            Self::BeforeOwnTurn => "End step before your turn",
            Self::CancelSkip => "Cancel auto-pass",
            Self::HoldPriority => "Hold priority",
            Self::ReleasePriority => "Release priority",
            Self::Undo => "Undo",
            Self::Rollback(_) => "Request rollback",
            Self::ApproveRollback => "Accept rollback",
            Self::DenyRollback => "Deny rollback",
            Self::Concede => "Concede game",
            Self::ViewDeck(_) => "View deck",
            Self::ViewSideboard(_) => "View sideboard",
            Self::NextTurnSkipStack => "Next turn, skipping the stack",
            Self::RequestHand(_) => "Ask to see their hand",
            Self::AllowHand(_) => "Show your hand",
            Self::RevokeHand => "Hide your hand from everyone you allowed",
            Self::HandRequests(true) => "Let others ask to see your hand",
            Self::HandRequests(false) => "Stop others asking to see your hand",
            Self::AutoPayment(_) => "Pay with mana from the pool automatically",
            Self::AutoPaymentRestricted(_) => "Keep mana already in the pool for manual use",
            Self::FirstManaAbility(_) => "Use a land's first mana ability when tapping it",
            Self::ResetReplacementChoices => "Forget replacement effect choices",
            Self::ResetTriggerOrder => "Forget trigger order choices",
            Self::ResetAutoAnswers => "Forget yes/no auto-answers",
            Self::TriggerFirst(_) => "Always put this ability first",
            Self::TriggerLast(_) => "Always put this ability last",
        }
    }

    fn passed_field(self) -> &'static str {
        match self {
            Self::NextTurn => "passedTurn",
            Self::EndStep => "passedUntilEndOfTurn",
            Self::NextMain => "passedUntilNextMain",
            Self::OwnTurn => "passedAllTurns",
            Self::StackResolved => "passedUntilStackResolved",
            Self::BeforeOwnTurn => "passedUntilEndStepBeforeMyTurn",
            _ => "",
        }
    }
}

/// Player actions that carry text: a remembered yes/no answer to a question, or a trigger
/// order for every ability with the same rules text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAction {
    AutoAnswer { yes: bool },
    TriggerName { first: bool },
}

impl TextAction {
    pub const ALL: [Self; 4] = [
        Self::AutoAnswer { yes: true },
        Self::AutoAnswer { yes: false },
        Self::TriggerName { first: true },
        Self::TriggerName { first: false },
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::AutoAnswer { yes: true } => "REQUEST_AUTO_ANSWER_TEXT_YES",
            Self::AutoAnswer { yes: false } => "REQUEST_AUTO_ANSWER_TEXT_NO",
            Self::TriggerName { first: true } => "TRIGGER_AUTO_ORDER_NAME_FIRST",
            Self::TriggerName { first: false } => "TRIGGER_AUTO_ORDER_NAME_LAST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamePreferences {
    pub own_turn: [bool; 7],
    pub opponent_turn: [bool; 7],
    pub all_end_steps: bool,
    pub all_main_steps: bool,
    pub stop_attackers: bool,
    pub stop_blockers: bool,
    pub stop_no_blockers: bool,
    pub stop_new_stack: bool,
    pub pass_after_cast: bool,
    pub pass_after_activation: bool,
    pub confirm_mana_loss: bool,
    pub automatic_mana: bool,
    pub restricted_mana: bool,
    pub first_mana_ability: bool,
    pub auto_order_triggers: bool,
    pub remember_replacements: bool,
    /// Whether players and spectators may ask to see your hand, as in the stock client.
    pub allow_hand_requests: bool,
    /// The stock auto-target level: 0 none, 1 most (not effects that hurt you), 2 all.
    pub auto_target_level: u8,
    /// Whether XMage asks for the order of cards put into a graveyard together.
    pub graveyard_order: bool,
    /// Your flag, which XMage shows other players beside your name.
    pub flag: crate::flags::Flag,
    /// Your avatar, which XMage shows the other players on your game seat.
    pub avatar: u16,
}

impl Default for GamePreferences {
    fn default() -> Self {
        let stops = [false, false, true, false, false, true, false];
        Self {
            own_turn: stops,
            opponent_turn: stops,
            all_end_steps: true,
            all_main_steps: true,
            stop_attackers: true,
            stop_blockers: true,
            stop_no_blockers: false,
            stop_new_stack: true,
            pass_after_cast: false,
            pass_after_activation: false,
            confirm_mana_loss: true,
            automatic_mana: true,
            restricted_mana: true,
            first_mana_ability: false,
            auto_order_triggers: true,
            remember_replacements: true,
            allow_hand_requests: true,
            auto_target_level: 1,
            graveyard_order: false,
            flag: crate::flags::Flag::default(),
            avatar: crate::avatars::DEFAULT,
        }
    }
}

impl GamePreferences {
    /// Stops at every step of every turn and whenever something joins the stack, as MTG
    /// Arena's full control does; the other settings stay as they are.
    pub fn full_control(self) -> Self {
        Self {
            own_turn: [true; 7],
            opponent_turn: [true; 7],
            all_end_steps: true,
            all_main_steps: true,
            stop_attackers: true,
            stop_blockers: true,
            stop_no_blockers: true,
            stop_new_stack: true,
            pass_after_cast: false,
            pass_after_activation: false,
            ..self
        }
    }
}

pub const STOPS: [(&str, &str); 7] = [
    ("Upkeep", "upkeep"),
    ("Draw", "draw"),
    ("Main 1", "main1"),
    ("Before combat", "beforeCombat"),
    ("End of combat", "endOfCombat"),
    ("Main 2", "main2"),
    ("End step", "endOfTurn"),
];

impl GamePrompt {
    pub fn accepts(&self, answer: &Answer, view: &GameView, player: Uuid) -> bool {
        match (self, answer) {
            (Self::StartingPlayer(targets), Answer::Choose(id)) => targets.contains(id),
            // A target picked already is picked again to unpick it.
            (
                Self::Target {
                    targets, chosen, ..
                },
                Answer::Choose(id),
            ) => targets.contains(id) || chosen.contains(id),
            (Self::Ability { choices, .. }, Answer::Choose(id)) => {
                choices.iter().any(|(choice, _)| choice == id)
            }
            (Self::Select { combat, .. }, Answer::Choose(id)) => combat.as_ref().map_or_else(
                || view.playable.contains(id),
                |targets| targets.contains(id),
            ),
            (Self::Mana { .. }, Answer::Choose(id)) => view.playable.contains(id),
            (Self::Mana { .. }, Answer::Mana(color)) => view
                .players
                .iter()
                .find(|entry| entry.id == player)
                .is_some_and(|entry| entry.mana[*color as usize] > 0),
            (
                Self::Select {
                    special: Some(_), ..
                },
                Answer::Text(Some(command)),
            ) => command == "special",
            (Self::Mana { .. }, Answer::Text(Some(command))) => {
                view.special && command == "special"
            }
            (Self::Mulligan(_) | Self::Question { .. } | Self::Pile { .. }, Answer::Boolean(_)) => {
                true
            }
            (Self::Mana { confirm: true, .. }, Answer::Boolean(true)) => true,
            (
                Self::Select { .. }
                | Self::Mana { .. }
                | Self::Ability { .. }
                | Self::Target {
                    required: false, ..
                }
                | Self::Amount { .. }
                | Self::MultiAmount {
                    can_cancel: true, ..
                },
                Answer::Boolean(false),
            ) => true,
            (Self::Choice(choice), Answer::Text(None)) => {
                !choice.required
                    || choice
                        .special
                        .as_ref()
                        .is_some_and(|special| special.can_be_empty)
            }
            (Self::Choice(choice), Answer::Text(Some(value))) => {
                let key = match value.strip_prefix('#') {
                    Some(key) if choice.special.is_some() => key,
                    _ => value.as_str(),
                };
                choice.items.iter().any(|item| item.key == key)
            }
            (Self::Amount { range, .. }, Answer::Integer(amount)) => range.contains(*amount),
            (Self::MultiAmount { range, amounts, .. }, Answer::Text(Some(values))) => {
                let values: Vec<_> = values.split_whitespace().collect();
                values.len() == amounts.len()
                    && values
                        .into_iter()
                        .zip(amounts)
                        .try_fold(0i32, |sum, (value, amount)| {
                            let value = value.parse::<i32>().ok()?;
                            amount
                                .contains(value)
                                .then(|| sum.checked_add(value))
                                .flatten()
                        })
                        .is_some_and(|sum| range.contains(sum))
            }
            _ => false,
        }
    }
}

impl Amount {
    fn contains(&self, value: i32) -> bool {
        (self.min..=self.max).contains(&value)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GameView {
    pub player: Option<Uuid>,
    pub turn: i64,
    pub step: String,
    pub active_player: String,
    pub priority_player: String,
    pub hand: Vec<GameCard>,
    pub players: Vec<GamePlayer>,
    /// The stack, newest object first, as XMage lists it (its `SpellStack` is a deque that
    /// pushes at the front).
    pub stack: Vec<GameCard>,
    pub playable: HashSet<Uuid>,
    pub combat: Vec<CombatGroup>,
    pub zones: Vec<CardZone>,
    pub special: bool,
    pub rollback_allowed: bool,
    /// Other players' hands you may see, by player name. XMage sends only each card's
    /// printing; the match screen looks the rest up in the catalogue.
    pub shown_hands: Vec<CardZone>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GamePlayer {
    pub id: Uuid,
    pub name: String,
    pub human: bool,
    pub life: i64,
    pub library_count: i64,
    pub hand_count: i64,
    pub battlefield: Vec<GameCard>,
    pub graveyard: Vec<GameCard>,
    pub exile: Vec<GameCard>,
    pub command: Vec<GameCard>,
    pub sideboard: Vec<GameCard>,
    pub mana: [i64; 6],
    /// Seconds of priority time left, or none when the table has no timer.
    pub clock: i64,
    /// Seconds of the buffer each priority starts with, used before the priority time.
    pub buffer: i64,
    pub active: bool,
    pub priority: bool,
    pub undo_available: bool,
    pub skip: Option<PlayerAction>,
    /// Player counters, such as poison or energy.
    pub counters: Vec<(String, i64)>,
    /// Games won in the match, and the wins needed when the match has more than one game.
    pub wins: i64,
    pub wins_needed: i64,
    pub monarch: bool,
    pub initiative: bool,
    /// Other designations XMage names, such as "City's Blessing".
    pub designations: Vec<String>,
    /// XMage's `hasLeft`: the player is out of the game. XMage sets it for a player who lost as
    /// well as one who conceded or left (rule 800.4a), so it is shown as "out", not "left".
    pub left: bool,
    /// The player's flag code from their user data, as the stock seat shows it.
    pub flag: String,
    /// The player's avatar number from their user data (see `avatars`).
    pub avatar: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GameCard {
    pub id: Uuid,
    pub name: String,
    /// The printed name to find artwork by: the card itself, or an ability's source.
    pub art_name: String,
    pub set: String,
    pub number: String,
    pub token: bool,
    /// XMage's 1-based art variant, used for tokens sent without a collector number.
    pub image_number: usize,
    pub face_down: bool,
    pub mana: String,
    pub types: String,
    /// Supertypes, card types and subtypes, such as "Legendary Creature — Human Soldier".
    pub type_line: String,
    pub rules: String,
    /// A permanent's rules as printed, to tell which abilities it gained.
    pub original_rules: Option<String>,
    /// A permanent's power and toughness as printed ("2/2"), when XMage sends the printed card
    /// and it is the same card; none for another face, a copy or a hidden card.
    pub original_stats: Option<String>,
    pub tapped: bool,
    pub summoning_sickness: bool,
    /// A permanent that came onto the battlefield this turn, as the client saw it (XMage
    /// sends no such mark); set by the match view, not decoded.
    pub entered: bool,
    /// A commander on the battlefield: a permanent named as one of its controller's commanders
    /// in their command zone earlier in the game; set by the match view, not decoded.
    pub commander: bool,
    pub stats: String,
    /// A permanent's controller by name (XMage's `nameController`); empty for a card elsewhere.
    /// XMage lists an aura or equipment with the permanent it is attached to, under that
    /// permanent's controller, so this tells whose it is.
    pub controller: String,
    pub attached_to: Option<Uuid>,
    pub damage: i64,
    pub counters: Vec<(String, i64)>,
    pub targets: Vec<Uuid>,
    /// For an ability on the stack, the object it comes from.
    pub source: Option<Uuid>,
    /// An ability rather than a card, such as a trigger waiting to be ordered.
    pub ability: bool,
    /// An ability's first rule as XMage writes it, with its source's name for {this}. XMage
    /// remembers trigger order by this exact text.
    pub first_rule: String,
    pub paired: Option<Uuid>,
    pub banded: Vec<Uuid>,
    /// A double-faced, modal double-faced, meld or transforming card's other face, as XMage
    /// sends it (`secondCardFace`); the face shown is this card itself.
    pub other_face: Option<Box<GameCard>>,
    /// Whether a transforming permanent shows its back face.
    pub transformed: bool,
}

impl GameCard {
    pub fn is_land(&self) -> bool {
        self.types.split_whitespace().any(|kind| kind == "LAND")
    }

    pub fn is_creature(&self) -> bool {
        self.types.split_whitespace().any(|kind| kind == "CREATURE")
    }

    /// A planeswalker or battle: a permanent players attack besides creatures.
    pub fn is_attackable(&self) -> bool {
        self.types
            .split_whitespace()
            .any(|kind| kind == "PLANESWALKER" || kind == "BATTLE")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CardZone {
    pub label: String,
    pub cards: Vec<GameCard>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CombatGroup {
    /// The attacked player, planeswalker or battle.
    pub defender_id: Option<Uuid>,
    pub attackers: Vec<GameCard>,
    pub blockers: Vec<GameCard>,
    pub blocked: bool,
}

impl GameEvent {
    pub fn decode(method: &str, game: Uuid, message_id: i64, payload: &Value) -> Result<Self> {
        let (view, kind) = match method {
            "GAME_INIT" => (payload, GameUpdate::Init),
            "GAME_UPDATE" => (payload, GameUpdate::View),
            _ => {
                let view = payload.field("gameView")?;
                let mut message = plain_text(field_text(payload, "message"));
                if let Ok(detail) = payload
                    .field("options")
                    .and_then(|options| options.map_value("secondMessage"))
                    .and_then(Value::text)
                    && !detail.is_empty()
                {
                    message.push('\n');
                    message.push_str(&plain_text(detail));
                }
                let kind = match method {
                    "GAME_UPDATE_AND_INFORM" => GameUpdate::Status(message),
                    "GAME_INFORM_PERSONAL" => GameUpdate::Personal(message),
                    "GAME_OVER" => GameUpdate::End(message),
                    _ => GameUpdate::Prompt(decode_prompt(method, payload, message, view)?),
                };
                (view, kind)
            }
        };
        Ok(Self {
            game,
            message_id,
            view: Arc::new(GameView::decode(view)?),
            kind,
        })
    }
}

impl GameView {
    fn decode(value: &Value) -> Result<Self> {
        ensure!(
            value.class_name() == "mage.view.GameView",
            "expected an XMage GameView"
        );
        let player = match value.field("myPlayerId")? {
            Value::Null => None,
            field => Some(read_uuid(field)?),
        };
        let players = value
            .field("players")?
            .list_items()?
            .map(GamePlayer::decode)
            .collect::<Result<_>>()?;
        let playable = match value.field("canPlayObjects")? {
            Value::Null => HashSet::new(),
            objects => objects
                .field("objects")?
                .map_entries()?
                .map(|(id, _)| read_uuid(id))
                .collect::<Result<_>>()?,
        };
        let combat = value
            .field("combat")?
            .list_items()?
            .map(|group| {
                Ok(CombatGroup {
                    defender_id: field_uuid(group, "defenderId"),
                    attackers: decode_cards(group.field("attackers")?)?,
                    blockers: decode_cards(group.field("blockers")?)?,
                    blocked: field_bool(group, "isBlocked"),
                })
            })
            .collect::<Result<_>>()?;
        let mut zones = Vec::new();
        for field in ["exiles", "revealed", "lookedAt", "companion"] {
            for zone in value.field(field)?.list_items()? {
                let cards = if field == "exiles" {
                    zone
                } else {
                    zone.field("cards")?
                };
                zones.push(CardZone {
                    label: plain_text(field_text(zone, "name")),
                    cards: decode_cards(cards)?,
                });
            }
        }
        // A library played with its top card revealed shows that card, as the stock client's
        // "top library card" window does; it may be playable from there.
        for seat in value.field("players")?.list_items()? {
            if let Ok(top) = seat.field("topCard")
                && !matches!(top, Value::Null)
                && let Some(id) = field_uuid(top, "id")
            {
                zones.push(CardZone {
                    label: format!("{}'s top library card", field_text(seat, "name")),
                    cards: vec![decode_card(id, top)],
                });
            }
        }
        Ok(Self {
            player,
            turn: value.field("turn")?.integer()?,
            step: field_text(value, "step").to_owned(),
            active_player: field_text(value, "activePlayerName").to_owned(),
            priority_player: field_text(value, "priorityPlayerName").to_owned(),
            hand: decode_cards(value.field("myHand")?)?,
            players,
            stack: decode_cards(value.field("stack")?)?,
            playable,
            combat,
            zones,
            special: field_bool(value, "special"),
            rollback_allowed: field_bool(value, "rollbackTurnsAllowed"),
            shown_hands: shown_hands(value)?,
        })
    }
}

impl GamePlayer {
    pub(crate) fn decode(value: &Value) -> Result<Self> {
        ensure!(
            value.class_name() == "mage.view.PlayerView",
            "expected an XMage PlayerView"
        );
        let pool = value.field("manaPool")?;
        let mana = ["white", "blue", "black", "red", "green", "colorless"]
            .map(|color| field_number(pool, color));
        let command = value
            .field("commandList")?
            .list_items()?
            .filter_map(|card| field_uuid(card, "id").map(|id| decode_card(id, card)))
            .collect();
        Ok(Self {
            id: read_uuid(value.field("playerId")?)?,
            name: value.field("name")?.text()?.to_owned(),
            flag: value
                .field("userData")
                .ok()
                .map(|data| field_text(data, "flagName").to_owned())
                .unwrap_or_default(),
            avatar: value
                .field("userData")
                .ok()
                .and_then(|data| data.field("avatarId").ok()?.integer().ok())
                .and_then(|id| i32::try_from(id).ok())
                .unwrap_or(i32::from(crate::avatars::DEFAULT)),
            human: field_bool(value, "isHuman"),
            life: value.field("life")?.integer()?,
            library_count: value.field("libraryCount")?.integer()?,
            hand_count: value.field("handCount")?.integer()?,
            battlefield: decode_cards(value.field("battlefield")?)?,
            graveyard: decode_cards(value.field("graveyard")?)?,
            exile: decode_cards(value.field("exile")?)?,
            command,
            // XMage fills a sideboard only for the viewer's own seat and for computer players.
            sideboard: decode_cards(value.field("sideboard")?)?,
            mana,
            // XMage sends the largest int when the table has no timer.
            clock: Some(field_number(value, "priorityTimeLeftSecs"))
                .filter(|seconds| *seconds < i64::from(i32::MAX))
                .unwrap_or(0),
            buffer: field_number(value, "bufferTimeLeft").max(0),
            active: field_bool(value, "isActive"),
            priority: field_bool(value, "hasPriority"),
            undo_available: field_number(value, "statesSavedSize") > 0,
            skip: PlayerAction::SKIPS
                .into_iter()
                .find(|action| field_bool(value, action.passed_field())),
            counters: counter_list(value),
            wins: field_number(value, "wins"),
            wins_needed: field_number(value, "winsNeeded"),
            monarch: field_bool(value, "monarch"),
            initiative: field_bool(value, "initiative"),
            designations: value
                .field("designationNames")
                .and_then(Value::list_items)
                .map(|items| {
                    items
                        .filter_map(|item| item.text().ok())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            left: field_bool(value, "hasLeft"),
        })
    }
}

/// XMage's end-of-game summary (`GameEndView`) for one player.
#[derive(Debug, Clone)]
pub struct GameResult {
    pub game: Uuid,
    pub won: bool,
    pub game_info: String,
    pub match_info: String,
    pub additional_info: String,
    pub wins: i64,
    pub wins_needed: i64,
    pub duration: Option<Duration>,
    pub players: Vec<ResultPlayer>,
}

#[derive(Debug, Clone)]
pub struct ResultPlayer {
    pub name: String,
    pub life: i64,
    pub wins: i64,
    /// Out of the game (XMage's `hasLeft`; see `GamePlayer::left`).
    pub left: bool,
    pub local: bool,
}

impl GameResult {
    pub fn decode(game: Uuid, value: &Value) -> Result<Self> {
        ensure!(
            value.class_name() == "mage.view.GameEndView",
            "expected an XMage GameEndView"
        );
        let players = value
            .field("players")?
            .list_items()?
            .map(|player| {
                ensure!(
                    player.class_name() == "mage.view.PlayerView",
                    "expected an XMage PlayerView"
                );
                Ok(ResultPlayer {
                    name: player.field("name")?.text()?.to_owned(),
                    life: player.field("life")?.integer()?,
                    wins: field_number(player, "wins"),
                    left: field_bool(player, "hasLeft"),
                    local: field_bool(player, "controlled"),
                })
            })
            .collect::<Result<_>>()?;
        let time = |field| value.field(field).and_then(Value::date_millis).ok();
        let duration = match (time("startTime"), time("endTime")) {
            (Some(start), Some(end)) => u64::try_from(end - start).ok().map(Duration::from_millis),
            _ => None,
        };
        let text = |field| plain_text(field_text(value, field)).trim().to_owned();
        Ok(Self {
            game,
            won: field_bool(value, "won"),
            game_info: text("gameInfo"),
            match_info: text("matchInfo"),
            additional_info: text("additionalInfo"),
            wins: field_number(value, "wins"),
            wins_needed: field_number(value, "winsNeeded"),
            duration,
            players,
        })
    }
}

/// A read-only card list, such as a deck or sideboard XMage lets the player inspect.
#[derive(Debug, Clone)]
pub struct CardList {
    pub title: String,
    pub sections: Vec<CardSection>,
    resolved: bool,
}

#[derive(Debug, Clone)]
pub struct CardSection {
    pub label: &'static str,
    pub cards: Vec<ListedCard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedCard {
    pub name: String,
    pub set: String,
    pub number: String,
    pub copies: u32,
}

impl CardList {
    pub fn new(title: String, sections: Vec<CardSection>) -> Self {
        Self {
            title,
            sections,
            resolved: false,
        }
    }

    pub fn sideboard(seat: &GamePlayer, local: bool) -> Self {
        let owner = if local { "Your" } else { seat.name.as_str() };
        let cards = seat
            .sideboard
            .iter()
            .map(|card| (card.name.clone(), card.set.clone(), card.number.clone()));
        Self::new(
            if local {
                format!("{owner} sideboard")
            } else {
                format!("{owner} · sideboard")
            },
            vec![CardSection::new("Sideboard", cards)],
        )
    }

    /// Fills names the server left out from the local catalogue, once, then sorts by name.
    pub fn resolve(&mut self, lookup: impl Fn(&str, &str) -> Option<String>) {
        if self.resolved {
            return;
        }
        self.resolved = true;
        for section in &mut self.sections {
            for card in &mut section.cards {
                if card.name.is_empty() {
                    card.name = lookup(&card.set, &card.number)
                        .unwrap_or_else(|| format!("[{}:{}]", card.set, card.number));
                }
            }
            // Printings missing from the catalogue keep their `[SET:NUMBER]` label and sort last.
            section.cards.sort_by_cached_key(|card| {
                (
                    card.name.starts_with('['),
                    card.name.to_lowercase(),
                    card.set.clone(),
                    card.number.clone(),
                )
            });
        }
    }
}

impl CardSection {
    /// Groups individual cards, given as name, set and collector number, into printing counts.
    pub fn new(
        label: &'static str,
        cards: impl IntoIterator<Item = (String, String, String)>,
    ) -> Self {
        let mut printings: BTreeMap<(String, String), (String, u32)> = BTreeMap::new();
        for (name, set, number) in cards {
            let entry = printings.entry((set, number)).or_insert((name, 0));
            entry.1 += 1;
        }
        Self {
            label,
            cards: printings
                .into_iter()
                .map(|((set, number), (name, copies))| ListedCard {
                    name,
                    set,
                    number,
                    copies,
                })
                .collect(),
        }
    }

    pub fn total(&self) -> u32 {
        self.cards.iter().map(|card| card.copies).sum()
    }
}

fn decode_cards(value: &Value) -> Result<Vec<GameCard>> {
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    value
        .map_entries()?
        .map(|(id, card)| Ok(decode_card(read_uuid(id)?, card)))
        .collect()
}

fn decode_card(id: Uuid, card: &Value) -> GameCard {
    let hidden = field_bool(card, "faceDown");
    let visible = |key| if hidden { "" } else { field_text(card, key) };
    let listed = |key, separator| {
        if hidden {
            String::new()
        } else {
            text_list(card, key, separator)
        }
    };
    let name = match (hidden, visible("displayName"), visible("name")) {
        (true, _, _) => "Face-down card",
        (false, "", "") => "Game object",
        (false, "", name) => name,
        (_, display, _) => display,
    };
    // An ability on the stack, or one waiting to be put there such as a trigger to order,
    // shows its source's picture and name.
    let ability = matches!(
        card.class_name(),
        "mage.view.StackAbilityView" | "mage.view.AbilityView"
    );
    // An ability shows its source's picture, so artwork comes from the visible source card.
    let source = ability
        .then(|| card.field("sourceCard").ok())
        .flatten()
        .filter(|source| !matches!(source, Value::Null));
    let art = source
        .filter(|source| !field_bool(source, "faceDown"))
        .unwrap_or(card);
    let art_name = match (
        hidden,
        field_text(art, "name"),
        field_text(art, "displayName"),
    ) {
        (true, _, _) => "",
        (false, "", display) => display,
        (false, printed, _) => printed,
    };
    let name = if ability {
        let source_name = source
            .filter(|source| !field_bool(source, "faceDown"))
            .map(|source| field_text(source, "displayName"))
            .filter(|name| !name.is_empty());
        source_name.map_or_else(|| name.to_owned(), |source| format!("{source} ability"))
    } else {
        name.to_owned()
    };
    let art_visible = |key| if hidden { "" } else { field_text(art, key) };
    let types = listed("cardTypes", " ");
    let has_type = |wanted: &str| types.split_whitespace().any(|kind| kind == wanted);
    let stats = match (
        field_text(card, "power"),
        field_text(card, "toughness"),
        field_text(card, "loyalty"),
        field_text(card, "defense"),
    ) {
        (power, toughness, _, _)
            if !power.is_empty()
                && !toughness.is_empty()
                && (power != "0" || toughness != "0" || has_type("CREATURE")) =>
        {
            format!("{power}/{toughness}")
        }
        // XMage fills both on any permanent with counters, as 0 where there are none.
        (_, _, loyalty, _) if !loyalty.is_empty() && has_type("PLANESWALKER") => {
            format!("{loyalty} loyalty")
        }
        (_, _, _, defense) if !defense.is_empty() && has_type("BATTLE") => {
            format!("{defense} defense")
        }
        _ => String::new(),
    };
    let counters = counter_list(card);
    let name = plain_text(&name);
    let art_name = plain_text(art_name);
    let this = if art_name.is_empty() {
        &name
    } else {
        &art_name
    };
    let rules = rules_text(&listed("rules", "\n"), this);
    // A permanent carries the card as printed, before effects changed it; it is missing for
    // cards the viewer may not see.
    let original_rules = card
        .field("original")
        .ok()
        .filter(|original| !hidden && !matches!(original, Value::Null))
        // Only the same card compares; a transformed face or a copy has its own rules.
        .filter(|original| field_text(original, "name") == field_text(card, "name"))
        .map(|original| rules_text(&text_list(original, "rules", "\n"), this));
    // Only the same card's printed values compare: a transformed face or a copy has its own.
    let original_stats = card
        .field("original")
        .ok()
        .filter(|original| !hidden && !matches!(original, Value::Null))
        .filter(|original| field_text(original, "name") == field_text(card, "name"))
        .and_then(|original| {
            let (power, toughness) = (
                field_text(original, "power"),
                field_text(original, "toughness"),
            );
            (!power.is_empty() && !toughness.is_empty()).then(|| format!("{power}/{toughness}"))
        });
    GameCard {
        id,
        name,
        art_name,
        set: art_visible("expansionSetCode").to_owned(),
        number: art_visible("cardNumber").to_owned(),
        token: !hidden
            && (field_bool(art, "isToken")
                || matches!(
                    art_visible("mageObjectType"),
                    "TOKEN" | "ABILITY_STACK_FROM_TOKEN"
                )),
        image_number: usize::try_from(field_number(art, "imageNumber")).unwrap_or(0),
        face_down: hidden,
        mana: listed("manaCostLeftStr", " "),
        type_line: if hidden {
            String::new()
        } else {
            type_line(card)
        },
        types,
        rules,
        original_rules,
        original_stats,
        tapped: field_bool(card, "tapped"),
        summoning_sickness: field_bool(card, "summoningSickness"),
        entered: false,
        commander: false,
        stats,
        controller: field_text(card, "nameController").to_owned(),
        attached_to: field_uuid(card, "attachedTo"),
        damage: field_number(card, "damage"),
        counters,
        targets: card
            .field("targets")
            .and_then(uuid_list)
            .unwrap_or_default(),
        source: source.and_then(|source| field_uuid(source, "id")),
        ability,
        // XMage compares this with the ability's rule for its source's name.
        first_rule: if card.class_name() == "mage.view.AbilityView" {
            text_list(card, "rules", "\n")
                .lines()
                .next()
                .unwrap_or_default()
                .replace("{this}", field_text(card, "sourceName"))
        } else {
            String::new()
        },
        paired: field_uuid(card, "pairedCard"),
        banded: card
            .field("bandedCards")
            .and_then(uuid_list)
            .unwrap_or_default(),
        // One level only: the other face's own other face is this card.
        other_face: card
            .field("secondCardFace")
            .ok()
            .filter(|face| !hidden && !ability && !matches!(face, Value::Null))
            .map(|face| {
                let mut face = decode_card(field_uuid(face, "id").unwrap_or(id), face);
                face.other_face = None;
                face.tapped = false;
                Box::new(face)
            }),
        transformed: !hidden && field_bool(card, "transformed"),
    }
}

/// XMage's card hint icons (`HintUtils.HINT_ICON_*`), longest first, with the symbol shown.
const HINT_ICONS: [(&str, &str); 6] = [
    ("ICON_DUNGEON_ROOM_CURRENT", "▶ "),
    ("ICON_DUNGEON_ROOM_NEXT", "⏵ "),
    ("ICON_RESTRICT", "⛔ "),
    ("ICON_REQUIRE", "❗ "),
    ("ICON_GOOD", "✔ "),
    ("ICON_BAD", "✖ "),
];

/// Plain rules text. XMage writes {this} where a card refers to itself, and the stock client
/// shows the card's name there. Card hints start with an icon token (`HintUtils`), which the
/// stock client draws as a picture; here a symbol stands in.
fn rules_text(html: &str, name: &str) -> String {
    let mut text = plain_text(html).replace("{this}", name);
    for (token, symbol) in HINT_ICONS {
        text = text.replace(token, symbol);
    }
    text
}

/// Formats XMage's type enums as a printed type line, such as "Legendary Creature — Elf Druid".
fn type_line(card: &Value) -> String {
    let words = |field| -> Vec<String> {
        card.field(field)
            .and_then(Value::list_items)
            .map(|items| {
                items
                    .filter_map(|item| item.text().ok())
                    .map(title_case)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut line = [words("superTypes"), words("cardTypes")].concat().join(" ");
    let subtypes = words("subTypes");
    if !subtypes.is_empty() {
        line.push_str(" — ");
        line.push_str(&subtypes.join(" "));
    }
    line
}

/// "FIRST_STRIKE" as "First Strike".
pub fn title_case(constant: &str) -> String {
    constant
        .split('_')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(letters.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_prompt(method: &str, value: &Value, message: String, view: &Value) -> Result<GamePrompt> {
    let option = |key| {
        value
            .field("options")
            .and_then(|options| options.map_value(key))
    };
    let option_text = |key| option(key).and_then(Value::text).ok();
    let prompt = match method {
        "GAME_ASK" => {
            let yes = option_text("UI.left.btn.text").unwrap_or("Yes");
            let no = option_text("UI.right.btn.text").unwrap_or("No");
            if yes == "Mulligan" && no == "Keep" {
                GamePrompt::Mulligan(message)
            } else {
                GamePrompt::Question {
                    message,
                    yes: plain_text(yes),
                    no: plain_text(no),
                    auto_answer: option_text("autoAnswerMessage")
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned),
                }
            }
        }
        "GAME_TARGET" => {
            let required = field_bool(value, "flag");
            let cards = decode_cards(value.field("cardsView1")?)?;
            let mut targets = uuid_list(value.field("targets")?)?;
            if targets.is_empty() {
                let possible = option("possibleTargets")
                    .ok()
                    .map(uuid_list)
                    .transpose()?
                    .unwrap_or_default();
                let picking_ability = option_text("queryType") == Some("PICK_ABILITY");
                targets = choosable_cards(possible, &cards, picking_ability);
            }
            if message.to_ascii_lowercase().contains("starting player") {
                GamePrompt::StartingPlayer(targets)
            } else {
                GamePrompt::Target {
                    message,
                    targets,
                    chosen: option("chosenTargets")
                        .ok()
                        .map(uuid_list)
                        .transpose()?
                        .unwrap_or_default(),
                    cards,
                    required,
                }
            }
        }
        "GAME_SELECT" => {
            let combat = option("possibleAttackers")
                .or_else(|_| option("possibleBlockers"))
                .ok()
                .map(uuid_list)
                .transpose()?
                .map(|mut legal| {
                    let field = if message.starts_with("Select attackers") {
                        "attackers"
                    } else {
                        "blockers"
                    };
                    // Selected attackers and blockers remain available to undo.
                    if let Ok(groups) = view.field("combat").and_then(Value::list_items) {
                        for group in groups {
                            if let Ok(cards) = group.field(field).and_then(decode_cards) {
                                legal.extend(cards.iter().map(|card| card.id));
                            }
                        }
                    }
                    legal
                });
            let special = option_text("specialButton")
                .map(plain_text)
                .or_else(|| field_bool(view, "special").then(|| "Special action".into()));
            GamePrompt::Select {
                message,
                combat,
                special,
            }
        }
        "GAME_PLAY_MANA" | "GAME_PLAY_XMANA" => GamePrompt::Mana {
            message,
            confirm: method == "GAME_PLAY_XMANA",
        },
        "GAME_CHOOSE_ABILITY" => GamePrompt::Ability {
            message,
            choices: value
                .field("choices")?
                .map_entries()?
                .map(|(id, label)| Ok((read_uuid(id)?, plain_text(label.text()?))))
                .collect::<Result<_>>()?,
        },
        "GAME_CHOOSE_CHOICE" => GamePrompt::Choice(decode_choice(value.field("choice")?)?),
        "GAME_CHOOSE_PILE" => GamePrompt::Pile {
            message,
            piles: [
                decode_cards(value.field("cardsView1")?)?,
                decode_cards(value.field("cardsView2")?)?,
            ],
        },
        "GAME_GET_AMOUNT" => GamePrompt::Amount {
            message,
            range: decode_amount(value)?,
        },
        "GAME_GET_MULTI_AMOUNT" => {
            let option = |key: &str| {
                value
                    .field("options")
                    .and_then(|options| options.map_value(key))
                    .ok()
            };
            let text = |key: &str| {
                option(key)
                    .and_then(|value| value.text().ok())
                    .map(plain_text)
                    .unwrap_or_default()
            };
            GamePrompt::MultiAmount {
                range: decode_amount(value)?,
                amounts: value
                    .field("messages")?
                    .list_items()?
                    .map(decode_amount)
                    .collect::<Result<_>>()?,
                title: text("title"),
                header: text("header"),
                // A boxed Boolean: its primitive value, read as a number.
                can_cancel: option("canCancel")
                    .and_then(|value| {
                        value
                            .integer()
                            .or_else(|_| value.field("value").and_then(Value::integer))
                            .ok()
                    })
                    .is_some_and(|flag| flag != 0),
            }
        }
        _ => GamePrompt::Other(message),
    };
    Ok(prompt)
}

fn decode_amount(value: &Value) -> Result<Amount> {
    let min = i32::try_from(value.field("min")?.integer()?)?;
    let max = i32::try_from(value.field("max")?.integer()?)?;
    ensure!(min <= max, "invalid XMage amount bounds");
    let initial = value
        .field("defaultValue")
        .and_then(Value::integer)
        .unwrap_or(i64::from(min));
    Ok(Amount {
        label: plain_text(field_text(value, "message")),
        min,
        max,
        initial: initial.clamp(i64::from(min), i64::from(max)) as i32,
    })
}

/// XMage's `ChoiceImpl`: a message and sub-message, the items as plain values or keys with
/// labels, the server's sort order and per-item hints, search, and the special checkbox.
fn decode_choice(choice: &Value) -> Result<Choice> {
    let mut items = choice
        .field("keyChoices")?
        .map_entries()?
        .map(|(key, label)| {
            Ok(ChoiceItem {
                key: key.text()?.to_owned(),
                label: plain_text(label.text()?),
                hint: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if items.is_empty() {
        for item in choice.field("choices")?.set_items()? {
            let key = item.text()?;
            items.push(ChoiceItem {
                key: key.to_owned(),
                label: plain_text(key),
                hint: None,
            });
        }
    }
    // Each item hints at its own value in the choice's hint type, unless the server gives the
    // item a hint of its own.
    let hint = |kind: &str, text: &str| match kind {
        "CARD" => Some(ChoiceHint::Card(text.to_owned())),
        "CARD_DUNGEON" => Some(ChoiceHint::Dungeon(text.to_owned())),
        "GAME_OBJECT" => Uuid::parse_str(text).ok().map(ChoiceHint::Object),
        _ => Some(ChoiceHint::Text(plain_text(text))),
    };
    let kind = choice
        .field("hintType")
        .and_then(Value::text)
        .unwrap_or("TEXT");
    let hints: Vec<(String, (String, String))> = choice
        .field("hintData")
        .and_then(Value::map_entries)
        .map(|entries| {
            entries
                .filter_map(|(key, info)| {
                    let mut parts = info.list_items().ok()?.filter_map(|part| part.text().ok());
                    let kind = parts.next()?.to_owned();
                    let text = parts.next()?.to_owned();
                    Some((key.text().ok()?.to_owned(), (kind, text)))
                })
                .collect()
        })
        .unwrap_or_default();
    for item in &mut items {
        item.hint = match hints.iter().find(|(key, _)| *key == item.key) {
            Some((_, (kind, text))) => hint(kind, text),
            None if kind == "TEXT" => None,
            None => hint(kind, &item.key),
        };
    }
    let order: Vec<(String, i64)> = choice
        .field("sortData")
        .and_then(Value::map_entries)
        .map(|entries| {
            entries
                .filter_map(|(key, value)| {
                    let rank = value
                        .integer()
                        .or_else(|_| value.field("value").and_then(Value::integer))
                        .ok()?;
                    Some((key.text().ok()?.to_owned(), rank))
                })
                .collect()
        })
        .unwrap_or_default();
    if !order.is_empty() {
        let rank = |key: &str| {
            order
                .iter()
                .find(|(sorted, _)| sorted == key)
                .map_or(i64::MAX, |(_, rank)| *rank)
        };
        items.sort_by(|a, b| {
            rank(&a.key)
                .cmp(&rank(&b.key))
                .then_with(|| a.label.cmp(&b.label))
        });
    }
    let special = field_bool(choice, "specialEnabled").then(|| ChoiceSpecial {
        text: plain_text(field_text(choice, "specialText")),
        hint: plain_text(field_text(choice, "specialHint")),
        can_be_empty: field_bool(choice, "specialCanBeEmpty"),
    });
    Ok(Choice {
        message: plain_text(field_text(choice, "message")),
        sub_message: plain_text(field_text(choice, "subMessage")),
        items,
        required: field_bool(choice, "required"),
        search: choice.field("searchEnabled").is_err() || field_bool(choice, "searchEnabled"),
        special,
    })
}

/// The cards of a card window that may be chosen. Choosing among cards (a library search),
/// XMage sends them all and names the ones that may be chosen in the options' possibleTargets,
/// leaving the key out when none qualifies, as the stock ShowCardsDialog reads them: then no
/// card may be chosen and only cancelling is left. Ordering triggers sends the abilities with
/// no targets at all, and every one of them may be chosen.
fn choosable_cards(possible: Vec<Uuid>, cards: &[GameCard], picking_ability: bool) -> Vec<Uuid> {
    let abilities = !cards.is_empty() && cards.iter().all(|card| card.ability);
    if possible.is_empty() && (picking_ability || abilities) {
        cards.iter().map(|card| card.id).collect()
    } else {
        possible
    }
}

fn uuid_list(value: &Value) -> Result<Vec<Uuid>> {
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    if let Ok(items) = value.list_items() {
        return items.map(read_uuid).collect();
    }
    value.set_items()?.map(read_uuid).collect()
}

fn field_text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.field(field).and_then(Value::text).unwrap_or("")
}

fn field_number(value: &Value, field: &str) -> i64 {
    value
        .field(field)
        .and_then(Value::integer)
        .unwrap_or_default()
}

fn field_bool(value: &Value, field: &str) -> bool {
    field_number(value, field) != 0
}

fn field_uuid(value: &Value, field: &str) -> Option<Uuid> {
    value.field(field).and_then(read_uuid).ok()
}

/// Hands shown to a player who was allowed to see them (`opponentHands`) or to a spectator
/// (`watchedHands`), as XMage's `SimpleCardView` printings.
fn shown_hands(view: &Value) -> Result<Vec<CardZone>> {
    let mut hands = Vec::new();
    for field in ["opponentHands", "watchedHands"] {
        let Ok(shown) = view.field(field) else {
            continue;
        };
        if matches!(shown, Value::Null) {
            continue;
        }
        for (name, cards) in shown.map_entries()? {
            let cards = if matches!(cards, Value::Null) {
                Vec::new()
            } else {
                cards
                    .map_entries()?
                    .map(|(id, card)| {
                        Ok(GameCard {
                            id: read_uuid(id)?,
                            set: field_text(card, "expansionSetCode").to_owned(),
                            number: field_text(card, "cardNumber").to_owned(),
                            ..GameCard::default()
                        })
                    })
                    .collect::<Result<_>>()?
            };
            hands.push(CardZone {
                label: name.text()?.to_owned(),
                cards,
            });
        }
    }
    Ok(hands)
}

/// XMage's `CounterView` list on a card or player, as names and counts.
fn counter_list(value: &Value) -> Vec<(String, i64)> {
    value
        .field("counters")
        .and_then(Value::list_items)
        .map(|items| {
            items
                .map(|counter| {
                    (
                        field_text(counter, "name").to_owned(),
                        field_number(counter, "count"),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn text_list(value: &Value, field: &str, separator: &str) -> String {
    value
        .field(field)
        .and_then(Value::list_items)
        .map(|items| {
            items
                .filter_map(|item| item.text().ok())
                .collect::<Vec<_>>()
                .join(separator)
        })
        .unwrap_or_default()
}

pub fn plain_text(html: &str) -> String {
    let normalized = html.replace("<br>", "\n").replace("<br/>", "\n");
    let mut output = String::new();
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    decode_entities(&output)
}

/// A piece of a game log line: plain text, or an object XMage names in it. The server marks
/// those as `<font color=… object_id='…' alternative_name='…'>Name</font>` (`GameLog`), and the
/// stock log turns them into links that show the card on hover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogPiece {
    Text(String),
    Object {
        name: String,
        id: Option<Uuid>,
        /// The name to look up when it differs from the one shown, such as a face's.
        alternative: Option<String>,
    },
}

/// A log line's pieces, in order; text runs are plain text with entities decoded.
pub fn log_pieces(html: &str) -> Vec<LogPiece> {
    let attribute = |tag: &str, name: &str| {
        let start = tag.find(&format!("{name}='"))? + name.len() + 2;
        let end = tag[start..].find('\'')? + start;
        Some(tag[start..end].to_owned())
    };
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = html;
    while let Some(open) = rest.find("<font") {
        let Some(close) = rest[open..].find('>').map(|close| open + close) else {
            break;
        };
        let tag = &rest[open..close];
        let Some(object_id) = attribute(tag, "object_id") else {
            text.push_str(&rest[..close + 1]);
            rest = &rest[close + 1..];
            continue;
        };
        let Some(end) = rest[close..].find("</font>").map(|end| close + end) else {
            break;
        };
        text.push_str(&rest[..open]);
        if !text.is_empty() {
            pieces.push(LogPiece::Text(plain_text(&std::mem::take(&mut text))));
        }
        pieces.push(LogPiece::Object {
            name: plain_text(&rest[close + 1..end]),
            id: Uuid::parse_str(&object_id).ok(),
            alternative: attribute(tag, "alternative_name")
                .map(|name| url_decode(&name))
                .filter(|name| !name.is_empty()),
        });
        rest = &rest[end + "</font>".len()..];
    }
    text.push_str(rest);
    if !text.is_empty() {
        pieces.push(LogPiece::Text(plain_text(&text)));
    }
    pieces.retain(|piece| !matches!(piece, LogPiece::Text(text) if text.is_empty()));
    pieces
}

/// Decodes `%XX` escapes and `+`, as XMage's `CardUtil.urlEncode` writes names.
fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            // Two hex digits, read as bytes: a server's text may put any character after a
            // `%`, and a slice of the text there could split it.
            b'%' if index + 2 < bytes.len()
                && bytes[index + 1].is_ascii_hexdigit()
                && bytes[index + 2].is_ascii_hexdigit() =>
            {
                let hex = |byte: u8| (byte as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(bytes[index + 1]) * 16 + hex(bytes[index + 2]));
                index += 2;
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decodes the HTML entities XMage puts in rules text. XMage sometimes leaves out the closing
/// semicolon, as in `&bull Each player`, so a name ends at the first other character.
fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        output.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let length = tail
            .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '#')
            .unwrap_or(tail.len());
        let name = &tail[..length];
        let decoded = match name {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "bull" => Some('•'),
            "minus" => Some('−'),
            "times" => Some('×'),
            "rarr" => Some('➡'),
            _ => name.strip_prefix('#').and_then(|number| {
                match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse().ok(),
                }
                .and_then(char::from_u32)
            }),
        };
        match decoded {
            Some(ch) => {
                output.push(ch);
                let after = &tail[length..];
                rest = after.strip_prefix(';').unwrap_or(after);
            }
            None => {
                output.push('&');
                rest = tail;
            }
        }
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_windows_mark_only_the_cards_that_may_be_chosen() {
        let card = |n: u128, ability: bool| GameCard {
            id: Uuid::from_u128(n),
            ability,
            ..GameCard::default()
        };
        let library = [card(1, false), card(2, false), card(3, false)];
        // A library search with no qualifying card: nothing may be chosen.
        assert!(choosable_cards(Vec::new(), &library, false).is_empty());
        // Only the cards the server names may be chosen.
        assert_eq!(
            choosable_cards(vec![Uuid::from_u128(2)], &library, false),
            vec![Uuid::from_u128(2)]
        );
        // Ordering triggers: every ability may be chosen.
        let triggers = [card(4, true), card(5, true)];
        assert_eq!(
            choosable_cards(Vec::new(), &triggers, false),
            vec![Uuid::from_u128(4), Uuid::from_u128(5)]
        );
        assert_eq!(choosable_cards(Vec::new(), &library, true).len(), 3);
    }

    #[test]
    fn card_hints_show_symbols_for_their_icons() {
        assert_eq!(
            rules_text(
                "ICON_BADYou control a Mountain or a Forest",
                "Rootbound Crag"
            ),
            "✖ You control a Mountain or a Forest"
        );
        assert_eq!(rules_text("ICON_GOODReady", "x"), "✔ Ready");
    }

    #[test]
    fn log_lines_keep_the_objects_they_name() {
        let line = "<font color='#F0F8FF' object_id='00000000-0000-0000-0000-000000000007' \
                    alternative_name='Delver+of+Secrets'>Insectile Aberration</font> attacks \
                    <font color='#20B2AA'>Computer 1</font> &amp; deals 3";
        assert_eq!(
            log_pieces(line),
            [
                LogPiece::Object {
                    name: "Insectile Aberration".into(),
                    id: Some(Uuid::from_u128(7)),
                    alternative: Some("Delver of Secrets".into()),
                },
                LogPiece::Text(" attacks Computer 1 & deals 3".into()),
            ]
        );
        assert_eq!(
            log_pieces("Turn 2 Computer 1"),
            [LogPiece::Text("Turn 2 Computer 1".into())]
        );
        assert_eq!(url_decode("Fire+%2F%2F+Ice"), "Fire // Ice");
        // A `%` before other characters stays, whatever follows it.
        assert_eq!(url_decode("%aé"), "%aé");
        assert_eq!(url_decode("%é1"), "%é1");
        assert_eq!(url_decode("50%"), "50%");
    }

    #[test]
    fn card_lists_group_printings_and_fill_names_from_the_catalogue() {
        let printing = |name: &str, set: &str, number: &str| {
            (name.to_owned(), set.to_owned(), number.to_owned())
        };
        let mut list = CardList::new(
            "Deck · Rust".into(),
            vec![
                CardSection::new(
                    "Main deck",
                    [
                        printing("", "DOM", "254"),
                        printing("", "M21", "59"),
                        printing("", "DOM", "254"),
                        printing("", "ZZZ", "1"),
                    ],
                ),
                CardSection::new("Sideboard", []),
            ],
        );
        let lookups = std::cell::Cell::new(0);
        let lookup = |set: &str, number: &str| {
            lookups.set(lookups.get() + 1);
            match (set, number) {
                ("DOM", "254") => Some("Island".to_owned()),
                ("M21", "59") => Some("Opt".to_owned()),
                _ => None,
            }
        };
        list.resolve(lookup);
        list.resolve(lookup);
        assert_eq!(lookups.get(), 3, "names resolve once per printing");
        let main = &list.sections[0];
        assert_eq!(main.total(), 4);
        let cards: Vec<_> = main
            .cards
            .iter()
            .map(|card| (card.name.as_str(), card.copies))
            .collect();
        assert_eq!(cards, [("Island", 2), ("Opt", 1), ("[ZZZ:1]", 1)]);
        assert_eq!(list.sections[1].total(), 0);
    }

    #[test]
    fn rules_text_decodes_entities_with_or_without_semicolons() {
        assert_eq!(
            plain_text(
                "Choose any number &mdash;<br>&bull Each player &amp; you<br>&bull; it&#39;s &#x2014; &lt;b&gt; &unknown; R&D"
            ),
            "Choose any number —\n• Each player & you\n• it's — <b> &unknown; R&D"
        );
    }

    #[test]
    fn rules_text_names_the_card_where_xmage_writes_this() {
        assert_eq!(
            rules_text(
                "Whenever {this} deals combat damage &mdash; draw.",
                "Rankle and Torbran"
            ),
            "Whenever Rankle and Torbran deals combat damage — draw."
        );
    }

    fn map(entries: Vec<(&str, Value)>) -> Value {
        let custom = entries
            .into_iter()
            .flat_map(|(key, value)| [Value::Text(key.to_owned()), value])
            .collect();
        Value::test_object(
            "java.util.LinkedHashMap",
            Some("java.util.HashMap"),
            vec![],
            custom,
        )
    }

    fn boxed(number: i64) -> Value {
        Value::test_object(
            "java.lang.Integer",
            None,
            vec![("value", Value::Integer(number))],
            vec![],
        )
    }

    #[test]
    fn loyalty_and_defense_count_only_on_planeswalkers_and_battles() {
        // XMage sends loyalty and defense of 0 on any permanent with counters.
        let permanent = |kind: &str, loyalty: &str, defense: &str| {
            let types = Value::test_object(
                "java.util.ArrayList",
                None,
                vec![("size", Value::Integer(1))],
                vec![Value::Enum(kind.into())],
            );
            let card = Value::test_object(
                "mage.view.PermanentView",
                None,
                vec![
                    ("name", Value::Text("Card".into())),
                    ("cardTypes", types),
                    ("loyalty", Value::Text(loyalty.into())),
                    ("defense", Value::Text(defense.into())),
                ],
                vec![],
            );
            decode_card(Uuid::from_u128(1), &card).stats
        };
        assert_eq!(permanent("ARTIFACT", "0", "0"), "");
        assert_eq!(permanent("PLANESWALKER", "4", "0"), "4 loyalty");
        assert_eq!(permanent("BATTLE", "0", "5"), "5 defense");
    }

    #[test]
    fn double_faced_cards_carry_their_other_face() {
        let face = |name: &str, front: Option<Value>| {
            let mut fields = vec![
                ("name", Value::Text(name.into())),
                ("expansionSetCode", Value::Text("ISD".into())),
                ("cardNumber", Value::Text("51".into())),
                ("transformed", Value::Integer(i64::from(front.is_some()))),
            ];
            if let Some(front) = front {
                fields.push(("secondCardFace", front));
            }
            Value::test_object("mage.view.PermanentView", None, fields, vec![])
        };
        let aberration = decode_card(
            Uuid::from_u128(1),
            &face(
                "Insectile Aberration",
                Some(face("Delver of Secrets", None)),
            ),
        );
        assert!(aberration.transformed);
        let front = aberration.other_face.as_deref().unwrap();
        assert_eq!(
            (
                front.name.as_str(),
                front.set.as_str(),
                front.number.as_str()
            ),
            ("Delver of Secrets", "ISD", "51")
        );
        assert!(front.other_face.is_none());
        assert!(
            decode_card(Uuid::from_u128(2), &face("Grizzly Bears", None))
                .other_face
                .is_none()
        );
    }

    #[test]
    fn multi_amounts_keep_the_title_header_and_cancel_permission() -> Result<()> {
        let amount = |message: &str, min, max| {
            Value::test_object(
                "mage.util.MultiAmountMessage",
                None,
                vec![
                    ("message", Value::Text(message.into())),
                    ("min", Value::Integer(min)),
                    ("max", Value::Integer(max)),
                    ("defaultValue", Value::Integer(min)),
                ],
                vec![],
            )
        };
        let messages = || {
            Value::test_object(
                "java.util.ArrayList",
                None,
                vec![("size", Value::Integer(2))],
                vec![amount("Grizzly Bears", 0, 3), amount("Computer 1", 0, 3)],
            )
        };
        let flag = |on: i64| {
            Value::test_object(
                "java.lang.Boolean",
                None,
                vec![("value", Value::Integer(on))],
                vec![],
            )
        };
        let payload = |cancel: i64| {
            Value::test_object(
                "mage.interfaces.callback.GameClientMessage",
                None,
                vec![
                    ("min", Value::Integer(3)),
                    ("max", Value::Integer(3)),
                    ("messages", messages()),
                    (
                        "options",
                        map(vec![
                            ("title", Value::Text("Fireball".into())),
                            ("header", Value::Text("Divide {3} damage".into())),
                            ("canCancel", flag(cancel)),
                        ]),
                    ),
                ],
                vec![],
            )
        };
        let view = Value::Null;
        let GamePrompt::MultiAmount {
            title,
            header,
            can_cancel,
            amounts,
            ..
        } = decode_prompt("GAME_GET_MULTI_AMOUNT", &payload(0), String::new(), &view)?
        else {
            panic!("a multi-amount prompt");
        };
        assert_eq!(
            (title.as_str(), header.as_str()),
            ("Fireball", "Divide {3} damage")
        );
        assert!(!can_cancel);
        assert_eq!(amounts.len(), 2);
        let prompt = decode_prompt("GAME_GET_MULTI_AMOUNT", &payload(1), String::new(), &view)?;
        assert!(matches!(
            prompt,
            GamePrompt::MultiAmount {
                can_cancel: true,
                ..
            }
        ));
        let player = Uuid::nil();
        let empty = GameView::default();
        assert!(prompt.accepts(&Answer::Boolean(false), &empty, player));
        assert!(prompt.accepts(&Answer::Text(Some("1 2".into())), &empty, player));
        assert!(!prompt.accepts(&Answer::Text(Some("1 1".into())), &empty, player));
        Ok(())
    }

    #[test]
    fn choices_keep_the_server_order_hints_and_special_box() -> Result<()> {
        let hint = Value::test_object(
            "java.util.ArrayList",
            None,
            vec![("size", Value::Integer(2))],
            vec![
                Value::Text("TEXT".into()),
                Value::Text("Beta &amp; more".into()),
            ],
        );
        let choice = Value::test_object(
            "mage.choices.ChoiceImpl",
            None,
            vec![
                ("message", Value::Text("Choose a card name".into())),
                ("subMessage", Value::Text("for Pithing Needle".into())),
                ("required", Value::Integer(1)),
                ("searchEnabled", Value::Integer(0)),
                ("hintType", Value::Enum("CARD".into())),
                ("specialEnabled", Value::Integer(1)),
                ("specialText", Value::Text("Remember".into())),
                ("specialHint", Value::Text("".into())),
                ("specialCanBeEmpty", Value::Integer(0)),
                (
                    "keyChoices",
                    map(vec![
                        ("a", Value::Text("Alpha".into())),
                        ("b", Value::Text("Beta".into())),
                        ("c", Value::Text("Charlie".into())),
                    ]),
                ),
                (
                    "sortData",
                    map(vec![("c", boxed(1)), ("b", boxed(2)), ("a", boxed(2))]),
                ),
                ("hintData", map(vec![("b", hint)])),
            ],
            vec![],
        );
        let choice = decode_choice(&choice)?;
        let keys: Vec<_> = choice.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["c", "a", "b"], "sorted by rank, then by label");
        assert_eq!(choice.items[0].hint, Some(ChoiceHint::Card("c".into())));
        assert_eq!(
            choice.items[2].hint,
            Some(ChoiceHint::Text("Beta & more".into()))
        );
        assert_eq!(choice.sub_message, "for Pithing Needle");
        assert!(!choice.search);
        let special = choice.special.clone().expect("the special box");
        assert_eq!(special.text, "Remember");
        assert!(!special.can_be_empty);

        let prompt = GamePrompt::Choice(choice);
        let view = GameView::default();
        let player = Uuid::nil();
        let accepts = |answer: Answer| prompt.accepts(&answer, &view, player);
        assert!(accepts(Answer::Text(Some("a".into()))));
        assert!(
            accepts(Answer::Text(Some("#a".into()))),
            "remembered answers"
        );
        assert!(!accepts(Answer::Text(Some("z".into()))));
        assert!(
            !accepts(Answer::Text(None)),
            "a required choice can't be left"
        );
        Ok(())
    }

    #[test]
    fn a_chosen_target_can_be_clicked_again_to_unchoose_it() {
        let (target, chosen, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let prompt = GamePrompt::Target {
            message: "Choose two targets".into(),
            targets: vec![target],
            chosen: vec![chosen],
            cards: vec![],
            required: true,
        };
        let view = GameView::default();
        let accepts = |id| prompt.accepts(&Answer::Choose(id), &view, Uuid::nil());
        assert!(accepts(target));
        assert!(accepts(chosen));
        assert!(!accepts(other));
    }

    #[test]
    fn deck_view_actions_use_the_stock_protocol_names() {
        let player = Uuid::from_u64_pair(1, 2);
        assert_eq!(PlayerAction::ViewDeck(player).name(), "VIEW_LIMITED_DECK");
        assert_eq!(PlayerAction::ViewSideboard(player).name(), "VIEW_SIDEBOARD");
    }
}
