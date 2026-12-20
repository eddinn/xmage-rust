//! XMage 1.4.63-V2's own card properties and format pools, generated offline by
//! tools/xmage-cards. Scryfall supplies the printings and remains the fallback for new names.
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Card {
    pub legal: BTreeMap<String, String>,
    pub sets: Vec<String>,
    pub identity: String,
    pub rules: Vec<String>,
    pub x: bool,
}

pub fn find(name: &str) -> Option<&'static Card> {
    static CARDS: OnceLock<HashMap<String, Card>> = OnceLock::new();
    let cards = CARDS.get_or_init(|| {
        let bytes = include_bytes!("../data/xmage-rules.json.gz");
        serde_json::from_reader(GzDecoder::new(&bytes[..])).expect("bundled XMage card rules")
    });
    let front = name.split_once(" // ").map_or(name, |(front, _)| front);
    cards.get(name).or_else(|| cards.get(front)).or_else(|| {
        cards
            .get(&crate::deck_list::normal_name(name))
            .or_else(|| cards.get(&crate::deck_list::normal_name(front)))
    })
}

#[test]
fn the_release_includes_restrictions_and_card_abilities() {
    assert_eq!(find("Black Lotus").unwrap().legal["vintage"], "restricted");
    assert_eq!(find("Lightning Bolt").unwrap().legal["historic"], "banned");
    assert!(find("Walking Ballista").unwrap().x);
    assert!(find("Andúril, Flame of the West").is_some());
}
