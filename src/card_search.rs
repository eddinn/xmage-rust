//! The catalogue's card search, as you type: one row per card, ranked by how its name matches
//! what you typed. An exact name comes first, then names that start with it, then names with
//! every word you typed as a whole word or the start of one, then names with your words inside
//! words; cards that match only by set or type come last. Accents, case and punctuation don't
//! count ("urzas mine" finds Urza's Mine, "lim dul" Lim-Dûl). When no name matches exactly,
//! close names count: one wrong letter in a word of four letters or more, two in one of eight
//! or more ("lightening bolt" finds Lightning Bolt). The filters narrow the names first.
use std::collections::HashMap;

use anyhow::Result;

use crate::catalogue::{CardName, PAGE_SIZE, Printing, SearchFilter, Store};

/// A card in the results: the printing the row shows, and how many printings the card has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardRow {
    pub printing: Printing,
    pub printings: usize,
}

struct Entry {
    name: String,
    token: bool,
    plain: String,
    words: Vec<String>,
    /// The card's sets and type, plain, for matches beyond the name.
    other: String,
    printings: usize,
}

/// Fewer exact matches than this, and close names are looked for too.
const FUZZY_BELOW: usize = 10;

/// The names a filter lets through, by name and whether each is a token, with the lowest
/// collector number among them in a browsed set.
type Allowed = HashMap<(String, bool), i64>;

#[derive(Default)]
pub struct CardSearch {
    /// The name index and the catalogue size it was built for.
    index: Option<(usize, Vec<Entry>)>,
    /// The names the filter lets through (with their lowest collector number in a browsed
    /// set), for the filter they were read for.
    filtered: Option<(SearchFilter, Option<Allowed>)>,
}

impl CardSearch {
    /// Forgets the index, as after a catalogue refresh.
    pub fn reset(&mut self) {
        self.index = None;
        self.filtered = None;
    }

    /// A page of cards for what was typed and the filter, and whether a next page exists.
    pub fn search(
        &mut self,
        store: &Store,
        query: &str,
        filter: &SearchFilter,
        page: usize,
    ) -> Result<(Vec<CardRow>, bool)> {
        let count = store.count()?;
        if self.index.as_ref().is_none_or(|(built, _)| *built != count) {
            let entries = store.card_name_index()?.into_iter().map(entry).collect();
            self.index = Some((count, entries));
            self.filtered = None;
        }
        if self
            .filtered
            .as_ref()
            .is_none_or(|(read, _)| read != filter)
        {
            self.filtered = Some((filter.clone(), store.names_for_filter(filter)?));
        }
        let (Some((_, entries)), Some((_, allowed))) = (&self.index, &self.filtered) else {
            return Ok((Vec::new(), false));
        };
        let allowed = allowed.as_ref();
        let passes = |entry: &Entry| {
            allowed.is_none_or(|names| names.contains_key(&(entry.name.clone(), entry.token)))
        };
        let query = plain(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut ranked: Vec<(i64, &Entry)> = Vec::new();
        if words.is_empty() {
            for entry in entries.iter().filter(|entry| passes(entry)) {
                // Browsing a set goes in collector-number order, as the stock viewer does.
                let order = match (&filter.set, allowed) {
                    (Some(_), Some(names)) => -names
                        .get(&(entry.name.clone(), entry.token))
                        .copied()
                        .unwrap_or(0),
                    _ => 0,
                };
                ranked.push((order, entry));
            }
        } else {
            for entry in entries.iter().filter(|entry| passes(entry)) {
                if let Some(score) = score(entry, &query, &words, false) {
                    ranked.push((score, entry));
                }
            }
            if ranked.len() < FUZZY_BELOW {
                for entry in entries.iter().filter(|entry| passes(entry)) {
                    if score(entry, &query, &words, false).is_none()
                        && let Some(score) = score(entry, &query, &words, true)
                    {
                        ranked.push((score, entry));
                    }
                }
            }
        }
        ranked.sort_by(|(a, first), (b, second)| {
            b.cmp(a).then_with(|| {
                first
                    .name
                    .to_lowercase()
                    .cmp(&second.name.to_lowercase())
                    .then(first.token.cmp(&second.token))
            })
        });
        let start = page * PAGE_SIZE;
        let has_next = ranked.len() > start + PAGE_SIZE;
        let mut rows = Vec::new();
        for (_, entry) in ranked.iter().skip(start).take(PAGE_SIZE) {
            if let Some(printing) =
                store.row_printing(&entry.name, entry.token, filter.set.as_deref())?
            {
                rows.push(CardRow {
                    printing,
                    printings: entry.printings,
                });
            }
        }
        Ok((rows, has_next))
    }
}

fn entry(card: CardName) -> Entry {
    let plain_name = plain(&card.name);
    Entry {
        words: plain_name.split_whitespace().map(str::to_owned).collect(),
        plain: plain_name,
        other: plain(&format!("{} {}", card.type_line, card.sets)),
        name: card.name,
        token: card.token,
        printings: card.printings,
    }
}

/// Lower case, without accents or punctuation: apostrophes and commas vanish, dashes and
/// slashes part words.
pub fn plain(text: &str) -> String {
    let folded = crate::deck_list::normal_name(text).to_lowercase();
    let mut out = String::with_capacity(folded.len());
    for character in folded.chars() {
        if character.is_alphanumeric() {
            out.push(character);
        } else if character.is_whitespace() || matches!(character, '-' | '/' | '_' | ':') {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How well a card matches the typed words, or none. Without `fuzzy`, only names and sets or
/// types that hold the words; with it, names with every word within a typo or two.
fn score(entry: &Entry, query: &str, words: &[&str], fuzzy: bool) -> Option<i64> {
    // Shorter names first among equals, so "Urza" puts "Urza's Mine" before longer names.
    let short = -(entry.plain.len() as i64);
    if !fuzzy {
        if entry.plain == query {
            return Some(10_000);
        }
        if entry.plain.starts_with(query) {
            return Some(9_000 + short);
        }
        let whole = |word: &str| entry.words.iter().any(|name| name == word);
        let start = |word: &str| entry.words.iter().any(|name| name.starts_with(word));
        if words.iter().all(|word| whole(word) || start(word)) {
            let exact = words.iter().filter(|word| whole(word)).count() as i64;
            return Some(8_000 + exact * 100 + short);
        }
        if words.iter().all(|word| entry.plain.contains(word)) {
            return Some(6_000 + short);
        }
        // Words in the name or the card's sets and type; only set or type last.
        if words
            .iter()
            .all(|word| entry.plain.contains(word) || entry.other.contains(word))
        {
            let named = words
                .iter()
                .filter(|word| entry.plain.contains(*word))
                .count() as i64;
            return Some(if named > 0 { 3_000 } else { 1_000 } + named * 100 + short);
        }
        return None;
    }
    let mut distance = 0;
    for word in words {
        let allowed = match word.chars().count() {
            0..4 => 0,
            4..8 => 1,
            _ => 2,
        };
        let best = entry
            .words
            .iter()
            .map(|name| {
                // A word typed partway counts against the start of a name word.
                let start: String = name.chars().take(word.chars().count()).collect();
                edit_distance(word, name).min(edit_distance(word, &start) + 1)
            })
            .min()?;
        if best > allowed {
            return None;
        }
        distance += best;
    }
    Some(5_000 - distance as i64 * 200 + short)
}

/// The number of single-letter edits from one word to the other, a swap of two letters next to
/// each other counting as one ("blot" for "bolt").
fn edit_distance(first: &str, second: &str) -> usize {
    let a: Vec<char> = first.chars().collect();
    let b: Vec<char> = second.chars().collect();
    let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in table.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in table[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (table[i - 1][j] + 1)
                .min(table[i][j - 1] + 1)
                .min(table[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(table[i - 2][j - 2] + 1);
            }
            table[i][j] = best;
        }
    }
    table[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, sets: &str) -> Entry {
        entry(CardName {
            name: name.to_owned(),
            token: false,
            type_line: "Land".to_owned(),
            sets: sets.to_owned(),
            printings: 1,
        })
    }

    fn rank<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a str> {
        let query = plain(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut ranked: Vec<(i64, &Entry)> = entries
            .iter()
            .filter_map(|entry| score(entry, &query, &words, false).map(|score| (score, entry)))
            .collect();
        if ranked.len() < FUZZY_BELOW {
            for entry in entries {
                if score(entry, &query, &words, false).is_none()
                    && let Some(score) = score(entry, &query, &words, true)
                {
                    ranked.push((score, entry));
                }
            }
        }
        ranked.sort_by(|(a, first), (b, second)| b.cmp(a).then(first.name.cmp(&second.name)));
        ranked
            .into_iter()
            .map(|(_, entry)| entry.name.as_str())
            .collect()
    }

    #[test]
    fn names_come_first_and_typos_are_forgiven() {
        let entries = [
            card("Urza's Mine", "usg urza's saga"),
            card("Urza, Lord High Artificer", "mh1 modern horizons"),
            card("Jasmine Seer", "uds urza's destiny"),
            card("About Face", "uds urza's destiny"),
            card("Lightning Bolt", "m10 magic 2010"),
            card("Lim-Dûl the Necromancer", "csp coldsnap"),
        ];
        let urza = rank(&entries, "Urza");
        assert_eq!(&urza[..2], ["Urza's Mine", "Urza, Lord High Artificer"]);
        assert!(
            urza.contains(&"About Face"),
            "cards of Urza's sets come last"
        );
        assert_eq!(rank(&entries, "Urza mine")[0], "Urza's Mine");
        assert_eq!(
            rank(&entries, "urzas mine")[0],
            "Urza's Mine",
            "the apostrophe doesn't count"
        );
        assert_eq!(rank(&entries, "lim dul")[0], "Lim-Dûl the Necromancer");
        assert_eq!(
            rank(&entries, "lightening bolt"),
            ["Lightning Bolt"],
            "a typo"
        );
        assert_eq!(rank(&entries, "lighning blot"), ["Lightning Bolt"]);
        assert!(rank(&entries, "zzzz").is_empty());
        assert_eq!(rank(&entries, "lightning bolt")[0], "Lightning Bolt");
    }

    #[test]
    fn plain_text_drops_accents_and_punctuation() {
        assert_eq!(plain("Urza's Mine"), "urzas mine");
        assert_eq!(plain("Lim-Dûl, the Necromancer"), "lim dul the necromancer");
        assert_eq!(plain("  Fire // Ice "), "fire ice");
        assert_eq!(edit_distance("lightening", "lightning"), 1);
        assert_eq!(edit_distance("blot", "bolt"), 1, "a swap is one edit");
    }
}
