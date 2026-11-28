//! Popular decks to start from: the most played archetypes across the constructed formats, each
//! with a recent winning list, copied once from MTGTop8's metagame pages into
//! `data/popular-decks.json` and kept with the client, as a helper for players starting out or
//! trying a new kind of deck. They are not fetched again; the file says when and how they were
//! chosen, and each deck links to the event its list comes from.
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct PopularDecks {
    /// The day the metagame was read.
    pub measured: String,
    /// How the decks were chosen and where the lists come from.
    pub note: String,
    pub decks: Vec<PopularDeck>,
}

#[derive(Debug, Deserialize)]
pub struct PopularDeck {
    /// The list's own name, as its player registered it.
    pub name: String,
    /// The archetype MTGTop8 counts it under.
    pub archetype: String,
    pub format: String,
    /// Aggro, Control or Combo, as MTGTop8 groups the archetype.
    pub style: String,
    /// The archetype's share of its format's metagame, in per cent.
    pub share: f32,
    /// The colours its spells are cast in, as WUBRG letters.
    pub colours: String,
    /// How the deck plays, for a newcomer.
    pub about: String,
    pub event: String,
    pub place: String,
    pub date: String,
    /// The list's page on MTGTop8.
    pub source: String,
    /// The list in MTGO's text format, a line each, with "Sideboard" before the sideboard.
    pub list: Vec<String>,
}

impl PopularDeck {
    /// The list as MTGO text, for the deck list import.
    pub fn text(&self) -> String {
        self.list.join("\n")
    }

    /// "1st place" from the event's placing ("1", "2", "3-4", "5-8").
    pub fn placing(&self) -> String {
        match self.place.as_str() {
            "1" => "1st place".to_owned(),
            "2" => "2nd place".to_owned(),
            other => format!("Top {}", other.rsplit('-').next().unwrap_or(other)),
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
        _ => "",
    }
}

const DATA: &str = include_str!("../data/popular-decks.json");

/// The decks kept with the client, most played first.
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
        assert!(
            (20..=30).contains(&decks.decks.len()),
            "between 20 and 30 decks, as asked"
        );
        let formats: Vec<&str> = crate::legality::FORMATS
            .iter()
            .map(|format| format.name)
            .chain(["Premodern"])
            .collect();
        for deck in &decks.decks {
            assert!(formats.contains(&deck.format.as_str()), "{}", deck.format);
            assert!(!style_hint(&deck.style).is_empty(), "{}", deck.style);
            assert!(!deck.about.is_empty() && !deck.colours.is_empty());
            assert!(deck.source.starts_with("https://www.mtgtop8.com/"));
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
            assert!(count(false) >= 60, "{}: {} main", deck.name, count(false));
            assert!(
                count(true) <= 15,
                "{}: {} sideboard",
                deck.name,
                count(true)
            );
        }
        assert!(
            decks
                .decks
                .windows(2)
                .all(|pair| pair[0].share >= pair[1].share),
            "most played first"
        );
    }

    #[test]
    fn placings_read_as_words() {
        let deck = |place: &str| PopularDeck {
            name: String::new(),
            archetype: String::new(),
            format: String::new(),
            style: String::new(),
            share: 0.0,
            colours: String::new(),
            about: String::new(),
            event: String::new(),
            place: place.to_owned(),
            date: String::new(),
            source: String::new(),
            list: Vec::new(),
        };
        assert_eq!(deck("1").placing(), "1st place");
        assert_eq!(deck("2").placing(), "2nd place");
        assert_eq!(deck("5-8").placing(), "Top 8");
    }
}
