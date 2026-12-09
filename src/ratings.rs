//! The draft rating the stock card viewer shows under each card (`MageBook.addCard`:
//! `RateCard.rateCard` of the card): a 17Lands rating where XMage has one for the set, else
//! XMage's estimate from rarity, type and mana cost. This client reads the numbers stock's own
//! code gave (`data/xmage-ratings.tsv.gz`, by `tools/xmage-ratings`).
use std::collections::HashMap;
use std::io::Read;

/// Ratings by lower-case set code, then by XMage's card name.
type Ratings = HashMap<String, HashMap<String, i32>>;

fn ratings() -> &'static Ratings {
    static RATINGS: std::sync::OnceLock<Ratings> = std::sync::OnceLock::new();
    RATINGS.get_or_init(|| {
        let mut text = String::new();
        let packed: &[u8] = include_bytes!("../data/xmage-ratings.tsv.gz");
        if flate2::read::GzDecoder::new(packed)
            .read_to_string(&mut text)
            .is_err()
        {
            return HashMap::new();
        }
        read(&text)
    })
}

fn read(text: &str) -> Ratings {
    let mut sets = Ratings::new();
    let mut current = None;
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let Some(code) = line.strip_prefix('=') {
            current = Some(code.to_lowercase());
            continue;
        }
        let (Some(code), Some((name, rating))) = (&current, line.split_once('\t')) else {
            continue;
        };
        if let Ok(rating) = rating.parse() {
            sets.entry(code.clone())
                .or_default()
                .insert(name.to_owned(), rating);
        }
    }
    sets
}

/// The card's draft rating in the set, as stock shows it, or none when XMage hasn't the card
/// in that set. XMage names a double-faced card by its front face, the catalogue by both.
pub fn rating(set: &str, name: &str) -> Option<i32> {
    let set = ratings().get(&set.to_lowercase())?;
    set.get(name)
        .or_else(|| {
            let front = name.split(" // ").next()?;
            set.get(front)
        })
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_ratings_read_by_set_and_name() {
        let parsed = read("# header\n=NEO\nAkki Ronin\t16\n=LEA\nBlack Lotus\t90\nbad\n");
        assert_eq!(parsed["neo"]["Akki Ronin"], 16);
        assert_eq!(parsed["lea"]["Black Lotus"], 90);
        assert_eq!(parsed["lea"].len(), 1);
        // From the bundled file: a front face, a split card, and a card not in the set.
        assert!(rating("NEO", "Akki Ronin").is_some());
        assert!(rating("neo", "Akki Ronin").is_some());
        assert!(rating("lea", "Akki Ronin").is_none());
        assert!(
            rating("neo", "Boseiju Reaches Skyward // Branch of Boseiju").is_some(),
            "a double-faced card by its front face"
        );
        assert!(ratings().len() > 500);
    }
}
