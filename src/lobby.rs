use std::io::Write;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use uuid::Uuid;

use crate::deck::Deck;
use crate::game::plain_text;
use crate::java::{Object, Value};
use crate::tournament::{TournamentMode, TournamentOptions, validate_cube_deck};
use crate::wire::read_uuid;

#[derive(Clone)]
pub struct LobbySnapshot {
    pub tables: Vec<Table>,
    pub game_modes: Vec<Mode>,
    pub tournament_modes: Vec<TournamentMode>,
    pub cubes: Vec<String>,
    pub deck_formats: Vec<String>,
    pub computer_kinds: Vec<ComputerKind>,
    pub draft_bot_available: bool,
    /// Whether the server runs in test mode (`-Dxmage.testMode=true`), where the stock client
    /// shows its cheat button.
    pub test_mode: bool,
}

#[derive(Clone)]
pub struct Table {
    pub id: Uuid,
    pub tournament: bool,
    pub limited: bool,
    pub passworded: bool,
    pub spectators: bool,
    pub controller: String,
    pub name: String,
    pub state: String,
    pub occupied_seats: u32,
    pub total_seats: u32,
    pub game_mode: String,
    pub deck_format: String,
    pub rated: bool,
    /// BEGINNER, CASUAL or SERIOUS, as XMage names the skill levels.
    pub skill: String,
    /// The most a player may have quit, such as "30%", or empty for no limit.
    pub quit_ratio: String,
    pub minimum_rating: String,
}

#[derive(Clone)]
pub struct Mode {
    pub name: String,
    pub min_seats: u32,
    pub max_seats: u32,
    pub use_attack: bool,
    pub use_range: bool,
}

pub struct WaitingTable {
    pub table: Table,
    pub players: Vec<Option<String>>,
    /// Each seat's flag code, beside `players`.
    pub flags: Vec<String>,
}

pub struct RoomRoster {
    pub players: Vec<RoomPlayer>,
    pub active_games: i64,
}

pub struct RoomPlayer {
    pub name: String,
    pub flag: String,
    pub activity: String,
    pub match_history: String,
    pub tournament_history: String,
    pub constructed_rating: i64,
    pub limited_rating: i64,
}

pub struct FinishedMatch {
    pub name: String,
    pub mode: String,
    pub format: String,
    pub players: String,
    pub result: String,
    pub rated: bool,
}

impl RoomRoster {
    pub fn decode(value: &Value) -> Result<Self> {
        let Some(room) = value.list_items()?.next() else {
            return Ok(Self {
                players: Vec::new(),
                active_games: 0,
            });
        };
        let players = room
            .field("usersView")?
            .list_items()?
            .map(|value| {
                Ok(RoomPlayer {
                    name: value.field("userName")?.text()?.to_owned(),
                    flag: display_field(value, "flagName").unwrap_or_default(),
                    activity: display_field(value, "infoGames")?,
                    match_history: display_field(value, "matchHistory")?,
                    tournament_history: display_field(value, "tourneyHistory")?,
                    constructed_rating: value.field("constructedRating")?.integer()?,
                    limited_rating: value.field("limitedRating")?.integer()?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            players,
            active_games: room.field("numberActiveGames")?.integer()?,
        })
    }
}

impl FinishedMatch {
    pub fn decode(value: &Value) -> Result<Vec<Self>> {
        value
            .list_items()?
            .map(|value| {
                Ok(Self {
                    name: display_field(value, "matchName")?,
                    mode: display_field(value, "gameType")?,
                    format: display_field(value, "deckType")?,
                    players: display_field(value, "players")?,
                    result: display_field(value, "result")?,
                    rated: value.field("rated")?.integer()? != 0,
                })
            })
            .collect()
    }
}

fn display_field(value: &Value, name: &str) -> Result<String> {
    let field = value.field(name)?;
    match field {
        Value::Null => Ok(String::new()),
        _ => Ok(plain_text(field.text()?)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Attack {
    Multiple,
    Left,
    Right,
}

impl Attack {
    pub const ALL: [Self; 3] = [Self::Multiple, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Multiple => "Any opponent",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::Multiple => "MULTIPLE",
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Range {
    All,
    One,
    Two,
}

impl Range {
    pub const ALL: [Self; 3] = [Self::All, Self::One, Self::Two];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All seats",
            Self::One => "One seat",
            Self::Two => "Two seats",
        }
    }

    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::One => "ONE",
            Self::Two => "TWO",
        }
    }
}

#[derive(Clone)]
pub struct MatchOptions {
    pub name: String,
    pub game_mode: String,
    pub deck_format: String,
    pub seats: u32,
    pub password: String,
    pub attack: Attack,
    pub range: Range,
    pub wins: i32,
    pub spectators: bool,
    pub rollbacks: bool,
    pub rules: MatchRules,
    pub computers: Vec<ComputerSeat>,
}

#[derive(Clone)]
pub struct MatchRules {
    pub clock_minutes: i32,
    pub buffer_seconds: i32,
    pub skill: &'static str,
    pub mulligan: &'static str,
    pub free_mulligans: i32,
    pub start_life: Option<i32>,
    pub start_hand: Option<i32>,
    pub planechase: bool,
    pub rated: bool,
    pub maximum_quit_ratio: i32,
    pub minimum_rating: i32,
    pub commander_power: i32,
    /// The stock "Emblem Cards (Experimental)": saved decks, by name, whose main cards XMage
    /// gives every player, and the starting player, as emblems; empty for none.
    pub emblem_decks: [String; 2],
    /// Those decks' cards, read when the match is created.
    pub emblem_cards: [Vec<crate::deck::Entry>; 2],
    /// The players you ignore on the server, whom XMage keeps off your table, as the stock
    /// client sends them; filled when the match is created.
    pub banned: Vec<String>,
}

impl Default for MatchRules {
    fn default() -> Self {
        Self {
            clock_minutes: 25,
            buffer_seconds: 0,
            skill: "Casual",
            mulligan: "Game default",
            free_mulligans: 0,
            start_life: None,
            start_hand: None,
            planechase: false,
            rated: false,
            maximum_quit_ratio: 100,
            minimum_rating: 0,
            commander_power: 0,
            emblem_decks: Default::default(),
            emblem_cards: Default::default(),
            banned: Vec::new(),
        }
    }
}

pub const CLOCK_MINUTES: [(i32, &str); 15] = [
    (0, "NONE"),
    (5, "MIN___5"),
    (10, "MIN__10"),
    (15, "MIN__15"),
    (20, "MIN__20"),
    (25, "MIN__25"),
    (30, "MIN__30"),
    (35, "MIN__35"),
    (40, "MIN__40"),
    (45, "MIN__45"),
    (50, "MIN__50"),
    (55, "MIN__55"),
    (60, "MIN__60"),
    (90, "MIN__90"),
    (120, "MIN_120"),
];
pub const CLOCK_BUFFER: [(i32, &str); 10] = [
    (0, "NONE"),
    (1, "SEC__01"),
    (2, "SEC__02"),
    (3, "SEC__03"),
    (5, "SEC__05"),
    (10, "SEC__10"),
    (15, "SEC__15"),
    (20, "SEC__20"),
    (25, "SEC__25"),
    (30, "SEC__30"),
];
/// The last match form, saved so the next one starts from it. The password isn't kept.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MatchDraft {
    pub name: String,
    pub game_mode: String,
    pub deck_format: String,
    pub seats: u32,
    pub attack: String,
    pub range: String,
    pub wins: i32,
    pub spectators: bool,
    pub rollbacks: bool,
    pub clock_minutes: i32,
    pub buffer_seconds: i32,
    pub skill: String,
    pub mulligan: String,
    pub free_mulligans: i32,
    pub start_life: Option<i32>,
    pub start_hand: Option<i32>,
    pub planechase: bool,
    pub rated: bool,
    pub maximum_quit_ratio: i32,
    pub minimum_rating: i32,
    pub commander_power: i32,
    /// The saved decks giving emblems to every player and to the starting player.
    pub emblem_decks: [String; 2],
    /// Computer seats as their kind, skill and the saved deck's name.
    pub computers: Vec<(String, i32, String)>,
}

impl MatchDraft {
    pub fn new(options: &MatchOptions, computers: Vec<(String, i32, String)>) -> Self {
        let rules = &options.rules;
        Self {
            name: options.name.clone(),
            game_mode: options.game_mode.clone(),
            deck_format: options.deck_format.clone(),
            seats: options.seats,
            attack: options.attack.protocol_name().to_owned(),
            range: options.range.protocol_name().to_owned(),
            wins: options.wins,
            spectators: options.spectators,
            rollbacks: options.rollbacks,
            clock_minutes: rules.clock_minutes,
            buffer_seconds: rules.buffer_seconds,
            skill: rules.skill.to_owned(),
            mulligan: rules.mulligan.to_owned(),
            free_mulligans: rules.free_mulligans,
            start_life: rules.start_life,
            start_hand: rules.start_hand,
            planechase: rules.planechase,
            rated: rules.rated,
            maximum_quit_ratio: rules.maximum_quit_ratio,
            minimum_rating: rules.minimum_rating,
            commander_power: rules.commander_power,
            emblem_decks: rules.emblem_decks.clone(),
            computers,
        }
    }

    /// The saved form as options, if the server still offers its mode and format.
    pub fn options(&self, snapshot: &LobbySnapshot) -> Option<MatchOptions> {
        let mode = snapshot
            .game_modes
            .iter()
            .find(|mode| mode.name == self.game_mode)?;
        snapshot
            .deck_formats
            .contains(&self.deck_format)
            .then_some(())?;
        let label = |table: &[(&'static str, &'static str)], saved: &str, default: &'static str| {
            table
                .iter()
                .find(|(label, _)| *label == saved)
                .map_or(default, |(label, _)| *label)
        };
        let defaults = MatchRules::default();
        Some(MatchOptions {
            name: self.name.clone(),
            game_mode: self.game_mode.clone(),
            deck_format: self.deck_format.clone(),
            seats: self.seats.clamp(mode.min_seats, mode.max_seats),
            password: String::new(),
            attack: Attack::ALL
                .into_iter()
                .find(|attack| attack.protocol_name() == self.attack)
                .unwrap_or(Attack::Multiple),
            range: Range::ALL
                .into_iter()
                .find(|range| range.protocol_name() == self.range)
                .unwrap_or(Range::All),
            wins: self.wins.max(1),
            spectators: self.spectators,
            rollbacks: self.rollbacks,
            rules: MatchRules {
                clock_minutes: self.clock_minutes,
                buffer_seconds: self.buffer_seconds,
                skill: label(&SKILL_LEVELS, &self.skill, defaults.skill),
                mulligan: label(&MULLIGANS, &self.mulligan, defaults.mulligan),
                free_mulligans: self.free_mulligans,
                start_life: self.start_life,
                start_hand: self.start_hand,
                planechase: self.planechase,
                rated: self.rated,
                maximum_quit_ratio: self.maximum_quit_ratio,
                minimum_rating: self.minimum_rating,
                commander_power: self.commander_power,
                emblem_decks: self.emblem_decks.clone(),
                ..MatchRules::default()
            },
            computers: Vec::new(),
        })
    }
}

pub const SKILL_LEVELS: [(&str, &str); 3] = [
    ("Beginner", "BEGINNER"),
    ("Casual", "CASUAL"),
    ("Serious", "SERIOUS"),
];
pub const MULLIGANS: [(&str, &str); 6] = [
    ("Game default", "GAME_DEFAULT"),
    ("Vancouver", "VANCOUVER"),
    ("Paris", "PARIS"),
    ("London", "LONDON"),
    ("Smoothed London", "SMOOTHED_LONDON"),
    ("Canadian Highlander", "CANADIAN_HIGHLANDER"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ComputerKind {
    Mad,
    MonteCarlo,
    DraftBot,
}

impl ComputerKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mad => "Computer - mad",
            Self::MonteCarlo => "Computer - monte carlo",
            Self::DraftBot => "Draft bot",
        }
    }

    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::Mad => "COMPUTER_MAD",
            Self::MonteCarlo => "COMPUTER_MONTE_CARLO",
            Self::DraftBot => "COMPUTER_DRAFT_BOT",
        }
    }
}

#[derive(Clone)]
pub struct ComputerSeat {
    pub kind: ComputerKind,
    pub skill: i32,
    pub deck: Deck,
}

impl LobbySnapshot {
    pub fn decode(state: &Value, tables: &Value) -> Result<Self> {
        let mut snapshot = Self::capabilities(state)?;
        snapshot.update_tables(tables)?;
        Ok(snapshot)
    }

    fn capabilities(state: &Value) -> Result<Self> {
        let game_modes = Mode::decode_list(state.field("gameTypes")?, "mage.view.GameTypeView")
            .context("reading advertised game modes")?;
        let tournament_modes = state
            .field("tournamentTypes")?
            .list_items()?
            .map(TournamentMode::decode)
            .collect::<Result<_>>()
            .context("reading advertised tournament modes")?;
        let cubes = state
            .field("draftCubes")?
            .items()?
            .iter()
            .map(|cube| cube.text().map(str::to_owned))
            .collect::<Result<_>>()?;
        let deck_formats = state
            .field("deckTypes")?
            .items()?
            .iter()
            .map(|item| item.text().map(str::to_owned))
            .collect::<Result<_>>()?;
        let player_types = state.field("playerTypes")?.items()?;
        let computer_kinds = [ComputerKind::Mad, ComputerKind::MonteCarlo]
            .into_iter()
            .filter(|kind| {
                player_types
                    .iter()
                    .any(|player| player.text().ok() == Some(kind.protocol_name()))
            })
            .collect();
        let draft_bot_available = player_types
            .iter()
            .any(|player| player.text().ok() == Some(ComputerKind::DraftBot.protocol_name()));
        Ok(Self {
            tables: Vec::new(),
            game_modes,
            tournament_modes,
            cubes,
            deck_formats,
            computer_kinds,
            draft_bot_available,
            test_mode: state
                .field("testMode")
                .and_then(Value::integer)
                .is_ok_and(|on| on != 0),
        })
    }

    pub fn update_tables(&mut self, tables: &Value) -> Result<()> {
        self.tables = tables
            .list_items()
            .context("reading the lobby table list")?
            .map(Table::decode)
            .collect::<Result<_>>()?;
        Ok(())
    }

    pub fn validate_match(&self, options: &MatchOptions) -> Result<()> {
        ensure!(!options.name.trim().is_empty(), "enter a table name");
        let mode = self
            .game_modes
            .iter()
            .find(|mode| mode.name == options.game_mode)
            .context("choose a game mode the server advertises")?;
        ensure!(
            (mode.min_seats..=mode.max_seats).contains(&options.seats),
            "{} allows {} to {} seats",
            mode.name,
            mode.min_seats,
            mode.max_seats
        );
        ensure!(
            self.deck_formats.contains(&options.deck_format),
            "choose a deck format the server advertises"
        );
        ensure!(
            (1..=5).contains(&options.wins),
            "choose between one and five required wins"
        );
        ensure!(
            options.computers.len() < options.seats as usize,
            "reserve a seat for the host"
        );
        ensure!(
            options
                .computers
                .iter()
                .all(|seat| self.computer_kinds.contains(&seat.kind)
                    && (1..=10).contains(&seat.skill)),
            "choose a supported computer player and skill"
        );
        let rules = &options.rules;
        ensure!(
            CLOCK_MINUTES
                .iter()
                .any(|(value, _)| *value == rules.clock_minutes)
                && CLOCK_BUFFER
                    .iter()
                    .any(|(value, _)| *value == rules.buffer_seconds)
                && SKILL_LEVELS.iter().any(|(label, _)| *label == rules.skill)
                && MULLIGANS.iter().any(|(label, _)| *label == rules.mulligan),
            "choose an XMage clock, skill level, and mulligan rule"
        );
        Ok(())
    }

    pub fn tournament_computer_kinds(
        &self,
        mode: &TournamentMode,
    ) -> impl Iterator<Item = ComputerKind> + '_ {
        self.computer_kinds
            .iter()
            .copied()
            .chain((mode.draft && self.draft_bot_available).then_some(ComputerKind::DraftBot))
    }

    pub fn validate_tournament(
        &self,
        options: &TournamentOptions,
        deck: Option<&Deck>,
    ) -> Result<()> {
        let mode = self
            .tournament_modes
            .iter()
            .find(|mode| mode.name == options.mode.name)
            .context("choose a tournament type the server advertises")?;
        ensure!(!options.name.trim().is_empty(), "enter a tournament name");
        ensure!(
            mode.pool.is_none() || !options.pool.is_empty(),
            "choose at least one set for the pool"
        );
        ensure!(
            (mode.min_seats..=mode.max_seats).contains(&options.seats),
            "{} allows {} to {} seats",
            mode.name,
            mode.min_seats,
            mode.max_seats
        );
        ensure!(
            options.computers.len() < options.seats as usize,
            "leave at least one seat for the host"
        );
        for seat in &options.computers {
            ensure!(
                self.tournament_computer_kinds(mode)
                    .any(|kind| kind == seat.kind)
                    && (1..=10).contains(&seat.skill),
                "choose an available computer type and a skill of 1 to 10"
            );
        }
        if !mode.elimination {
            ensure!(
                (2..=10).contains(&options.rounds),
                "choose two to ten Swiss rounds"
            );
        }
        if mode.limited {
            ensure!(
                (6..=30).contains(&options.construction_minutes),
                "choose six to thirty minutes for building decks"
            );
            if mode.cube {
                ensure!(
                    self.cubes.contains(&options.cube),
                    "choose a cube the server advertises"
                );
                if options.imports_cube() {
                    validate_cube_deck(
                        options
                            .cube_deck
                            .as_ref()
                            .context("load a cube deck file")?,
                    )?;
                }
            } else if mode.jumpstart {
                ensure!(
                    !mode.imports_jumpstart() || options.jumpstart_packs.is_some(),
                    "load a custom Jumpstart pack list"
                );
            } else if mode.pool.is_some() {
                ensure!(
                    !options.packs.is_empty()
                        && options
                            .packs
                            .iter()
                            .all(|pack| (1..=12).contains(&pack.len())
                                && pack.bytes().all(|byte| byte.is_ascii_alphanumeric())),
                    "choose at least one set for the pool"
                );
            } else {
                ensure!(
                    options.packs.len() == mode.boosters
                        && options
                            .packs
                            .iter()
                            .all(|pack| (1..=12).contains(&pack.len())
                                && pack.bytes().all(|byte| byte.is_ascii_alphanumeric())),
                    "enter {} XMage booster set codes",
                    mode.boosters
                );
            }
        } else {
            ensure!(deck.is_some(), "choose a saved deck for constructed");
            ensure!(
                self.game_modes
                    .iter()
                    .any(|game| game.name == options.match_rules.game_mode
                        && (game.min_seats..=game.max_seats).contains(&2)),
                "choose a two-player game mode the server advertises"
            );
            ensure!(
                self.deck_formats.contains(&options.match_rules.deck_format),
                "choose an advertised deck format"
            );
        }
        ensure!(
            (1..=5).contains(&options.match_rules.wins),
            "choose one to five wins per pairing"
        );
        Ok(())
    }

    pub fn write(&self, mut output: impl Write) -> Result<()> {
        writeln!(output, "Live lobby tables ({})", self.tables.len())?;
        if self.tables.is_empty() {
            writeln!(output, "No tables in the main lobby.")?;
        } else {
            writeln!(output, "Seats | Status | Table | Game mode | Deck format")?;
            for table in &self.tables {
                let name = table.name.trim();
                let name = if name.is_empty() { "(unnamed)" } else { name };
                writeln!(
                    output,
                    "{}/{} | {} | {} | {} | {}",
                    table.occupied_seats,
                    table.total_seats,
                    table.state.escape_debug(),
                    name.escape_debug(),
                    table.game_mode.escape_debug(),
                    table.deck_format.escape_debug(),
                )?;
            }
        }

        Mode::write_list(&mut output, "Game modes", &self.game_modes)?;
        writeln!(
            output,
            "\nTournament modes ({})",
            self.tournament_modes.len()
        )?;
        for mode in &self.tournament_modes {
            writeln!(
                output,
                "- {} | seats {}–{}",
                mode.name.escape_debug(),
                mode.min_seats,
                mode.max_seats
            )?;
        }
        writeln!(output, "\nDeck formats ({})", self.deck_formats.len())?;
        for format in &self.deck_formats {
            writeln!(output, "- {}", format.escape_debug())?;
        }
        output.flush().context("writing the lobby snapshot")
    }
}

impl Table {
    pub fn can_join(&self) -> bool {
        self.state == "WAITING" && self.occupied_seats < self.total_seats
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self.state.as_str(), "WAITING" | "READY TO START")
    }

    pub fn can_watch(&self) -> bool {
        self.spectators
            && if self.tournament {
                matches!(
                    self.state.as_str(),
                    "DRAFTING" | "CONSTRUCTING" | "DUELING" | "SIDEBOARDING"
                )
            } else {
                self.state == "DUELING"
            }
    }

    pub fn status_label(&self) -> &str {
        match self.state.as_str() {
            "WAITING" => "Waiting for players",
            "READY TO START" => "Ready to start",
            "STARTING" => "Starting",
            "DUELING" => "In game",
            "DRAFTING" => "Drafting",
            "CONSTRUCTING" => "Building decks",
            "SIDEBOARDING" => "Sideboarding",
            "FINISHED" => "Finished",
            other => other,
        }
    }

    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            "Unnamed table"
        } else {
            &self.name
        }
    }

    pub fn decode(value: &Value) -> Result<Self> {
        ensure!(
            value.class_name() == "mage.view.TableView",
            "expected an XMage TableView"
        );
        let name = value.field("tableName")?.text()?.to_owned();
        let (occupied, total) = value
            .field("seatsInfo")?
            .text()?
            .split_once('/')
            .context("expected occupied/total seats in XMage TableView")?;
        Ok(Self {
            id: read_uuid(value.field("tableId")?)?,
            tournament: value.field("isTournament")?.integer()? != 0,
            limited: value.field("limited")?.integer()? != 0,
            passworded: value.field("passworded")?.integer()? != 0,
            spectators: value.field("spectatorsAllowed")?.integer()? != 0,
            controller: value.field("controllerName")?.text()?.to_owned(),
            name,
            state: value.field("tableState")?.text()?.replace('_', " "),
            occupied_seats: occupied.parse().context("invalid occupied seat count")?,
            total_seats: total.parse().context("invalid total seat count")?,
            game_mode: value.field("gameType")?.text()?.to_owned(),
            deck_format: value.field("deckType")?.text()?.to_owned(),
            rated: value
                .field("rated")
                .and_then(Value::integer)
                .is_ok_and(|flag| flag != 0),
            skill: value
                .field("skillLevel")
                .and_then(Value::text)
                .unwrap_or_default()
                .to_owned(),
            quit_ratio: value
                .field("quitRatio")
                .and_then(Value::text)
                .unwrap_or_default()
                .to_owned(),
            minimum_rating: value
                .field("minimumRating")
                .and_then(Value::text)
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

/// The stock lobby's table filters: groups of toggles, where a table shows when it matches a
/// toggle that is on in every group. The toggles turned off are kept, so a new client starts
/// with everything on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableFilter {
    pub off: std::collections::BTreeSet<String>,
}

/// One toggle: its key, its label, and which tables it covers.
pub struct FilterToggle {
    pub key: &'static str,
    pub label: &'static str,
    pub matches: fn(&Table) -> bool,
}

fn format_is(table: &Table, prefixes: &[&str]) -> bool {
    prefixes
        .iter()
        .any(|prefix| table.deck_format.starts_with(prefix))
}

const COMMANDER: [&str; 9] = [
    "Commander",
    "Duel Commander",
    "Centurion Commander",
    "Penny Dreadful Commander",
    "Freeform Commander",
    "Freeform Unlimited Commander",
    "MTGO 1v1 Commander",
    "Duel Brawl",
    "Brawl",
];

fn known_format(table: &Table) -> bool {
    format_is(
        table,
        &[
            "Constructed - Standard",
            "Constructed - Modern",
            "Constructed - Pioneer",
            "Constructed - Legacy",
            "Constructed - Vintage",
            "Constructed - Premodern",
            "Tiny",
            "Oathbreaker",
            "Limited",
        ],
    ) || format_is(table, &COMMANDER)
        || (table.deck_format.starts_with("Constructed") && table.deck_format.contains("Block"))
}

/// The groups in the stock lobby's order.
pub const TABLE_FILTERS: [(&str, &[FilterToggle]); 6] = [
    (
        "State",
        &[
            FilterToggle {
                key: "waiting",
                label: "Waiting",
                matches: |table| table.state.eq_ignore_ascii_case("waiting"),
            },
            FilterToggle {
                key: "active",
                label: "Playing",
                matches: |table| !table.state.eq_ignore_ascii_case("waiting"),
            },
        ],
    ),
    (
        "Type",
        &[
            FilterToggle {
                key: "matches",
                label: "Matches",
                matches: |table| !table.tournament,
            },
            FilterToggle {
                key: "constructed-tourney",
                label: "Constructed tourney",
                matches: |table| table.tournament && !table.limited,
            },
            FilterToggle {
                key: "limited-tourney",
                label: "Limited tourney",
                matches: |table| table.tournament && table.limited,
            },
        ],
    ),
    (
        "Format",
        &[
            FilterToggle {
                key: "standard",
                label: "Standard",
                matches: |table| format_is(table, &["Constructed - Standard"]),
            },
            FilterToggle {
                key: "pioneer",
                label: "Pioneer",
                matches: |table| format_is(table, &["Constructed - Pioneer"]),
            },
            FilterToggle {
                key: "modern",
                label: "Modern",
                matches: |table| format_is(table, &["Constructed - Modern"]),
            },
            FilterToggle {
                key: "legacy",
                label: "Legacy",
                matches: |table| format_is(table, &["Constructed - Legacy"]),
            },
            FilterToggle {
                key: "vintage",
                label: "Vintage",
                matches: |table| format_is(table, &["Constructed - Vintage"]),
            },
            FilterToggle {
                key: "premodern",
                label: "Premodern",
                matches: |table| format_is(table, &["Constructed - Premodern"]),
            },
            FilterToggle {
                key: "block",
                label: "Block",
                matches: |table| {
                    table.deck_format.starts_with("Constructed")
                        && table.deck_format.contains("Block")
                },
            },
            FilterToggle {
                key: "commander",
                label: "Commander",
                matches: |table| format_is(table, &COMMANDER),
            },
            FilterToggle {
                key: "oathbreaker",
                label: "Oathbreaker",
                matches: |table| format_is(table, &["Oathbreaker"]),
            },
            FilterToggle {
                key: "tiny-leader",
                label: "Tiny Leader",
                matches: |table| format_is(table, &["Tiny"]),
            },
            FilterToggle {
                key: "limited",
                label: "Limited",
                matches: |table| format_is(table, &["Limited"]),
            },
            FilterToggle {
                key: "other-format",
                label: "Other",
                matches: |table| !known_format(table),
            },
        ],
    ),
    (
        "Skill",
        &[
            FilterToggle {
                key: "beginner",
                label: "Beginner",
                matches: |table| table.skill.eq_ignore_ascii_case("beginner"),
            },
            FilterToggle {
                key: "casual",
                label: "Casual",
                matches: |table| {
                    !matches!(
                        table.skill.to_ascii_lowercase().as_str(),
                        "beginner" | "serious"
                    )
                },
            },
            FilterToggle {
                key: "serious",
                label: "Serious",
                matches: |table| table.skill.eq_ignore_ascii_case("serious"),
            },
        ],
    ),
    (
        "Rating",
        &[
            FilterToggle {
                key: "rated",
                label: "Rated",
                matches: |table| table.rated,
            },
            FilterToggle {
                key: "unrated",
                label: "Unrated",
                matches: |table| !table.rated,
            },
        ],
    ),
    (
        "Password",
        &[
            FilterToggle {
                key: "open",
                label: "Open",
                matches: |table| !table.passworded,
            },
            FilterToggle {
                key: "password",
                label: "Password",
                matches: |table| table.passworded,
            },
        ],
    ),
];

impl TableFilter {
    pub fn is_on(&self, key: &str) -> bool {
        !self.off.contains(key)
    }

    pub fn toggle(&mut self, key: &str) {
        if !self.off.remove(key) {
            self.off.insert(key.to_owned());
        }
    }

    /// Whether the table matches a toggle that is on in every group.
    pub fn shows(&self, table: &Table) -> bool {
        TABLE_FILTERS.iter().all(|(_, toggles)| {
            toggles
                .iter()
                .any(|toggle| self.is_on(toggle.key) && (toggle.matches)(table))
        })
    }

    pub fn is_default(&self) -> bool {
        self.off.is_empty()
    }
}

impl WaitingTable {
    pub fn decode(value: Object) -> Result<Option<Self>> {
        if matches!(value.as_ref(), Value::Null) {
            return Ok(None);
        }
        let table = Table::decode(&value)?;
        let mut players = Vec::new();
        let mut flags = Vec::new();
        for seat in value.field("seats")?.list_items()? {
            ensure!(
                seat.class_name() == "mage.view.SeatView",
                "expected an XMage SeatView"
            );
            let player = seat.field("playerName")?.text()?;
            players.push((!player.is_empty()).then(|| player.to_owned()));
            flags.push(
                seat.field("flagName")
                    .ok()
                    .and_then(|flag| flag.text().ok())
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        Ok(Some(Self {
            table,
            players,
            flags,
        }))
    }
}

impl Mode {
    fn decode_list(values: &Value, class_name: &str) -> Result<Vec<Self>> {
        values
            .list_items()?
            .map(|value| {
                ensure!(
                    value.class_name() == class_name,
                    "expected {class_name}, got {}",
                    value.class_name()
                );
                let min_seats = u32::try_from(value.field("minPlayers")?.integer()?)?;
                let max_seats = u32::try_from(value.field("maxPlayers")?.integer()?)?;
                ensure!(
                    min_seats <= max_seats,
                    "XMage returned inverted seat limits"
                );
                Ok(Self {
                    name: value.field("name")?.text()?.to_owned(),
                    min_seats,
                    max_seats,
                    use_attack: value
                        .field("useAttackOption")
                        .and_then(Value::integer)
                        .unwrap_or(0)
                        != 0,
                    use_range: value
                        .field("useRange")
                        .and_then(Value::integer)
                        .unwrap_or(0)
                        != 0,
                })
            })
            .collect()
    }

    fn write_list(output: &mut impl Write, heading: &str, modes: &[Self]) -> Result<()> {
        writeln!(output, "\n{heading} ({})", modes.len())?;
        for mode in modes {
            let name = mode.name.escape_debug();
            if mode.min_seats == mode.max_seats {
                writeln!(output, "- {name} ({} seats)", mode.max_seats)?;
            } else {
                writeln!(
                    output,
                    "- {name} ({}–{} seats)",
                    mode.min_seats, mode.max_seats
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(format: &str, tournament: bool, limited: bool) -> Table {
        Table {
            id: Uuid::nil(),
            tournament,
            limited,
            passworded: false,
            spectators: true,
            controller: "Host".into(),
            name: "Table".into(),
            state: "WAITING".into(),
            occupied_seats: 1,
            total_seats: 2,
            game_mode: "Two Player Duel".into(),
            deck_format: format.into(),
            rated: false,
            skill: "CASUAL".into(),
            quit_ratio: "100".into(),
            minimum_rating: "0".into(),
        }
    }

    #[test]
    fn table_filters_need_a_match_in_every_group() {
        let modern = table("Constructed - Modern", false, false);
        let commander = table("Duel Commander", false, false);
        let draft = table("Limited", true, true);
        let pauper = table("Constructed - Pauper", false, false);
        let mut filter = TableFilter::default();
        for shown in [&modern, &commander, &draft, &pauper] {
            assert!(filter.shows(shown), "everything shows at first");
        }
        filter.toggle("modern");
        assert!(!filter.shows(&modern));
        assert!(filter.shows(&commander));
        filter.toggle("other-format");
        assert!(!filter.shows(&pauper), "Pauper counts as another format");
        filter.toggle("limited-tourney");
        assert!(!filter.shows(&draft));
        filter.toggle("modern");
        assert!(filter.shows(&modern));
        filter.toggle("open");
        filter.toggle("password");
        assert!(
            !filter.shows(&modern),
            "a group with nothing on shows nothing"
        );
        let saved = serde_json::to_string(&filter).unwrap();
        assert_eq!(serde_json::from_str::<TableFilter>(&saved).unwrap(), filter);
    }

    #[test]
    fn the_last_match_form_returns_while_the_server_offers_it() {
        let snapshot = LobbySnapshot {
            tables: Vec::new(),
            game_modes: vec![Mode {
                name: "Free For All".into(),
                min_seats: 3,
                max_seats: 10,
                use_attack: true,
                use_range: true,
            }],
            tournament_modes: Vec::new(),
            cubes: Vec::new(),
            deck_formats: vec!["Constructed - Vintage".into()],
            computer_kinds: Vec::new(),
            draft_bot_available: false,
            test_mode: false,
        };
        let draft = MatchDraft {
            name: "kt".into(),
            game_mode: "Free For All".into(),
            deck_format: "Constructed - Vintage".into(),
            seats: 4,
            attack: "LEFT".into(),
            skill: "Serious".into(),
            mulligan: "Vancouver".into(),
            ..MatchDraft::default()
        };
        let options = draft
            .options(&snapshot)
            .expect("the server offers the form");
        assert_eq!((options.seats, options.attack.protocol_name()), (4, "LEFT"));
        assert_eq!(
            (options.rules.skill, options.rules.mulligan),
            ("Serious", "Vancouver")
        );
        assert!(options.password.is_empty());
        let gone = MatchDraft {
            deck_format: "Constructed - Gone".into(),
            ..draft
        };
        assert!(gone.options(&snapshot).is_none());
    }
}
