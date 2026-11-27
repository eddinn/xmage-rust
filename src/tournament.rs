use anyhow::{Context, Result, ensure};
use uuid::Uuid;

use crate::deck::{Deck, Entry, Zone};
use crate::game::plain_text;
use crate::java::Value;
use crate::lobby::MatchOptions;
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
    pub elimination: bool,
    pub custom_boosters: bool,
}

impl TournamentMode {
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
            elimination: flag(value, "elimination"),
            custom_boosters: ["random", "reshuffled", "richMan", "jumpstart"]
                .into_iter()
                .any(|field| flag(value, field)),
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
    pub cube: String,
    pub construction_minutes: i32,
    pub timing: DraftTiming,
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

#[derive(Clone, Debug)]
pub struct DraftPick {
    pub booster: Vec<DraftCard>,
    pub picks: Vec<DraftCard>,
    pub seconds: u32,
    pub picking: bool,
}

#[derive(Clone, Debug)]
pub struct DraftProgress {
    pub id: Uuid,
    pub position: (i64, i64),
    pub sets: Vec<String>,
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
            sets: strings("setNames")?,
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
        })
    }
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

pub fn validate_limited_pool(original: &Deck, candidate: &Deck) -> Result<()> {
    let original = original.pool();
    let candidate_counts = candidate.pool();
    ensure!(
        original
            .iter()
            .all(|(key, count)| candidate_counts.get(key).unwrap_or(&0) >= count),
        "keep all cards from the original pool in your main deck or sideboard"
    );
    for (key @ (set, number), copies) in &candidate_counts {
        let supplied = original.get(key).copied().unwrap_or(0);
        if *copies > supplied {
            ensure!(
                set == "DOM"
                    && BASICS.iter().any(|(_, basic)| basic == number)
                    && candidate.count_printing(Zone::Sideboard, set, number) <= supplied,
                "only the five basic lands may be added to the main deck"
            );
        }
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
}

#[derive(Debug)]
pub struct TournamentPlayer {
    pub name: String,
    pub state: String,
    pub points: i64,
    pub record: String,
}

#[derive(Debug)]
pub struct Pairing {
    pub round: i64,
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
                    name: display(entry, "name"),
                    state: display(entry, "state"),
                    points: number(entry, "points")?,
                    record: display(entry, "results"),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut pairings = Vec::new();
        for round in value.field("rounds")?.list_items()? {
            for game in round.field("games")?.list_items()? {
                pairings.push(Pairing {
                    round: number(game, "roundNum")?,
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
    fn limited_decks_keep_printing_counts_and_allow_added_main_deck_basics() -> Result<()> {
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
        let mut extra_sideboard = legal.clone();
        extra_sideboard.add_printing(Zone::Sideboard, plains)?;
        assert!(validate_limited_pool(&original, &extra_sideboard).is_err());
        legal.section_mut(Zone::Sideboard).set_quantity(0, 0);
        assert!(validate_limited_pool(&original, &legal).is_err());
        Ok(())
    }
}
