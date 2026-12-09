//! Boosters for the card selector's Open Booster. The stock selector has XMage's own
//! `ExpansionSet.createBooster` make one, with each set's slots and collation; this client
//! deals one at random from boosters that same code made (`data/xmage-boosters.tsv.gz`,
//! 150 a set, by `tools/xmage-boosters`).
use std::collections::HashMap;
use std::io::Read;

use crate::deck_generator::Random;

/// A booster's cards: each XMage's set code and collector number.
pub type Booster = Vec<(String, String)>;

fn boosters() -> &'static HashMap<String, Vec<Booster>> {
    static BOOSTERS: std::sync::OnceLock<HashMap<String, Vec<Booster>>> =
        std::sync::OnceLock::new();
    BOOSTERS.get_or_init(|| {
        let mut text = String::new();
        let packed: &[u8] = include_bytes!("../data/xmage-boosters.tsv.gz");
        if flate2::read::GzDecoder::new(packed)
            .read_to_string(&mut text)
            .is_err()
        {
            return HashMap::new();
        }
        read(&text)
    })
}

fn read(text: &str) -> HashMap<String, Vec<Booster>> {
    let mut sets: HashMap<String, Vec<Booster>> = HashMap::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let Some((code, cards)) = line.split_once('\t') else {
            continue;
        };
        let booster = cards
            .split(' ')
            .filter(|card| !card.is_empty())
            .map(|card| match card.split_once(':') {
                Some((set, number)) => (set.to_owned(), number.to_owned()),
                None => (code.to_owned(), card.to_owned()),
            })
            .collect();
        sets.entry(code.to_lowercase()).or_default().push(booster);
    }
    sets
}

/// A booster of the set, chosen at random, or none when XMage makes none of it.
pub fn open(set: &str, random: &mut Random) -> Option<&'static Booster> {
    let made = boosters().get(&set.to_lowercase())?;
    made.get(random.below(made.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_boosters_read_and_deal() {
        let parsed = read("# header\nVIS\t14 62 MIR:120\nVIS\t1 2\n");
        assert_eq!(
            parsed["vis"][0],
            [
                ("VIS".to_owned(), "14".to_owned()),
                ("VIS".to_owned(), "62".to_owned()),
                ("MIR".to_owned(), "120".to_owned())
            ]
        );
        assert_eq!(parsed["vis"].len(), 2);
        // The bundled file: every XMage set with boosters but its Star Wars set, 150 each.
        let sets = boosters();
        assert_eq!(sets.len(), 185);
        assert!(sets.values().all(|made| made.len() == 150));
        let mut random = Random::seeded(7);
        assert!(open("KTK", &mut random).is_some() && open("sws", &mut random).is_none());
        let booster = open("ktk", &mut random).expect("a Khans booster");
        assert!(booster.len() >= 14, "{booster:?}");
    }
}
