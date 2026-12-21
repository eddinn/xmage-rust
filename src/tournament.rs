use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use uuid::Uuid;

use crate::deck::{Deck, Entry, Zone};
use crate::game::plain_text;
use crate::java::Value;
use crate::lobby::{ComputerKind, LobbySnapshot, MatchDraft, MatchOptions};
use crate::wire::read_uuid;

#[derive(Clone)]
pub struct TournamentMode {
    pub name: String,
    pub min_seats: u32,
    pub max_seats: u32,
    pub boosters: usize,
    pub limited: bool,
    pub draft: bool,
    pub cube: bool,
    pub jumpstart: bool,
    pub elimination: bool,
    /// The stock random booster drafts, whose packs come from a pool of sets.
    pub pool: Option<Pool>,
}

/// How a random booster draft deals packs from its pool of sets, as the server's types say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    /// Random Booster Draft: each player opens packs of different sets from the pool.
    Random,
    /// Rich Man's Draft: a fresh pack for every pick, from up to 36 sets of the pool.
    RichMan,
    /// Reshuffled draft: every set of the pool goes into the packs.
    Reshuffled,
}

impl Pool {
    /// The most sets the stock dialog sends, chosen at random from the pool: three for each
    /// player, or 36 for Rich Man's Draft; every one for a reshuffled draft.
    pub fn most_sets(self, seats: u32) -> Option<usize> {
        match self {
            Self::Random => Some(3 * seats as usize),
            Self::RichMan => Some(36),
            Self::Reshuffled => None,
        }
    }
}

/// XMage's sets with boosters, newest first, as the stock pool selector lists them
/// (`ExpansionRepository.getWithBoostersSortedByReleaseDate`), by code and name.
pub fn pool_sets() -> Vec<(String, String)> {
    crate::catalogue::xmage_sets()
        .iter()
        .filter(|set| set.boosters)
        .map(|set| (set.code.clone(), set.name.clone()))
        .collect()
}

impl TournamentMode {
    pub fn imports_jumpstart(&self) -> bool {
        self.jumpstart && self.name.contains("(Custom)")
    }

    pub fn decode(value: &Value) -> Result<Self> {
        let min_seats = u32::try_from(number(value, "minPlayers")?)?;
        let max_seats = u32::try_from(number(value, "maxPlayers")?)?;
        ensure!(
            min_seats <= max_seats,
            "invalid XMage tournament seat range"
        );
        Ok(Self {
            name: value.field("name")?.text()?.into(),
            min_seats,
            max_seats,
            boosters: usize::try_from(number(value, "numBoosters")?)?,
            limited: flag(value, "limited"),
            draft: flag(value, "draft"),
            cube: flag(value, "cubeBooster"),
            jumpstart: flag(value, "jumpstart"),
            elimination: flag(value, "elimination"),
            pool: if flag(value, "richMan") {
                Some(Pool::RichMan)
            } else if flag(value, "reshuffled") {
                Some(Pool::Reshuffled)
            } else if flag(value, "random") {
                Some(Pool::Random)
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DraftTiming {
    Beginner,
    Regular,
    Professional,
}

impl DraftTiming {
    pub const ALL: [Self; 3] = [Self::Beginner, Self::Regular, Self::Professional];

    pub fn label(self) -> &'static str {
        match self {
            Self::Beginner => "Beginner (2×)",
            Self::Regular => "Regular (1.5×)",
            Self::Professional => "Professional",
        }
    }

    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::Beginner => "BEGINNER",
            Self::Regular => "REGULAR",
            Self::Professional => "PROFESSIONAL",
        }
    }
}

#[derive(Clone)]
pub struct TournamentOptions {
    pub name: String,
    pub mode: TournamentMode,
    pub seats: u32,
    pub password: String,
    pub rounds: i32,
    pub match_rules: MatchOptions,
    pub packs: Vec<String>,
    /// The sets a random booster draft deals from; all with boosters unless chosen.
    pub pool: Vec<String>,
    pub cube: String,
    pub cube_deck: Option<Deck>,
    pub jumpstart_packs: Option<JumpstartPacks>,
    pub computers: Vec<TournamentComputer>,
    pub construction_minutes: i32,
    pub timing: DraftTiming,
    /// The stock "play as single game": one game with every player instead of pairings
    /// (XMage `MatchOptions.multiPlayer`).
    pub single_game: bool,
}

/// The most human and computer players stock lets play one single game; draft bots don't
/// count, as they concede at once (NewTournamentDialog.MAX_WORKABLE_PLAYERS_PER_GAME).
pub const SINGLE_GAME_MOST_PLAYERS: usize = 6;

pub const CUSTOM_CUBE: &str = "Cube From Deck";

/// The setting key of the last tournament form.
pub const TOURNAMENT_DRAFT: &str = "last-tournament";

/// The last tournament form, saved so the next one starts from it, as the stock New
/// Tournament dialog keeps its settings. The password and imported files aren't kept.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TournamentDraft {
    pub name: String,
    pub mode: String,
    pub seats: u32,
    pub rounds: i32,
    pub packs: Vec<String>,
    /// The sets chosen for a random booster draft's pool; empty for all.
    pub pool: Vec<String>,
    pub cube: String,
    /// Computer seats as their kind's protocol name and skill.
    pub computers: Vec<(String, i32)>,
    pub construction_minutes: i32,
    pub timing: String,
    pub match_rules: MatchDraft,
    pub single_game: bool,
}

impl TournamentDraft {
    pub fn new(options: &TournamentOptions) -> Self {
        Self {
            name: options.name.clone(),
            mode: options.mode.name.clone(),
            seats: options.seats,
            rounds: options.rounds,
            packs: options.packs.clone(),
            pool: if options.pool.len() == pool_sets().len() {
                Vec::new()
            } else {
                options.pool.clone()
            },
            cube: options.cube.clone(),
            computers: options
                .computers
                .iter()
                .map(|computer| (computer.kind.protocol_name().to_owned(), computer.skill))
                .collect(),
            construction_minutes: options.construction_minutes,
            timing: options.timing.protocol_name().to_owned(),
            match_rules: MatchDraft::new(&options.match_rules, Vec::new()),
            single_game: options.single_game,
        }
    }

    /// `defaults` with the saved form laid over it, while the server still offers the mode;
    /// whatever the server no longer offers keeps its default.
    pub fn apply(
        &self,
        snapshot: &LobbySnapshot,
        defaults: TournamentOptions,
    ) -> Option<TournamentOptions> {
        let mode = snapshot
            .tournament_modes
            .iter()
            .find(|mode| mode.name == self.mode)?
            .clone();
        let mut packs = self.packs.clone();
        let filler = packs.last().cloned().unwrap_or_else(|| "DOM".into());
        packs.resize(mode.boosters, filler);
        let computers = self
            .computers
            .iter()
            .filter_map(|(kind, skill)| {
                Some(TournamentComputer {
                    kind: snapshot
                        .computer_kinds
                        .iter()
                        .copied()
                        .find(|known| known.protocol_name() == kind)?,
                    skill: *skill,
                })
            })
            .take(mode.max_seats.saturating_sub(1) as usize)
            .collect();
        Some(TournamentOptions {
            name: self.name.clone(),
            seats: self.seats.clamp(mode.min_seats, mode.max_seats),
            rounds: if self.rounds > 0 {
                self.rounds
            } else {
                defaults.rounds
            },
            packs,
            pool: if self.pool.is_empty() {
                defaults.pool.clone()
            } else {
                self.pool.clone()
            },
            cube: if snapshot.cubes.contains(&self.cube) {
                self.cube.clone()
            } else {
                defaults.cube
            },
            computers,
            construction_minutes: if self.construction_minutes > 0 {
                self.construction_minutes
            } else {
                defaults.construction_minutes
            },
            timing: DraftTiming::ALL
                .into_iter()
                .find(|timing| timing.protocol_name() == self.timing)
                .unwrap_or(defaults.timing),
            match_rules: self
                .match_rules
                .options(snapshot)
                .unwrap_or(defaults.match_rules),
            single_game: self.single_game,
            mode,
            ..defaults
        })
    }
}

impl TournamentOptions {
    /// The players who play in a single game: every seat but the draft bots.
    pub fn single_game_players(&self) -> usize {
        self.seats as usize
            - self
                .computers
                .iter()
                .filter(|seat| seat.kind == crate::lobby::ComputerKind::DraftBot)
                .count()
    }

    /// The fewest Swiss rounds stock sets for this many seats: three above four players.
    pub fn fewest_rounds(seats: u32) -> i32 {
        if seats > 4 { 3 } else { 2 }
    }

    pub fn imports_cube(&self) -> bool {
        self.mode.cube && self.cube.starts_with(CUSTOM_CUBE)
    }

    /// The sets sent for a random booster draft, as the stock dialog picks them: the pool in a
    /// random order, cut to the most the draft uses. None for other tournaments.
    pub fn pool_packs(&self) -> Option<Vec<String>> {
        let pool = self.mode.pool?;
        let mut sets = self.pool.clone();
        sets.sort_by_cached_key(|_| uuid::Uuid::new_v4());
        if let Some(most) = pool.most_sets(self.seats) {
            sets.truncate(most);
        }
        Some(sets)
    }
}

#[derive(Clone, Copy)]
pub struct TournamentComputer {
    pub kind: ComputerKind,
    pub skill: i32,
}

pub fn validate_cube_deck(deck: &Deck) -> Result<()> {
    ensure!(
        (1..=2000).contains(&deck.section(Zone::Main).total()),
        "the cube needs 1 to 2,000 cards in its main deck"
    );
    Ok(())
}

#[derive(Clone)]
pub struct JumpstartPacks {
    pub count: usize,
    pub text: String,
}

impl JumpstartPacks {
    // The stock server falls back to built-in packs above this UTF-16 limit.
    const MAX_UNITS: usize = 300_000;

    pub fn read(path: &Path) -> Result<Self> {
        let mut text = String::new();
        File::open(path)
            .with_context(|| format!("opening {}", path.display()))?
            .take((Self::MAX_UNITS * 3 + 1) as u64)
            .read_to_string(&mut text)
            .context("reading the Jumpstart pack list as UTF-8")?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.encode_utf16().count() <= Self::MAX_UNITS,
            "XMage accepts at most 300,000 UTF-16 units of Jumpstart pack data"
        );
        let mut count = 0;
        let mut current = 0;
        let mut normalized = String::new();
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                current = 0;
            } else if !line.starts_with('#') {
                let mut parts = line.splitn(4, ' ');
                let amount = parts.next().unwrap_or_default();
                let set = parts.next().unwrap_or_default();
                let number = parts.next().unwrap_or_default();
                let name = parts.next().unwrap_or_default().trim();
                let copies: u16 = amount.parse().with_context(|| {
                    format!("Jumpstart line {} has an invalid quantity", index + 1)
                })?;
                ensure!(
                    copies > 0
                        && !set.is_empty()
                        && !number.is_empty()
                        && !name.is_empty()
                        && !line.chars().any(char::is_control),
                    "Jumpstart line {} needs quantity, set code, collector number and card name",
                    index + 1
                );
                if !normalized.is_empty() {
                    normalized.push('\n');
                }
                if current == 0 {
                    count += 1;
                    if !normalized.is_empty() {
                        normalized.push('\n');
                    }
                }
                current += u32::from(copies);
                ensure!(
                    current <= 1000,
                    "Jumpstart pack {count} exceeds 1,000 cards"
                );
                normalized.push_str(line);
            }
        }
        ensure!(count > 0, "the file contains no Jumpstart packs");
        Ok(Self {
            count,
            text: normalized,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TournamentStart {
    pub table: Uuid,
    pub id: Uuid,
    pub player: Option<Uuid>,
}

#[derive(Clone, Copy, Debug)]
pub struct DraftStart {
    pub table: Uuid,
    pub id: Uuid,
    pub player: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrintingRef {
    pub set: String,
    pub number: String,
}

#[derive(Clone, Debug)]
pub struct DraftCard {
    pub id: Uuid,
    pub printing: PrintingRef,
}

/// A card the server suggests from the pack (`DraftPickSuggest`), best first: its place in
/// the source's ranking, the source and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickSuggestion {
    pub card: Uuid,
    pub rank: i64,
    pub source: String,
    pub info: String,
}

#[derive(Clone, Debug)]
pub struct DraftPick {
    pub booster: Vec<DraftCard>,
    pub picks: Vec<DraftCard>,
    pub seconds: u32,
    pub picking: bool,
    pub suggestions: Vec<PickSuggestion>,
}

#[derive(Clone, Debug)]
pub struct DraftProgress {
    pub id: Uuid,
    pub position: (i64, i64),
    /// What each of the three packs is, as the stock draft's Pack 1-3 lines say it: "DOM -
    /// Dominaria", a cube's name, or "Random Boosters" for a draft without three set packs.
    pub packs: Vec<String>,
    pub players: Vec<String>,
    pub pick: Option<DraftPick>,
}

impl DraftProgress {
    pub fn decode(id: Uuid, payload: &Value) -> Result<Self> {
        let view = payload.field("draftView")?;
        let strings = |field| -> Result<Vec<String>> {
            view.field(field)?
                .list_items()?
                .map(|entry| Ok(entry.text()?.into()))
                .collect()
        };
        let pick_view = payload.field("draftPickView")?;
        Ok(Self {
            id,
            position: (number(view, "boosterNum")?, number(view, "cardNum")?),
            packs: pack_labels(
                &strings("setCodes").unwrap_or_default(),
                &strings("setNames")?,
                flag(view, "isCube"),
            ),
            players: strings("players")?,
            pick: if matches!(pick_view, Value::Null) {
                None
            } else {
                Some(DraftPick::decode(pick_view)?)
            },
        })
    }
}

impl DraftPick {
    pub fn decode(value: &Value) -> Result<Self> {
        Ok(Self {
            booster: decode_cards(value.field("booster")?)?,
            picks: decode_cards(value.field("picks")?)?,
            seconds: u32::try_from(number(value, "timeout")?.max(0))?,
            picking: flag(value, "picking"),
            // Suggestions are a hint: a server without them, or one sending them in another
            // shape, still drafts.
            suggestions: decode_suggestions(value).unwrap_or_default(),
        })
    }
}

fn decode_suggestions(value: &Value) -> Result<Vec<PickSuggestion>> {
    let list = value.field("pickSuggests")?;
    if matches!(list, Value::Null) {
        return Ok(Vec::new());
    }
    let text = |item: &Value, field| {
        item.field(field)
            .ok()
            .and_then(|value| value.text().ok())
            .unwrap_or_default()
            .to_owned()
    };
    list.list_items()?
        .map(|item| {
            Ok(PickSuggestion {
                card: read_uuid(item.field("cardId")?)?,
                rank: item.field("rank")?.integer()?,
                source: text(item, "source"),
                info: text(item, "info"),
            })
        })
        .collect()
}

fn decode_cards(value: &Value) -> Result<Vec<DraftCard>> {
    value
        .map_entries()?
        .map(|(id, card)| {
            Ok(DraftCard {
                id: read_uuid(id)?,
                printing: PrintingRef::decode(card)?,
            })
        })
        .collect()
}

impl PrintingRef {
    fn decode(value: &Value) -> Result<Self> {
        Ok(Self {
            set: value.field("expansionSetCode")?.text()?.into(),
            number: value.field("cardNumber")?.text()?.into(),
        })
    }

    pub fn label(&self) -> String {
        format!("[{}:{}]", self.set, self.number)
    }
}

#[derive(Debug)]
pub struct PoolOffer {
    pub table: Uuid,
    pub parent: Option<Uuid>,
    pub seconds: u32,
    pub name: String,
    pub pool: [Vec<PrintingRef>; 2],
    pub limited: bool,
}

// XMage's Dominaria printings provide the five basics available outside a Limited pool.
pub const BASICS: [(&str, &str); 5] = [
    ("Plains", "250"),
    ("Island", "254"),
    ("Swamp", "258"),
    ("Mountain", "262"),
    ("Forest", "266"),
];

/// The printings in `deck` named Plains, Island, Swamp, Mountain or Forest, of any set: the
/// cards XMage lets a Limited player add without limit, to the deck or the sideboard (its
/// `DeckValidator.MAIN_BASIC_LAND_NAMES`, left out of the tournament deck check). A Dominaria
/// basic still unnamed counts too.
fn basic_land_printings(deck: &Deck) -> std::collections::BTreeSet<(String, String)> {
    [Zone::Main, Zone::Sideboard]
        .into_iter()
        .flat_map(|zone| &deck.section(zone).entries)
        .filter(|entry| {
            crate::lands::BASICS.contains(&entry.name.as_str())
                || (entry.set_code.eq_ignore_ascii_case("DOM")
                    && BASICS.iter().any(|(_, number)| *number == entry.number))
        })
        .map(|entry| (entry.set_code.to_ascii_uppercase(), entry.number.clone()))
        .collect()
}

/// Whether `offer` is `pool` with only basic lands added, as XMage offers the deck as last
/// saved when a client rejoins deck building. XMage's offer names no card (its
/// `SimpleCardView` has a set and number only), so an unnamed extra can't be told from a
/// basic land of another set and passes here; the deck itself, named from the catalogue, is
/// held to XMage's rule by [`validate_limited_pool`].
pub fn offer_extends_pool(offer: &Deck, pool: &Deck) -> bool {
    let mut basics = basic_land_printings(offer);
    basics.extend(
        [Zone::Main, Zone::Sideboard]
            .into_iter()
            .flat_map(|zone| &offer.section(zone).entries)
            .filter(|entry| entry.name.starts_with('['))
            .map(|entry| (entry.set_code.to_ascii_uppercase(), entry.number.clone())),
    );
    let offer = offer.pool();
    let pool = pool.pool();
    pool.iter()
        .all(|(key, count)| offer.get(key).copied().unwrap_or(0) >= *count)
        && offer.iter().all(|((set, number), count)| {
            *count <= pool.get(&(set.clone(), *number)).copied().unwrap_or(0)
                || basics.contains(&(set.clone(), (*number).to_owned()))
        })
}

/// Every card of the pool kept, in the deck or the sideboard, with only basic lands added
/// (any printing, either zone), as XMage's tournament deck check allows.
pub fn validate_limited_pool(original: &Deck, candidate: &Deck) -> Result<()> {
    let basics = basic_land_printings(candidate);
    let original = original.pool();
    let candidate_counts = candidate.pool();
    let missing: Vec<String> = original
        .iter()
        .filter_map(|((set, number), count)| {
            let have = candidate_counts
                .get(&(set.clone(), *number))
                .copied()
                .unwrap_or(0);
            (have < *count).then(|| format!("{} × [{set}:{number}]", count - have))
        })
        .collect();
    ensure!(
        missing.is_empty(),
        "keep all cards from the original pool in your main deck or sideboard; missing {}",
        missing.join(", ")
    );
    for (key @ (set, number), copies) in &candidate_counts {
        let supplied = original.get(key).copied().unwrap_or(0);
        ensure!(
            *copies <= supplied || basics.contains(&(set.clone(), (*number).to_owned())),
            "only Plains, Island, Swamp, Mountain and Forest may be added to a Limited pool; \
             [{set}:{number}] is not in it"
        );
    }
    Ok(())
}

impl PoolOffer {
    pub fn decode(value: &Value, construction: bool) -> Result<Self> {
        let deck = value.field("deck")?;
        let cards = |field| -> Result<Vec<PrintingRef>> {
            Ok(decode_cards(deck.field(field)?)?
                .into_iter()
                .map(|card| card.printing)
                .collect())
        };
        Ok(Self {
            table: read_uuid(value.field("currentTableId")?)?,
            parent: optional_uuid(value, "parentTableId")?,
            seconds: u32::try_from(number(value, "time")?.max(0))?,
            name: deck
                .field("name")?
                .text()
                .ok()
                .filter(|name| !name.is_empty())
                .unwrap_or("Limited deck")
                .into(),
            pool: [cards("cards")?, cards("sideboard")?],
            limited: construction || flag(value, "flag"),
        })
    }

    pub fn deck(&self) -> Result<Deck> {
        let mut deck = Deck::new(self.name.clone());
        for (zone, cards) in [Zone::Main, Zone::Sideboard].into_iter().zip(&self.pool) {
            for card in cards {
                deck.add_printing(
                    zone,
                    Entry {
                        set_code: card.set.clone(),
                        number: card.number.clone(),
                        name: card.label(),
                        quantity: 1,
                    },
                )?;
            }
        }
        Ok(deck)
    }
}

#[derive(Debug)]
pub struct TournamentView {
    pub id: Uuid,
    pub name: String,
    pub mode: String,
    pub state: String,
    pub info: String,
    pub watching_allowed: bool,
    pub players: Vec<TournamentPlayer>,
    pub pairings: Vec<Pairing>,
    /// When it started and ended, in Unix milliseconds (the stock Start and End time).
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// How far into the current step it was when the server answered, and the seconds the
    /// step allows for deck building: the stock state's time left or time used.
    pub step_elapsed: Option<Duration>,
    pub construction_seconds: i64,
    /// When the view arrived, to count the step's time on from.
    pub received: Instant,
}

#[derive(Debug)]
pub struct TournamentPlayer {
    /// Stock TournamentPlayerView.hasQuit also covers eliminated and finished players.
    pub quit: bool,
    pub name: String,
    pub state: String,
    pub points: i64,
    pub record: String,
    /// The stock Loc and History columns.
    pub flag: String,
    pub history: String,
}

impl TournamentPlayer {
    /// The stock State, Points and Results columns on one line, leaving out empty ones.
    pub fn summary(&self) -> String {
        let points = format!(
            "{} {}",
            self.points,
            crate::theme::noun(u64::from(self.points == 1), "point", "points")
        );
        [self.state.as_str(), points.as_str(), self.record.as_str()]
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// XMage clears the submitting player's marker before deck validation.
/// Only the player's own marker authorizes resuming Limited autosaves.
pub struct SideboardSeat {
    pub editing: bool,
    pub opponent_editing: bool,
}

impl TournamentView {
    /// XMage records a finished game for each pairing before sideboarding.
    /// Submission clears just that player's marker. A submitted seat can
    /// therefore be confirmed by an opponent still editing in the same pair.
    pub fn sideboard_seat(
        &self,
        table: Uuid,
        game: Option<Uuid>,
        guest: &str,
    ) -> Option<SideboardSeat> {
        if self.finished() || self.state != "Dueling" {
            return None;
        }
        let last = self
            .pairings
            .iter()
            .rev()
            .find(|p| p.table == Some(table))?;
        if !last.state.starts_with("Finished")
            || game.is_some_and(|id| last.game != Some(id))
            || self.pairings.iter().any(|p| p.round > last.round)
        {
            return None;
        }
        // MatchImpl separates the names with " - ". Match whole seats only.
        let mut seated = false;
        let mut seat = SideboardSeat {
            editing: false,
            opponent_editing: false,
        };
        for name in last.players.split(" - ") {
            let Some(player) = self.players.iter().find(|p| !p.quit && p.name == name) else {
                continue;
            };
            let own = player.name.eq_ignore_ascii_case(guest);
            seated |= own;
            if player.state == "Dueling (sideboarding)" {
                if own {
                    seat.editing = true;
                } else {
                    seat.opponent_editing = true;
                }
            }
        }
        seated.then_some(seat)
    }

    /// The whole tournament has ended, independently of any one player dropping out.
    pub fn finished(&self) -> bool {
        self.end.is_some() || self.state == "Finished"
    }

    #[cfg(test)]
    pub(crate) fn for_test(id: Uuid, state: &str) -> Self {
        Self {
            id,
            name: String::new(),
            mode: String::new(),
            state: state.into(),
            info: String::new(),
            watching_allowed: true,
            players: vec![],
            pairings: vec![],
            start: None,
            end: None,
            step_elapsed: None,
            construction_seconds: 0,
            received: Instant::now(),
        }
    }

    /// The stock State field: "Constructing (time left)", "Dueling (time used)" or
    /// "Drafting (time used)", then the running info after a comma.
    pub fn state_line(&self, now: Instant) -> String {
        let since = self
            .step_elapsed
            .map(|elapsed| elapsed + now.saturating_duration_since(self.received));
        let clock = crate::clock::duration;
        let mut line = match (self.state.as_str(), since) {
            ("Constructing", Some(since)) => format!(
                "{} ({})",
                self.state,
                clock((self.construction_seconds.max(0) as u64).saturating_sub(since.as_secs()))
            ),
            ("Constructing", None) => format!("{} ()", self.state),
            ("Dueling" | "Drafting", Some(since)) => {
                format!("{} ({})", self.state, clock(since.as_secs()))
            }
            ("Dueling" | "Drafting", None) => format!("{} ()", self.state),
            _ => self.state.clone(),
        };
        if !self.info.is_empty() {
            line.push_str(", ");
            line.push_str(&self.info);
        }
        line
    }
}

#[derive(Debug)]
pub struct Pairing {
    pub round: i64,
    pub game: Option<Uuid>,
    pub table: Option<Uuid>,
    pub state: String,
    pub players: String,
    pub result: String,
}

impl Pairing {
    pub fn watchable_table(&self) -> Option<Uuid> {
        self.table.filter(|_| self.state.starts_with("Dueling"))
    }
}

impl TournamentView {
    pub fn decode(id: Uuid, value: &Value) -> Result<Self> {
        let players = value
            .field("players")?
            .list_items()?
            .map(|entry| {
                Ok(TournamentPlayer {
                    quit: flag(entry, "quit"),
                    name: display(entry, "name"),
                    state: display(entry, "state"),
                    points: number(entry, "points")?,
                    record: display(entry, "results"),
                    flag: display(entry, "flagName"),
                    history: display(entry, "history"),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let time = |field: &str| value.field(field).and_then(Value::date_millis).ok();
        let mut pairings = Vec::new();
        for round in value.field("rounds")?.list_items()? {
            for game in round.field("games")?.list_items()? {
                pairings.push(Pairing {
                    round: number(game, "roundNum")?,
                    game: optional_uuid(game, "gameId")?,
                    table: optional_uuid(game, "tableId")?,
                    state: display(game, "state"),
                    players: display(game, "players"),
                    result: display(game, "result"),
                });
            }
        }
        Ok(Self {
            id,
            name: display(value, "tournamentName"),
            mode: display(value, "tournamentType"),
            state: display(value, "tournamentState"),
            info: display(value, "runningInfo"),
            watching_allowed: flag(value, "watchingAllowed"),
            players,
            pairings,
            start: time("startTime"),
            end: time("endTime"),
            step_elapsed: time("serverTime")
                .zip(time("stepStartTime"))
                .map(|(now, step)| Duration::from_millis((now - step).max(0) as u64)),
            construction_seconds: number(value, "constructionTime").unwrap_or_default(),
            received: Instant::now(),
        })
    }
}

pub fn optional_uuid(value: &Value, field: &str) -> Result<Option<Uuid>> {
    match value.field(field)? {
        Value::Null => Ok(None),
        value => read_uuid(value).map(Some),
    }
}

fn number(value: &Value, field: &str) -> Result<i64> {
    value
        .field(field)?
        .integer()
        .with_context(|| format!("reading XMage {field}"))
}

/// The stock draft's Pack 1-3 lines (`DraftPanel.updateDraft`, `DraftView.getBoosterInfo`).
pub fn pack_labels(codes: &[String], names: &[String], cube: bool) -> Vec<String> {
    if names.len() != 3 {
        return vec!["Random Boosters".to_owned(); 3];
    }
    (0..3)
        .map(|index| {
            if codes.len() != names.len() {
                "error".to_owned()
            } else if cube {
                names[index].clone()
            } else {
                format!("{} - {}", codes[index], names[index])
            }
        })
        .collect()
}

fn flag(value: &Value, field: &str) -> bool {
    number(value, field).unwrap_or_default() != 0
}

fn display(value: &Value, field: &str) -> String {
    plain_text(value.field(field).and_then(Value::text).unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standings_row_shows_the_stock_state_points_and_results() {
        let mut player = TournamentPlayer {
            quit: false,
            name: "gamma".into(),
            state: "Dueling".into(),
            points: 0,
            record: String::new(),
            flag: String::new(),
            history: String::new(),
        };
        assert_eq!(player.summary(), "Dueling · 0 points");
        player.points = 3;
        player.record = "(1-0-0)".into();
        assert_eq!(player.summary(), "Dueling · 3 points · (1-0-0)");
        player.state = " ".into();
        assert_eq!(player.summary(), "3 points · (1-0-0)");
    }

    #[test]
    fn the_tournament_state_counts_time_as_the_stock_screen_does() {
        let received = Instant::now();
        let mut view = TournamentView {
            id: Uuid::nil(),
            name: String::new(),
            mode: String::new(),
            state: "Constructing".into(),
            info: String::new(),
            watching_allowed: false,
            players: Vec::new(),
            pairings: Vec::new(),
            start: None,
            end: None,
            step_elapsed: Some(Duration::from_secs(100)),
            construction_seconds: 600,
            received,
        };
        // Time left while building, counting on from when the view came.
        assert_eq!(
            view.state_line(received + Duration::from_secs(5)),
            "Constructing (0:08:15)"
        );
        view.state = "Dueling".into();
        view.info = "Round 2".into();
        assert_eq!(view.state_line(received), "Dueling (0:01:40), Round 2");
        view.state = "Finished".into();
        view.info.clear();
        assert_eq!(view.state_line(received), "Finished");
    }

    #[test]
    fn the_last_tournament_form_returns_while_the_server_offers_it() {
        let mode = |name: &str, boosters| TournamentMode {
            name: name.into(),
            min_seats: 2,
            max_seats: 16,
            boosters,
            limited: true,
            draft: false,
            cube: false,
            jumpstart: false,
            elimination: true,
            pool: None,
        };
        let snapshot = LobbySnapshot {
            tables: Vec::new(),
            game_modes: Vec::new(),
            tournament_modes: vec![
                mode("Booster Draft Elimination", 3),
                mode("Sealed Elimination", 6),
            ],
            cubes: vec!["MTGO Vintage Cube".into()],
            deck_formats: Vec::new(),
            computer_kinds: vec![ComputerKind::Mad],
            draft_bot_available: false,
            test_mode: false,
        };
        let defaults = || TournamentOptions {
            name: String::new(),
            mode: mode("Booster Draft Elimination", 3),
            seats: 4,
            password: String::new(),
            rounds: 2,
            match_rules: crate::lobby::MatchOptions {
                name: String::new(),
                game_mode: "Two Player Duel".into(),
                deck_format: "Limited".into(),
                seats: 2,
                password: String::new(),
                attack: crate::lobby::Attack::Multiple,
                range: crate::lobby::Range::All,
                wins: 2,
                spectators: true,
                rollbacks: true,
                rules: crate::lobby::MatchRules::default(),
                computers: Vec::new(),
            },
            packs: vec!["DOM".into(); 3],
            pool: Vec::new(),
            cube: "MTGO Vintage Cube".into(),
            cube_deck: None,
            jumpstart_packs: None,
            computers: Vec::new(),
            construction_minutes: 10,
            timing: DraftTiming::Regular,
            single_game: false,
        };
        let mut sealed = defaults();
        sealed.mode = mode("Sealed Elimination", 6);
        sealed.name = "seal".into();
        sealed.seats = 2;
        sealed.packs = vec!["M19".into(); 6];
        sealed.computers = vec![TournamentComputer {
            kind: ComputerKind::Mad,
            skill: 2,
        }];
        sealed.timing = DraftTiming::Professional;
        let draft = TournamentDraft::new(&sealed);
        let saved: TournamentDraft =
            serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
        assert_eq!(saved, draft);
        let restored = saved
            .apply(&snapshot, defaults())
            .expect("Sealed is offered");
        assert_eq!(restored.mode.name, "Sealed Elimination");
        assert_eq!((restored.name.as_str(), restored.seats), ("seal", 2));
        assert_eq!(restored.packs, vec!["M19".to_owned(); 6]);
        assert_eq!(restored.computers.len(), 1);
        assert!(restored.timing == DraftTiming::Professional);
        assert!(restored.password.is_empty());
        let gone = TournamentDraft {
            mode: "Retired Mode".into(),
            ..draft
        };
        assert!(gone.apply(&snapshot, defaults()).is_none());
        // Play as single game: kept with the form, and checked as stock checks it.
        let mut single = defaults();
        single.single_game = true;
        single.name = "one game".into();
        single.pool = vec!["DOM".into()];
        let restored = TournamentDraft::new(&single)
            .apply(&snapshot, defaults())
            .unwrap();
        assert!(restored.single_game);
        single.seats = 8;
        single.computers = vec![
            TournamentComputer {
                kind: ComputerKind::DraftBot,
                skill: 2,
            };
            2
        ];
        assert_eq!(single.single_game_players(), 6, "draft bots don't play");
        // A booster draft, where the server offers draft bots.
        single.mode.draft = true;
        let snapshot = LobbySnapshot {
            tournament_modes: vec![single.mode.clone()],
            draft_bot_available: true,
            ..snapshot
        };
        snapshot.validate_tournament(&single, None).unwrap();
        single.computers.pop();
        assert_eq!(
            snapshot
                .validate_tournament(&single, None)
                .unwrap_err()
                .to_string(),
            "Warning, in single game mode you can choose 6 human/ai players but selected 7"
        );
        assert_eq!(TournamentOptions::fewest_rounds(4), 2);
        assert_eq!(TournamentOptions::fewest_rounds(5), 3);
    }

    #[test]
    fn random_drafts_send_their_pool_as_the_stock_dialog_does() {
        let all = pool_sets();
        assert!(all.len() > 150, "XMage's sets with boosters: {}", all.len());
        assert!(all.iter().any(|(code, _)| code == "DOM"));
        assert!(
            !all.iter().any(|(code, _)| code == "MDC"),
            "a Commander set has no boosters"
        );
        let options = |pool, seats, sets: usize| TournamentOptions {
            mode: TournamentMode {
                name: "Random".into(),
                min_seats: 2,
                max_seats: 16,
                boosters: 3,
                limited: true,
                draft: true,
                cube: false,
                jumpstart: false,
                elimination: true,
                pool: Some(pool),
            },
            seats,
            pool: all
                .iter()
                .take(sets)
                .map(|(code, _)| code.clone())
                .collect(),
            ..TournamentOptions {
                name: String::new(),
                mode: TournamentMode {
                    name: String::new(),
                    min_seats: 2,
                    max_seats: 2,
                    boosters: 3,
                    limited: true,
                    draft: true,
                    cube: false,
                    jumpstart: false,
                    elimination: true,
                    pool: None,
                },
                seats: 2,
                password: String::new(),
                rounds: 2,
                match_rules: crate::lobby::MatchOptions {
                    name: String::new(),
                    game_mode: String::new(),
                    deck_format: String::new(),
                    seats: 2,
                    password: String::new(),
                    attack: crate::lobby::Attack::Multiple,
                    range: crate::lobby::Range::All,
                    wins: 1,
                    spectators: true,
                    rollbacks: true,
                    rules: crate::lobby::MatchRules::default(),
                    computers: Vec::new(),
                },
                packs: Vec::new(),
                pool: Vec::new(),
                cube: String::new(),
                cube_deck: None,
                jumpstart_packs: None,
                computers: Vec::new(),
                construction_minutes: 10,
                timing: DraftTiming::Regular,
                single_game: false,
            }
        };
        let random = options(Pool::Random, 4, 40).pool_packs().unwrap();
        assert_eq!(random.len(), 12, "three sets a player");
        assert!(
            random
                .iter()
                .all(|code| all.iter().any(|(known, _)| known == code))
        );
        assert_eq!(options(Pool::Random, 4, 5).pool_packs().unwrap().len(), 5);
        assert_eq!(
            options(Pool::RichMan, 4, 50).pool_packs().unwrap().len(),
            36
        );
        assert_eq!(
            options(Pool::Reshuffled, 4, 50).pool_packs().unwrap().len(),
            50,
            "every set of the pool"
        );
        let mut plain = options(Pool::Random, 2, 3);
        plain.mode.pool = None;
        assert_eq!(plain.pool_packs(), None);
    }

    #[test]
    fn a_rejoin_offer_is_the_pool_plus_basics_only() -> Result<()> {
        let pool = Deck::parse("NAME:P\nSB: 1 [DOM:143] Siege-Gang Commander\n", "p")?;
        let rejoin = Deck::parse(
            "NAME:P\n8 [DOM:250] Plains\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "p",
        )?;
        assert!(offer_extends_pool(&rejoin, &pool));
        assert!(offer_extends_pool(&pool, &pool));
        let changed = Deck::parse("NAME:P\n1 [DOM:1] Board the Weatherlight\n", "p")?;
        assert!(
            !offer_extends_pool(&changed, &pool),
            "a different pool is not kept"
        );
        let grown = Deck::parse(
            "NAME:P\n1 [DOM:1] Board the Weatherlight\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "p",
        )?;
        assert!(
            !offer_extends_pool(&grown, &pool),
            "only basics may be added"
        );
        // Taking out a basic added before the restart is fine against the first pool.
        let built = Deck::parse(
            "NAME:P\n7 [DOM:250] Plains\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "p",
        )?;
        assert!(validate_limited_pool(&pool, &built).is_ok());
        let error = validate_limited_pool(&rejoin, &built)
            .unwrap_err()
            .to_string();
        assert!(error.contains("missing 1 × [DOM:250]"), "{error}");
        // XMage's offer names no card: Mountains of another set added before the restart
        // come back as "[ZNR:280]", and one may still be taken out against the first pool.
        let unnamed = Deck::parse(
            "NAME:P\n3 [ZNR:280] [ZNR:280]\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "p",
        )?;
        assert!(offer_extends_pool(&unnamed, &pool));
        let fewer = Deck::parse(
            "NAME:P\n2 [ZNR:280] Mountain\nSB: 1 [DOM:143] Siege-Gang Commander\n",
            "p",
        )?;
        assert!(validate_limited_pool(&pool, &fewer).is_ok());
        Ok(())
    }

    #[test]
    fn pick_suggestions_decode_and_never_stop_a_draft() -> Result<()> {
        let uuid = |id: u128| {
            let id = Uuid::from_u128(id);
            let (most, least) = id.as_u64_pair();
            Value::test_object(
                "java.util.UUID",
                None,
                vec![
                    ("mostSigBits", Value::Integer(most as i64)),
                    ("leastSigBits", Value::Integer(least as i64)),
                ],
                vec![],
            )
        };
        let suggestion = |id, rank| {
            Value::test_object(
                "mage.game.draft.DraftPickSuggest",
                None,
                vec![
                    ("cardId", uuid(id)),
                    ("rank", Value::Integer(rank)),
                    ("source", Value::Text("AI".into())),
                    ("info", Value::Null),
                ],
                vec![],
            )
        };
        let empty_map = || {
            Value::test_object(
                "java.util.LinkedHashMap",
                Some("java.util.HashMap"),
                vec![],
                vec![],
            )
        };
        let view = |suggests: Value| {
            Value::test_object(
                "mage.view.DraftPickView",
                None,
                vec![
                    ("booster", empty_map()),
                    ("picks", empty_map()),
                    ("picking", Value::Integer(1)),
                    ("timeout", Value::Integer(40)),
                    ("pickSuggests", suggests),
                ],
                vec![],
            )
        };
        let list = Value::test_object(
            "java.util.ArrayList",
            None,
            vec![("size", Value::Integer(2))],
            vec![suggestion(7, 1), suggestion(9, 2)],
        );
        let pick = DraftPick::decode(&view(list))?;
        assert_eq!(
            pick.suggestions,
            [
                PickSuggestion {
                    card: Uuid::from_u128(7),
                    rank: 1,
                    source: "AI".into(),
                    info: String::new(),
                },
                PickSuggestion {
                    card: Uuid::from_u128(9),
                    rank: 2,
                    source: "AI".into(),
                    info: String::new(),
                },
            ]
        );
        let odd = DraftPick::decode(&view(Value::Text("unexpected".into())))?;
        assert!(odd.suggestions.is_empty(), "an odd shape is ignored");
        assert!(
            DraftPick::decode(&view(Value::Null))?
                .suggestions
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn jumpstart_import_preserves_printings_and_drops_empty_packs() -> Result<()> {
        let packs = JumpstartPacks::parse(
            "\u{feff}# themes\r\n\r\n20 DOM 250 Plains\r\n\r\n# comment\r\n\r\n20 DOM 14 Dauntless Bodyguard\r\n\r\n",
        )?;
        assert_eq!(packs.count, 2);
        assert_eq!(
            packs.text,
            "20 DOM 250 Plains\n\n20 DOM 14 Dauntless Bodyguard"
        );
        Ok(())
    }

    #[test]
    fn jumpstart_import_reports_invalid_entries_and_empty_files() {
        for line in ["20 DOM 250", "0 DOM 250 Plains", "20 DOM  250 Plains"] {
            let error = JumpstartPacks::parse(&format!("# comment\n{line}"))
                .err()
                .unwrap();
            assert!(error.to_string().contains("line 2"));
        }
        assert!(JumpstartPacks::parse("# comment\n\n").is_err());
        assert!(JumpstartPacks::parse("1001 DOM 250 Plains").is_err());
        assert!(JumpstartPacks::parse(&"🦀".repeat(150_001)).is_err());
    }

    #[test]
    fn limited_decks_keep_printing_counts_and_allow_added_basics() -> Result<()> {
        let mut original = Deck::new("Pool".into());
        let spell = Entry {
            set_code: "DOM".into(),
            number: "14".into(),
            name: "Dauntless Bodyguard".into(),
            quantity: 2,
        };
        let plains = Entry {
            set_code: "DOM".into(),
            number: "250".into(),
            name: "Plains".into(),
            quantity: 17,
        };
        original.add_printing(Zone::Sideboard, spell.clone())?;
        let mut legal = original.clone();
        legal.move_copy(Zone::Sideboard, 0)?;
        legal.add_printing(Zone::Main, plains.clone())?;
        validate_limited_pool(&original, &legal)?;

        let mut extra_spell = legal.clone();
        extra_spell.add_printing(Zone::Main, spell)?;
        assert!(validate_limited_pool(&original, &extra_spell).is_err());
        // Basics of any set and art, in the deck or the sideboard, as the Lands dialog adds them
        // and XMage takes them (seen on 2026-12-09: 20 DOM Swamps of other arts refused).
        let mut basics = legal.clone();
        basics.add_printing(Zone::Sideboard, plains)?;
        for (set, number, name) in [("DOM", "259", "Swamp"), ("M21", "272", "Mountain")] {
            basics.add_printing(
                Zone::Main,
                Entry {
                    set_code: set.into(),
                    number: number.into(),
                    name: name.into(),
                    quantity: 20,
                },
            )?;
        }
        validate_limited_pool(&original, &basics)?;
        // Not Wastes nor snow basics, as XMage's rule 7.2 note says.
        let mut snow = legal.clone();
        snow.add_printing(
            Zone::Main,
            Entry {
                set_code: "KHM".into(),
                number: "285".into(),
                name: "Snow-Covered Forest".into(),
                quantity: 1,
            },
        )?;
        let error = validate_limited_pool(&original, &snow)
            .unwrap_err()
            .to_string();
        assert!(error.contains("[KHM:285]"), "{error}");
        legal.section_mut(Zone::Sideboard).set_quantity(0, 0);
        assert!(validate_limited_pool(&original, &legal).is_err());
        Ok(())
    }
}
