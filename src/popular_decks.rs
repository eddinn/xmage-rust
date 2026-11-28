//! Popular decks to start from, kept with the client in `data/popular-decks.json` as a helper
//! for players starting out or trying a new kind of deck. They were copied once and are not
//! fetched again:
//!
//! - the most played archetypes of the constructed formats on MTGTop8's metagame pages, each
//!   with a recent winning list;
//! - Historic's most played archetypes at Wizards' Arena Championship 12 (magic.gg), with
//!   Arena-only cards replaced by their printed originals;
//! - the most played commanders of MTGTop8's last two weeks of Duel Commander and cEDH events;
//! - Wizards' Commander precons of the last year that XMage can play (lists from MTGJSON).
//!
//! The file says when and how they were chosen, and each deck links to where its list comes
//! from.
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct PopularDecks {
    /// The day the decks were read.
    pub measured: String,
    /// How the decks were chosen and where the lists come from.
    pub note: String,
    pub decks: Vec<PopularDeck>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A list that did well in a tournament, from an archetype many players play.
    #[default]
    Tournament,
    /// A ready-made Commander deck from Wizards.
    Precon,
}

#[derive(Debug, Deserialize)]
pub struct PopularDeck {
    /// The list's own name, as its player registered it, or the precon's name.
    pub name: String,
    /// The archetype its source counts it under, or the precon's commander.
    pub archetype: String,
    pub format: String,
    /// Aggro, Control or Combo, as MTGTop8 groups the archetype; Commander for a tournament
    /// Commander deck; Precon for a precon.
    pub style: String,
    #[serde(default)]
    pub kind: Kind,
    /// The archetype's share of its format's tournament decks, in per cent.
    #[serde(default)]
    pub share: Option<f32>,
    /// The colours its spells are cast in, as WUBRG letters.
    pub colours: String,
    /// How the deck plays, for a newcomer.
    pub about: String,
    /// The event the list comes from, or the precon's product.
    pub event: String,
    /// Its placing there ("1", "3-4"), when the source gives one.
    #[serde(default)]
    pub place: String,
    pub date: String,
    /// The list's page at its source.
    pub source: String,
    #[serde(default = "mtgtop8")]
    pub source_name: String,
    /// The list in MTGO's text format, a line each, with "Sideboard" before the sideboard
    /// (a Commander deck's commander, as XMage keeps it).
    pub list: Vec<String>,
}

fn mtgtop8() -> String {
    "MTGTop8".to_owned()
}

impl PopularDeck {
    /// The list as MTGO text, for the deck list import.
    pub fn text(&self) -> String {
        self.list.join("\n")
    }

    /// "1st place" from the event's placing ("1", "2", "3-4", "5-8"), when it has one.
    pub fn placing(&self) -> Option<String> {
        match self.place.as_str() {
            "" => None,
            "1" => Some("1st place".to_owned()),
            "2" => Some("2nd place".to_owned()),
            other => Some(format!("Top {}", other.rsplit('-').next().unwrap_or(other))),
        }
    }

    /// The short line under its name in the list.
    pub fn label(&self) -> String {
        match (self.kind, self.share) {
            (Kind::Precon, _) => format!("{} · Wizards precon", self.format),
            (Kind::Tournament, Some(share)) => {
                format!("{} · {} · {share} %", self.format, self.style)
            }
            (Kind::Tournament, None) => format!("{} · {}", self.format, self.style),
        }
    }

    /// Where it stands, for its details.
    pub fn standing(&self) -> String {
        let counted = if self.archetype == self.name {
            String::new()
        } else {
            format!(", counted as {}", self.archetype)
        };
        match (self.kind, self.share) {
            (Kind::Precon, _) => format!(
                "{} · Wizards' ready-made deck, released {}",
                self.format, self.date
            ),
            (Kind::Tournament, Some(share)) => format!(
                "{} · {} · {share} % of {}'s tournament decks{counted}",
                self.format, self.style, self.format
            ),
            (Kind::Tournament, None) => format!("{} · {}{counted}", self.format, self.style),
        }
    }

    /// Where the list was played or comes from.
    pub fn origin(&self) -> String {
        match self.placing() {
            Some(placing) => format!("{placing}, {}, {}.", self.event, self.date),
            None => format!("{}, {}.", self.event, self.date),
        }
    }
}

/// What each style of deck does, for a newcomer choosing one.
pub fn style_hint(style: &str) -> &'static str {
    match style {
        "Aggro" => {
            "Aggro decks attack from the first turns and try to win before the opponent sets up."
        }
        "Control" => "Control decks answer the opponent's cards one by one and win late.",
        "Combo" => {
            "Combo decks put two or more cards together to win at once; read each card first."
        }
        "Commander" => {
            "A Commander deck: one legendary commander, which you can cast from the command \
             zone, and 99 other cards, one of each."
        }
        "Precon" => {
            "A precon is a deck Wizards sells ready to play: a good first Commander deck, made \
             to be fair at a casual table."
        }
        _ => "",
    }
}

const DATA: &str = include_str!("../data/popular-decks.json");

/// The decks kept with the client: tournament decks most played first, then the precons,
/// newest first.
pub fn all() -> &'static PopularDecks {
    static DECKS: OnceLock<PopularDecks> = OnceLock::new();
    DECKS.get_or_init(|| {
        serde_json::from_str(DATA).unwrap_or_else(|error| PopularDecks {
            measured: String::new(),
            note: format!("The popular decks file couldn't be read: {error}"),
            decks: Vec::new(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_list::{self, Format};

    #[test]
    fn the_kept_decks_read_as_whole_lists() {
        let decks = serde_json::from_str::<PopularDecks>(DATA).expect("the file reads");
        let tournament = decks
            .decks
            .iter()
            .filter(|deck| deck.kind == Kind::Tournament)
            .count();
        assert!(
            (20..=40).contains(&tournament),
            "{tournament} tournament decks"
        );
        assert!(decks.decks.iter().any(|deck| deck.kind == Kind::Precon));
        let formats: Vec<&str> = crate::legality::FORMATS
            .iter()
            .map(|format| format.name)
            .chain(["Premodern", "Duel Commander", "cEDH"])
            .collect();
        for deck in &decks.decks {
            assert!(formats.contains(&deck.format.as_str()), "{}", deck.format);
            assert!(!style_hint(&deck.style).is_empty(), "{}", deck.style);
            assert!(!deck.about.is_empty() && !deck.colours.is_empty());
            assert!(deck.source.starts_with("https://"), "{}", deck.source);
            assert_eq!(deck.share.is_some(), deck.kind == Kind::Tournament);
            let list = deck_list::parse(&deck.text(), Format::Text);
            assert!(
                list.problems.is_empty(),
                "{}: {:?}",
                deck.name,
                list.problems
            );
            let count = |sideboard: bool| -> u32 {
                list.cards
                    .iter()
                    .filter(|card| card.sideboard == sideboard)
                    .map(|card| u32::from(card.quantity))
                    .sum()
            };
            let commander = deck.style == "Commander" || deck.kind == Kind::Precon;
            if commander {
                assert_eq!(
                    count(false) + count(true),
                    100,
                    "{}: a Commander deck has 100 cards",
                    deck.name
                );
                assert!(
                    (1..=2).contains(&count(true)),
                    "{}: the commander",
                    deck.name
                );
            } else {
                assert!(count(false) >= 60, "{}: {} main", deck.name, count(false));
                assert!(
                    count(true) <= 15,
                    "{}: {} sideboard",
                    deck.name,
                    count(true)
                );
            }
        }
        let shares: Vec<f32> = decks.decks.iter().filter_map(|deck| deck.share).collect();
        assert!(
            shares.windows(2).all(|pair| pair[0] >= pair[1]),
            "most played first"
        );
        let first_precon = decks
            .decks
            .iter()
            .position(|deck| deck.kind == Kind::Precon)
            .unwrap_or(0);
        assert!(
            decks.decks[first_precon..]
                .iter()
                .all(|deck| deck.kind == Kind::Precon),
            "the precons come last"
        );
    }

    #[test]
    fn placings_read_as_words() {
        let deck = |place: &str| PopularDeck {
            name: String::new(),
            archetype: String::new(),
            format: String::new(),
            style: String::new(),
            kind: Kind::Tournament,
            share: None,
            colours: String::new(),
            about: String::new(),
            event: "Event".to_owned(),
            place: place.to_owned(),
            date: "2026-11-28".to_owned(),
            source: String::new(),
            source_name: mtgtop8(),
            list: Vec::new(),
        };
        assert_eq!(deck("1").placing().as_deref(), Some("1st place"));
        assert_eq!(deck("2").placing().as_deref(), Some("2nd place"));
        assert_eq!(deck("5-8").placing().as_deref(), Some("Top 8"));
        assert_eq!(deck("").placing(), None);
        assert_eq!(deck("").origin(), "Event, 2026-11-28.");
    }
}
