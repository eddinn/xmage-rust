use std::collections::HashSet;
use std::sync::Arc;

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
    },
    Target {
        message: String,
        targets: Vec<Uuid>,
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
    Choice {
        message: String,
        choices: Vec<(String, String)>,
        required: bool,
    },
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
    },
    Other(String),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            (Self::StartingPlayer(targets), Answer::Choose(id))
            | (Self::Target { targets, .. }, Answer::Choose(id)) => targets.contains(id),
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
                | Self::MultiAmount { .. },
                Answer::Boolean(false),
            ) => true,
            (
                Self::Choice {
                    required: false, ..
                },
                Answer::Text(None),
            ) => true,
            (Self::Choice { choices, .. }, Answer::Text(Some(value))) => {
                choices.iter().any(|(key, _)| key == value)
            }
            (Self::Amount { range, .. }, Answer::Integer(amount)) => range.contains(*amount),
            (Self::MultiAmount { range, amounts }, Answer::Text(Some(values))) => {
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

#[derive(Debug)]
pub struct GameView {
    pub player: Option<Uuid>,
    pub turn: i64,
    pub step: String,
    pub active_player: String,
    pub priority_player: String,
    pub hand: Vec<GameCard>,
    pub players: Vec<GamePlayer>,
    pub stack: Vec<GameCard>,
    pub playable: HashSet<Uuid>,
    pub combat: Vec<CombatGroup>,
    pub zones: Vec<CardZone>,
    pub special: bool,
    pub rollback_allowed: bool,
}

#[derive(Debug)]
pub struct GamePlayer {
    pub id: Uuid,
    pub name: String,
    pub life: i64,
    pub library_count: i64,
    pub hand_count: i64,
    pub battlefield: Vec<GameCard>,
    pub graveyard: Vec<GameCard>,
    pub exile: Vec<GameCard>,
    pub command: Vec<GameCard>,
    pub mana: [i64; 6],
    pub clock: i64,
    pub active: bool,
    pub priority: bool,
    pub undo_available: bool,
    pub skip: Option<PlayerAction>,
}

#[derive(Debug, Clone)]
pub struct GameCard {
    pub id: Uuid,
    pub name: String,
    pub set: String,
    pub number: String,
    pub token: bool,
    pub mana: String,
    pub types: String,
    pub rules: String,
    pub tapped: bool,
    pub summoning_sickness: bool,
    pub stats: String,
    pub attached_to: Option<Uuid>,
    pub damage: i64,
    pub counters: Vec<(String, i64)>,
    pub targets: Vec<Uuid>,
}

#[derive(Debug)]
pub struct CardZone {
    pub label: String,
    pub cards: Vec<GameCard>,
}

#[derive(Debug)]
pub struct CombatGroup {
    pub defender: String,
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
                    defender: field_text(group, "defenderName").to_owned(),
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
        })
    }
}

impl GamePlayer {
    fn decode(value: &Value) -> Result<Self> {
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
            life: value.field("life")?.integer()?,
            library_count: value.field("libraryCount")?.integer()?,
            hand_count: value.field("handCount")?.integer()?,
            battlefield: decode_cards(value.field("battlefield")?)?,
            graveyard: decode_cards(value.field("graveyard")?)?,
            exile: decode_cards(value.field("exile")?)?,
            command,
            mana,
            clock: field_number(value, "priorityTimeLeftSecs"),
            active: field_bool(value, "isActive"),
            priority: field_bool(value, "hasPriority"),
            undo_available: field_number(value, "statesSavedSize") > 0,
            skip: PlayerAction::SKIPS
                .into_iter()
                .find(|action| field_bool(value, action.passed_field())),
        })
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
    let name = if card.class_name() == "mage.view.StackAbilityView" {
        let source = card.field("sourceCard").ok();
        let source_name = source
            .filter(|source| !field_bool(source, "faceDown"))
            .map(|source| field_text(source, "displayName"))
            .filter(|name| !name.is_empty());
        source_name.map_or_else(|| name.to_owned(), |source| format!("{source} ability"))
    } else {
        name.to_owned()
    };
    let types = listed("cardTypes", " ");
    let stats = match (
        field_text(card, "power"),
        field_text(card, "toughness"),
        field_text(card, "loyalty"),
        field_text(card, "defense"),
    ) {
        (power, toughness, _, _)
            if !power.is_empty()
                && !toughness.is_empty()
                && (power != "0"
                    || toughness != "0"
                    || types.split_whitespace().any(|kind| kind == "CREATURE")) =>
        {
            format!("{power}/{toughness}")
        }
        (_, _, loyalty, _) if !loyalty.is_empty() => format!("{loyalty} loyalty"),
        (_, _, _, defense) if !defense.is_empty() => format!("{defense} defense"),
        _ => String::new(),
    };
    let counters = card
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
        .unwrap_or_default();
    GameCard {
        id,
        name: plain_text(&name),
        set: visible("expansionSetCode").to_owned(),
        number: visible("cardNumber").to_owned(),
        token: !hidden && (field_bool(card, "isToken") || visible("mageObjectType") == "TOKEN"),
        mana: listed("manaCostLeftStr", " "),
        types,
        rules: plain_text(&listed("rules", "\n")),
        tapped: field_bool(card, "tapped"),
        summoning_sickness: field_bool(card, "summoningSickness"),
        stats,
        attached_to: field_uuid(card, "attachedTo"),
        damage: field_number(card, "damage"),
        counters,
        targets: card
            .field("targets")
            .and_then(uuid_list)
            .unwrap_or_default(),
    }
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
                }
            }
        }
        "GAME_TARGET" => {
            let required = field_bool(value, "flag");
            let cards = decode_cards(value.field("cardsView1")?)?;
            let mut targets = uuid_list(value.field("targets")?)?;
            if targets.is_empty() {
                targets.extend(cards.iter().map(|card| card.id));
            }
            if message.to_ascii_lowercase().contains("starting player") {
                GamePrompt::StartingPlayer(targets)
            } else {
                GamePrompt::Target {
                    message,
                    targets,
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
        "GAME_CHOOSE_CHOICE" => {
            let choice = value.field("choice")?;
            let mut choices = choice
                .field("keyChoices")?
                .map_entries()?
                .map(|(key, label)| Ok((key.text()?.to_owned(), plain_text(label.text()?))))
                .collect::<Result<Vec<_>>>()?;
            if choices.is_empty() {
                for item in choice.field("choices")?.set_items()? {
                    let key = item.text()?;
                    choices.push((key.to_owned(), plain_text(key)));
                }
            }
            GamePrompt::Choice {
                message: plain_text(field_text(choice, "message")),
                choices,
                required: field_bool(choice, "required"),
            }
        }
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
        "GAME_GET_MULTI_AMOUNT" => GamePrompt::MultiAmount {
            range: decode_amount(value)?,
            amounts: value
                .field("messages")?
                .list_items()?
                .map(decode_amount)
                .collect::<Result<_>>()?,
        },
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
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&#39;", "'")
}
