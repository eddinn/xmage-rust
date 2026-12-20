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
    /// The stock Info column (`additionalInfoShort`), such as "Wins: 2, SP".
    pub info: String,
    /// Its full text, the stock Info column's tooltip, a line per option.
    pub info_full: String,
    /// The stock Status column (`tableStateText`): the state with its seats, round or pick,
    /// such as "Dueling Round: 2" or "Drafting 1/3".
    pub state_text: String,
    /// When the table was made, or when its match or tournament started once under way
    /// (the stock Created / Started column), in Unix milliseconds.
    pub created: Option<i64>,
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
    /// Each seat's rating, player type and history, beside `players`, as the stock waiting
    /// room's columns show them.
    pub seats: Vec<SeatFacts>,
}

/// What the stock waiting room shows of a taken seat besides its name and flag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeatFacts {
    /// The limited rating at a limited table, the constructed one elsewhere.
    pub rating: i64,
    /// XMage's player type as the stock client names it ("Human", "Computer - mad").
    pub kind: String,
    /// XMage's match and tournament history line.
    pub history: String,
}

/// The stock name of an XMage player type (`PlayerType.toString`).
pub fn player_type_label(protocol: &str) -> &str {
    match protocol {
        "HUMAN" => "Human",
        "COMPUTER_DRAFT_BOT" => "Computer - draftbot",
        "COMPUTER_MONTE_CARLO" => "Computer - monte carlo",
        "COMPUTER_MAD" => "Computer - mad",
        other => other,
    }
}

/// The players online. The room's game counts that came with them, the stock Games header,
/// are the server operator's figures and not shown (the owner, 2026-12-12).
pub struct RoomRoster {
    pub players: Vec<RoomPlayer>,
}

pub struct RoomPlayer {
    pub name: String,
    pub flag: String,
    pub activity: String,
    pub match_history: String,
    pub tournament_history: String,
    pub constructed_rating: i64,
    pub limited_rating: i64,
    /// The stock MQP and TQP columns: the share of matches and tournaments quit, in percent.
    pub match_quit_ratio: i64,
    pub tournament_quit_ratio: i64,
    /// The stock Ping column, as the server words it.
    pub ping: String,
}

pub struct FinishedMatch {
    /// Completed tournaments use the original table id for the stock Show action.
    pub tournament: Option<Uuid>,
    /// Game ids in match order, only when MatchView.replayAvailable is set.
    pub replays: Vec<Uuid>,
    pub name: String,
    pub mode: String,
    pub format: String,
    pub players: String,
    pub result: String,
    pub rated: bool,
    /// When it started and ended, in Unix milliseconds (the stock Start and End Time).
    pub start: Option<i64>,
    pub end: Option<i64>,
}

impl FinishedMatch {
    /// How long it lasted, as the stock Duration column: hours, minutes and seconds.
    pub fn duration(&self) -> Option<String> {
        Some(crate::clock::duration(
            ((self.end? - self.start?).max(0) / 1000) as u64,
        ))
    }
}

impl RoomRoster {
    pub fn decode(value: &Value) -> Result<Self> {
        let Some(room) = value.list_items()?.next() else {
            return Ok(Self {
                players: Vec::new(),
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
                    match_quit_ratio: value
                        .field("matchQuitRatio")
                        .and_then(Value::integer)
                        .unwrap_or_default(),
                    tournament_quit_ratio: value
                        .field("tourneyQuitRatio")
                        .and_then(Value::integer)
                        .unwrap_or_default(),
                    // A client's own text, never HTML: under a millisecond it starts "<1ms",
                    // which reading it as HTML took for a tag and dropped whole (seen on
                    // archvillain, 2026-12-12).
                    ping: value
                        .field("infoPing")
                        .and_then(Value::text)
                        .map(str::to_owned)
                        .unwrap_or_default(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { players })
    }
}

impl FinishedMatch {
    pub fn decode(value: &Value) -> Result<Vec<Self>> {
        value
            .list_items()?
            .map(|value| {
                Ok(Self {
                    tournament: if value
                        .field("isTournament")
                        .and_then(Value::integer)
                        .unwrap_or_default()
                        != 0
                    {
                        Some(read_uuid(value.field("tableId")?)?)
                    } else {
                        None
                    },
                    replays: if value
                        .field("replayAvailable")
                        .and_then(Value::integer)
                        .unwrap_or_default()
                        != 0
                    {
                        value
                            .field("games")?
                            .list_items()?
                            .map(read_uuid)
                            .collect::<Result<_>>()?
                    } else {
                        Vec::new()
                    },
                    name: display_field(value, "matchName")?,
                    mode: display_field(value, "gameType")?,
                    format: display_field(value, "deckType")?,
                    players: display_field(value, "players")?,
                    result: display_field(value, "result")?,
                    rated: value.field("rated")?.integer()? != 0,
                    start: value.field("startTime").and_then(Value::date_millis).ok(),
                    end: value.field("endTime").and_then(Value::date_millis).ok(),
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

impl MatchRules {
    /// The free mulligans, starting life and starting hand inside the stock dialog's ranges
    /// (`CustomOptionsDialog`: 0 to 5, 1 to 100, 0 to 20), as a setting saved before the
    /// ranges were kept may hold more.
    pub fn in_stock_ranges(&self) -> (i32, Option<i32>, Option<i32>) {
        (
            self.free_mulligans.clamp(0, 5),
            self.start_life.map(|life| life.clamp(1, 100)),
            self.start_hand.map(|hand| hand.clamp(0, 20)),
        )
    }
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
            Self::DraftBot => "Computer - draftbot",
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
        deck_fits_game(&options.deck_format, &options.game_mode)?;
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
            // Stock checks this for tables only; a constructed tournament's games break
            // the same way, so it is checked here too.
            deck_fits_game(
                &options.match_rules.deck_format,
                &options.match_rules.game_mode,
            )?;
        }
        ensure!(
            (1..=5).contains(&options.match_rules.wins),
            "choose one to five wins per pairing"
        );
        if options.single_game {
            let players = options.single_game_players();
            ensure!(
                players <= crate::tournament::SINGLE_GAME_MOST_PLAYERS,
                "Warning, in single game mode you can choose {} human/ai players but selected {players}",
                crate::tournament::SINGLE_GAME_MOST_PLAYERS
            );
        }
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

    /// Watch a match, or Show a tournament: XMage shows any tournament under way, whether
    /// or not it allows spectators, and the stock lobby offers Show for each (a game of it is
    /// watched only with spectators allowed).
    pub fn can_watch(&self) -> bool {
        if self.tournament {
            matches!(
                self.state.as_str(),
                "DRAFTING" | "CONSTRUCTING" | "DUELING" | "SIDEBOARDING"
            )
        } else {
            self.spectators && self.state == "DUELING"
        }
    }

    /// What the stock Status column adds to the state: the tournament round or the draft's
    /// pack and pick (`tableStateText`, such as "Dueling Round: 2" or "Drafting 1/3").
    pub fn state_detail(&self) -> Option<String> {
        let text = self.state_text.trim();
        if let Some(round) = text.strip_prefix("Dueling Round:") {
            return Some(format!("Round {}", round.trim()));
        }
        let (pack, pick) = text.strip_prefix("Drafting")?.trim().split_once('/')?;
        Some(format!("Pack {}, pick {}", pack.trim(), pick.trim()))
    }

    /// The stock Created / Started column as time ago: when a waiting table was made, or
    /// when a running one started.
    pub fn age(&self, now_millis: i64) -> Option<String> {
        let created = self.created?;
        let minutes = (now_millis - created).max(0) / 60_000;
        let ago = match minutes {
            0 => "just now".to_owned(),
            1..=59 => format!("{minutes} min ago"),
            _ => format!("{} h {} min ago", minutes / 60, minutes % 60),
        };
        Some(if self.is_waiting() || self.state == "STARTING" {
            format!("Created {ago}")
        } else {
            format!("Started {ago}")
        })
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
            info: display_field(value, "additionalInfoShort").unwrap_or_default(),
            info_full: display_field(value, "additionalInfoFull").unwrap_or_default(),
            state_text: display_field(value, "tableStateText").unwrap_or_default(),
            created: value.field("createTime").and_then(Value::date_millis).ok(),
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
                // As stock's "Waiting" matches both waiting states' names.
                matches: Table::is_waiting,
            },
            FilterToggle {
                key: "active",
                label: "Playing",
                matches: |table| !table.is_waiting(),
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
        let mut seats = Vec::new();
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
            let number = |field: &str| {
                seat.field(field)
                    .ok()
                    .and_then(|value| value.integer().ok())
                    .unwrap_or_default()
            };
            seats.push(SeatFacts {
                rating: number(if table.limited {
                    "limitedRating"
                } else {
                    "constructedRating"
                }),
                kind: seat
                    .field("playerType")
                    .ok()
                    .and_then(|kind| kind.text().ok())
                    .map(|kind| player_type_label(kind).to_owned())
                    .unwrap_or_default(),
                history: seat
                    .field("history")
                    .ok()
                    .and_then(|history| history.text().ok())
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        Ok(Some(Self {
            table,
            players,
            flags,
            seats,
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

/// The stock client's deck type against game type check, both ways, with its messages
/// word for word (NewTableDialog.checkMatchOptions, XMage 1.4.63).
pub fn deck_fits_game(deck: &str, game: &str) -> Result<()> {
    const COMMANDER: &str = "Deck type Commander needs also a Commander game type";
    const FREEFORM: &str = "Deck type Freeform Commander needs also a Freeform Commander game type";
    const BRAWL: &str = "Deck type Brawl needs also a Brawl game type";
    const TINY: &str = "Deck type Tiny Leaders needs also a Tiny Leaders game type";
    const OATHBREAKER: &str = "Deck type Oathbreaker needs also a Oathbreaker game type";
    // Deck type to game type.
    let wanted = match deck {
        "Variant Magic - Commander"
        | "Variant Magic - Duel Commander"
        | "Variant Magic - MTGO 1v1 Commander"
        | "Variant Magic - Centurion Commander"
        | "Variant Magic - Penny Dreadful Commander" => Some(("Commander", COMMANDER)),
        "Variant Magic - Freeform Commander" => Some(("Freeform Commander", FREEFORM)),
        "Variant Magic - Freeform Unlimited Commander" => Some((
            "Freeform Unlimited Commander",
            "Deck type Freeform+ Commander needs also a Freeform Unlimited Commander game type",
        )),
        "Variant Magic - Brawl" | "Variant Magic - Duel Brawl" => Some(("Brawl", BRAWL)),
        "Variant Magic - Tiny Leaders" => Some(("Tiny Leaders", TINY)),
        "Variant Magic - Momir Basic" => Some((
            "Momir Basic",
            "Deck type Momir Basic needs also a Momir Basic game type",
        )),
        "Variant Magic - Oathbreaker" => Some(("Oathbreaker", OATHBREAKER)),
        _ => None,
    };
    if let Some((prefix, message)) = wanted {
        ensure!(game.starts_with(prefix), "{message}");
    }
    // Game type to deck type.
    let allowed: Option<(&[&str], &str)> = match game {
        "Commander Two Player Duel" | "Commander Free For All" => Some((
            &[
                "Variant Magic - Commander",
                "Variant Magic - Duel Commander",
                "Variant Magic - MTGO 1v1 Commander",
                "Variant Magic - Centurion Commander",
                "Variant Magic - Freeform Commander",
                "Variant Magic - Penny Dreadful Commander",
            ],
            COMMANDER,
        )),
        "Freeform Commander Two Player Duel" | "Freeform Commander Free For All" => {
            Some((&["Variant Magic - Freeform Commander"], FREEFORM))
        }
        "Freeform Unlimited Commander" => Some((
            &["Variant Magic - Freeform Unlimited Commander"],
            "Deck type Freeform Unlimited Commander needs also a Freeform Unlimited Commander game type",
        )),
        "Brawl Two Player Duel" | "Brawl Free For All" => Some((
            &["Variant Magic - Brawl", "Variant Magic - Duel Brawl"],
            BRAWL,
        )),
        "Tiny Leaders Two Player Duel" => Some((&["Variant Magic - Tiny Leaders"], TINY)),
        "Oathbreaker Two Player Duel" | "Oathbreaker Free For All" => {
            Some((&["Variant Magic - Oathbreaker"], OATHBREAKER))
        }
        _ => None,
    };
    if let Some((decks, message)) = allowed {
        ensure!(decks.contains(&deck), "{message}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_say_round_pick_age_and_show_any_running_tournament() {
        let mut duel = table("Limited", true, true);
        duel.state = "DUELING".into();
        duel.state_text = "Dueling Round: 2".into();
        assert_eq!(duel.state_detail().as_deref(), Some("Round 2"));
        duel.state_text = "Drafting 1/3".into();
        assert_eq!(duel.state_detail().as_deref(), Some("Pack 1, pick 3"));
        duel.state_text = "Waiting for players (1/4)".into();
        assert_eq!(duel.state_detail(), None);
        // A tournament shows whether or not it lets spectators watch its games.
        duel.spectators = false;
        assert!(duel.can_watch());
        let mut game = table("Constructed - Modern", false, false);
        game.state = "DUELING".into();
        game.spectators = false;
        assert!(!game.can_watch(), "a match needs spectators allowed");
        game.created = Some(0);
        assert_eq!(
            game.age(90 * 60_000).as_deref(),
            Some("Started 1 h 30 min ago")
        );
        game.state = "WAITING".into();
        assert_eq!(game.age(30_000).as_deref(), Some("Created just now"));
        // Ready to start counts as waiting in the state filter, as stock's "Waiting".
        let mut ready = table("Constructed - Modern", false, false);
        ready.state = "READY TO START".into();
        let mut filter = TableFilter::default();
        filter.toggle("active");
        assert!(filter.shows(&ready));
        filter.toggle("active");
        filter.toggle("waiting");
        assert!(!filter.shows(&ready));
    }

    #[test]
    fn a_finished_match_lasts_as_the_stock_duration_column_says() {
        let mut finished = FinishedMatch {
            tournament: None,
            replays: Vec::new(),
            name: String::new(),
            mode: String::new(),
            format: String::new(),
            players: String::new(),
            result: String::new(),
            rated: false,
            start: Some(1_000),
            end: Some(1_000 + (3600 + 2 * 60 + 5) * 1000),
        };
        assert_eq!(finished.duration().as_deref(), Some("1:02:05"));
        finished.end = None;
        assert_eq!(finished.duration(), None);
    }

    #[test]
    fn history_only_offers_saved_games_and_uses_the_tournament_table_id() -> Result<()> {
        let list = |items: Vec<Value>| {
            Value::test_object(
                "java.util.ArrayList",
                None,
                vec![("size", Value::Integer(items.len() as i64))],
                items,
            )
        };
        let id = |n| {
            Value::test_object(
                "java.util.UUID",
                None,
                vec![
                    ("mostSigBits", Value::Integer(0)),
                    ("leastSigBits", Value::Integer(n)),
                ],
                vec![],
            )
        };
        let row = |saved, tournament| {
            Value::test_object(
                "mage.view.MatchView",
                None,
                vec![
                    ("replayAvailable", Value::Integer(saved)),
                    ("isTournament", Value::Integer(tournament)),
                    ("tableId", id(99)),
                    ("games", list(vec![id(3), id(7)])),
                    ("matchName", Value::Null),
                    ("gameType", Value::Null),
                    ("deckType", Value::Null),
                    ("players", Value::Null),
                    ("result", Value::Null),
                    ("rated", Value::Integer(0)),
                ],
                vec![],
            )
        };
        let rows = FinishedMatch::decode(&list(vec![row(1, 0), row(0, 0), row(0, 1)]))?;
        assert_eq!(rows[0].replays, [Uuid::from_u128(3), Uuid::from_u128(7)]);
        assert!(rows[1].replays.is_empty() && rows[1].tournament.is_none());
        assert_eq!(rows[2].tournament, Some(Uuid::from_u128(99)));
        Ok(())
    }

    #[test]
    fn a_players_ping_under_a_millisecond_is_read_whole() {
        // Seen on archvillain, 2026-12-12: "<1ms" read as HTML lost the whole ping.
        let list = |items: Vec<Value>| {
            Value::test_object(
                "java.util.ArrayList",
                None,
                vec![("size", Value::Integer(items.len() as i64))],
                items,
            )
        };
        let player = Value::test_object(
            "mage.view.UsersView",
            None,
            vec![
                ("userName", Value::Text("gamma".into())),
                ("flagName", Value::Text("se".into())),
                ("infoGames", Value::Text("not active".into())),
                ("matchHistory", Value::Text("Matches: 3".into())),
                ("tourneyHistory", Value::Text("Tourneys: 0".into())),
                ("constructedRating", Value::Integer(800)),
                ("limitedRating", Value::Integer(800)),
                ("matchQuitRatio", Value::Integer(0)),
                ("tourneyQuitRatio", Value::Integer(0)),
                (
                    "infoPing",
                    Value::Text("<1ms (avg: <1ms)  (online: 0:01; seen: 0 sec ago)".into()),
                ),
            ],
            vec![],
        );
        let room = Value::test_object(
            "mage.view.RoomUsersView",
            None,
            vec![("usersView", list(vec![player]))],
            vec![],
        );
        let roster = RoomRoster::decode(&list(vec![room])).unwrap();
        assert_eq!(
            roster.players[0].ping,
            "<1ms (avg: <1ms)  (online: 0:01; seen: 0 sec ago)"
        );
    }

    #[test]
    fn waiting_seats_carry_the_stock_rating_type_and_history() {
        let seat = |name: &str, kind: &str| {
            Value::test_object(
                "mage.view.SeatView",
                None,
                vec![
                    ("playerName", Value::Text(name.into())),
                    ("flagName", Value::Text("se".into())),
                    ("playerType", Value::Enum(kind.into())),
                    ("history", Value::Text("Matches: 3".into())),
                    ("constructedRating", Value::Integer(1500)),
                    ("limitedRating", Value::Integer(1420)),
                ],
                vec![],
            )
        };
        let table = |limited: i64| {
            let id = Value::test_object(
                "java.util.UUID",
                None,
                vec![
                    ("mostSigBits", Value::Integer(0)),
                    ("leastSigBits", Value::Integer(7)),
                ],
                vec![],
            );
            let seats = Value::test_object(
                "java.util.ArrayList",
                None,
                vec![("size", Value::Integer(2))],
                vec![seat("me", "HUMAN"), seat("", "COMPUTER_MAD")],
            );
            std::rc::Rc::new(Value::test_object(
                "mage.view.TableView",
                None,
                vec![
                    ("tableId", id),
                    ("tableName", Value::Text("Duel".into())),
                    ("seatsInfo", Value::Text("1/2".into())),
                    ("isTournament", Value::Integer(0)),
                    ("limited", Value::Integer(limited)),
                    ("passworded", Value::Integer(0)),
                    ("spectatorsAllowed", Value::Integer(1)),
                    ("controllerName", Value::Text("me".into())),
                    ("tableState", Value::Enum("WAITING".into())),
                    ("gameType", Value::Text("Two Player Duel".into())),
                    ("deckType", Value::Text("Limited".into())),
                    ("seats", seats),
                ],
                vec![],
            ))
        };
        let waiting = WaitingTable::decode(table(0)).unwrap().unwrap();
        assert_eq!(waiting.players, [Some("me".to_owned()), None]);
        assert_eq!(
            waiting.seats[0],
            SeatFacts {
                rating: 1500,
                kind: "Human".into(),
                history: "Matches: 3".into(),
            }
        );
        assert_eq!(waiting.seats[1].kind, "Computer - mad");
        let limited = WaitingTable::decode(table(1)).unwrap().unwrap();
        assert_eq!(
            limited.seats[0].rating, 1420,
            "a limited table shows the limited rating"
        );
    }

    #[test]
    fn deck_type_and_game_type_are_checked_both_ways_as_in_stock() {
        let message = |deck: &str, game: &str| {
            deck_fits_game(deck, game)
                .err()
                .map(|error| error.to_string())
        };
        assert_eq!(
            message("Variant Magic - Commander", "Commander Free For All"),
            None
        );
        assert_eq!(
            message("Variant Magic - Commander", "Two Player Duel").as_deref(),
            Some("Deck type Commander needs also a Commander game type")
        );
        assert_eq!(
            message("Constructed - Modern", "Commander Two Player Duel").as_deref(),
            Some("Deck type Commander needs also a Commander game type")
        );
        // Stock's two lists disagree here: a Freeform Commander deck passes the game
        // list of Commander, then fails its own, so it needs Freeform Commander games.
        assert_eq!(
            message(
                "Variant Magic - Freeform Commander",
                "Commander Two Player Duel"
            )
            .as_deref(),
            Some("Deck type Freeform Commander needs also a Freeform Commander game type")
        );
        assert_eq!(
            message(
                "Variant Magic - Freeform Unlimited Commander",
                "Two Player Duel"
            )
            .as_deref(),
            Some(
                "Deck type Freeform+ Commander needs also a Freeform Unlimited Commander game type"
            )
        );
        assert_eq!(
            message("Variant Magic - Duel Brawl", "Brawl Two Player Duel"),
            None
        );
        assert_eq!(
            message("Variant Magic - Momir Basic", "Two Player Duel").as_deref(),
            Some("Deck type Momir Basic needs also a Momir Basic game type")
        );
        assert_eq!(
            message("Constructed - Modern", "Oathbreaker Free For All").as_deref(),
            Some("Deck type Oathbreaker needs also a Oathbreaker game type")
        );
        assert_eq!(
            message("Constructed - Modern", "Momir Basic Two Player Duel"),
            None,
            "stock does not check the Momir game type the other way"
        );
        assert_eq!(message("Constructed - Modern", "Free For All"), None);
    }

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
            info: String::new(),
            info_full: String::new(),
            state_text: String::new(),
            created: None,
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
