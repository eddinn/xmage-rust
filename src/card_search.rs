//! The catalogue's card search, as you type: one row per card, ranked by how its name matches
//! what you typed. An exact name comes first, then names that start with it, then names with
//! every word you typed as a whole word or the start of one, then names with your words inside
//! words; cards that match only by set or type come last. Accents, case and punctuation don't
//! count ("urzas mine" finds Urza's Mine, "lim dul" Lim-Dûl). When no name matches exactly,
//! close names count: one wrong letter in a word of four letters or more, two in one of eight
//! or more ("lightening bolt" finds Lightning Bolt). Last come cards whose rules say what you
//! typed, as XMage Nexus searches rules text ("draw a card", "flying"), from three letters on.
//! The filters narrow the names first.
//!
//! As in the stock card selector, the search looks in the names, types and rules as chosen,
//! finds mana symbols such as `{W}` or `{2}{U}` in costs and rules, and text in quotes exactly
//! as typed; and the results can be sorted, and shown in piles, by the stock sorts.
use std::collections::HashMap;

use anyhow::Result;

use crate::card_sort::{PileSort, SortFacts};
use crate::catalogue::{CardName, PAGE_SIZE, Printing, SearchFilter, Store};

/// A card in the results: the printing the row shows, how many printings the card has, and
/// its pile when the results are sorted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardRow {
    pub printing: Printing,
    pub printings: usize,
    pub pile: Option<String>,
}

/// Where the search looks, as the stock selector's Names, Types and Rules boxes choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchIn {
    pub names: bool,
    pub types: bool,
    pub rules: bool,
}

impl Default for SearchIn {
    fn default() -> Self {
        Self {
            names: true,
            types: true,
            rules: true,
        }
    }
}

/// A page of results, whether a next page exists, and how many cards match in all.
pub struct Results {
    pub rows: Vec<CardRow>,
    pub has_next: bool,
    pub total: usize,
}

/// A card's pile under a stock sort: its order and its name.
type Pile = (u32, String);
/// A matching card with its score.
type Ranked<'a> = (i64, &'a Entry);

/// What was typed, taken apart: text in quotes, mana symbols, and the words to rank by.
#[derive(Debug, Default, PartialEq, Eq)]
struct Query {
    exact: Vec<String>,
    symbols: Vec<String>,
    words: String,
}

fn parse_query(text: &str) -> Query {
    let mut query = Query::default();
    let mut rest = String::new();
    let mut parts = text.split('"');
    if let Some(first) = parts.next() {
        rest.push_str(first);
    }
    // Every other part was in quotes; an unclosed quote runs to the end.
    for (index, part) in parts.enumerate() {
        if index % 2 == 0 {
            let phrase = part.trim().to_lowercase();
            if !phrase.is_empty() {
                query.exact.push(phrase);
            }
        } else {
            rest.push(' ');
            rest.push_str(part);
        }
    }
    let mut words = Vec::new();
    for word in rest.split_whitespace() {
        if word.starts_with('{') && word.ends_with('}') {
            query.symbols.push(word.to_lowercase());
        } else {
            words.push(word);
        }
    }
    query.words = words.join(" ");
    query
}

struct Entry {
    name: String,
    token: bool,
    plain: String,
    words: Vec<String>,
    /// The card's sets and type, plain, for matches beyond the name.
    other: String,
    /// The card's rules text, plain, for the last tier of matches.
    rules: String,
    printings: usize,
    /// The name, type line, and cost and rules, in lower case, for symbols and quoted text.
    lower_name: String,
    lower_type: String,
    lower_cost: String,
    lower_rules: String,
    /// What the stock sorts read of the card.
    facts: SortFacts,
}

impl Entry {
    /// Whether text in quotes is in a part of the card the search looks in.
    fn holds(&self, phrase: &str, within: SearchIn) -> bool {
        (within.names && self.lower_name.contains(phrase))
            || (within.types && self.lower_type.contains(phrase))
            || (within.rules && self.lower_rules.contains(phrase))
    }

    /// Whether a mana symbol is in the card's cost, or its rules when they are searched.
    fn has_symbol(&self, symbol: &str, within: SearchIn) -> bool {
        self.lower_cost.contains(symbol) || (within.rules && self.lower_rules.contains(symbol))
    }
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
    /// Cards a page, when not the usual [`PAGE_SIZE`]: the card viewer's 3×3 and 4×4 books.
    page_size: Option<usize>,
}

impl CardSearch {
    /// Sets how many cards a page holds; none for the usual [`PAGE_SIZE`].
    pub fn set_page_size(&mut self, size: Option<usize>) {
        self.page_size = size.filter(|size| *size > 0);
    }

    /// Forgets the index, as after a catalogue refresh.
    pub fn reset(&mut self) {
        self.index = None;
        self.filtered = None;
    }

    /// A page of cards for what was typed and the filter, whether a next page exists, and
    /// how many match; by relevance, or by a stock sort with the cards' piles. With a pool
    /// (opened boosters), the rows are its printings that match, each copy its own row, as
    /// opened unless searched or sorted; the set choice does not narrow them. With one set
    /// chosen, the rows are that set's printings that match, the same way.
    #[allow(clippy::too_many_arguments)]
    pub fn search(
        &mut self,
        store: &Store,
        query: &str,
        filter: &SearchFilter,
        page: usize,
        within: SearchIn,
        sort: Option<PileSort>,
        pool: Option<&[Printing]>,
    ) -> Result<Results> {
        let size = self.page_size.unwrap_or(PAGE_SIZE);
        // Browsing one set lists each of its printings, every art of a basic land among them,
        // in collector-number order, as the stock viewer's book and card selector do.
        let in_set;
        let (pool, booster) = match (pool, filter.one_set()) {
            (Some(pool), _) => (Some(pool), true),
            (None, Some(_)) => {
                in_set = store.printings_matching(filter)?;
                (Some(in_set.as_slice()), false)
            }
            (None, None) => (None, false),
        };
        let pooled;
        let filter = if booster {
            pooled = SearchFilter {
                sets: Vec::new(),
                ..filter.clone()
            };
            &pooled
        } else {
            filter
        };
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
            return Ok(Results {
                rows: Vec::new(),
                has_next: false,
                total: 0,
            });
        };
        let allowed = allowed.as_ref();
        let parsed = parse_query(query);
        let passes = |entry: &Entry| {
            allowed.is_none_or(|names| names.contains_key(&(entry.name.clone(), entry.token)))
                && parsed
                    .exact
                    .iter()
                    .all(|phrase| entry.holds(phrase, within))
                && parsed
                    .symbols
                    .iter()
                    .all(|symbol| entry.has_symbol(symbol, within))
        };
        let query = plain(&parsed.words);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut ranked: Vec<(i64, &Entry)> = Vec::new();
        if words.is_empty() {
            for entry in entries.iter().filter(|entry| passes(entry)) {
                // Browsing a set goes in collector-number order, as the stock viewer does.
                let order = match (filter.one_set(), allowed) {
                    (Some(_), Some(names)) => -names
                        .get(&(entry.name.clone(), entry.token))
                        .copied()
                        .unwrap_or(0),
                    _ => 0,
                };
                ranked.push((order, entry));
            }
        } else {
            ranked = rank(
                entries.iter().filter(|entry| passes(entry)),
                &query,
                &words,
                within,
            );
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
        // A stock sort orders every match by its pile, then by name.
        let mut piles: Vec<Option<(u32, String)>> = vec![None; ranked.len()];
        if let Some(sort) = sort {
            let mut keyed: Vec<(Pile, Ranked)> = ranked
                .into_iter()
                .map(|ranked| (sort.pile(&ranked.1.facts), ranked))
                .collect();
            keyed.sort_by(|(a, (_, first)), (b, (_, second))| {
                a.cmp(b)
                    .then_with(|| first.name.to_lowercase().cmp(&second.name.to_lowercase()))
            });
            (piles, ranked) = keyed
                .into_iter()
                .map(|(pile, ranked)| (Some(pile), ranked))
                .unzip();
        }
        if let Some(pool) = pool {
            let order: HashMap<(&str, bool), (usize, &Entry, Option<&String>)> = ranked
                .iter()
                .zip(&piles)
                .enumerate()
                .map(|(index, ((_, entry), pile))| {
                    (
                        (entry.name.as_str(), entry.token),
                        (index, *entry, pile.as_ref().map(|(_, name)| name)),
                    )
                })
                .collect();
            // In one set, tokens of one name can differ in type and colour (a set's Bird tokens),
            // so each of those takes its own pile, as the stock book's cards each are.
            let mut own_piles: HashMap<&str, Pile> = HashMap::new();
            if let (Some(sort), false) = (sort, booster) {
                let mut names: HashMap<&str, usize> = HashMap::new();
                for printing in pool.iter().filter(|printing| printing.token) {
                    *names.entry(printing.name.as_str()).or_default() += 1;
                }
                for printing in pool.iter().filter(|printing| {
                    printing.token && names.get(printing.name.as_str()).is_some_and(|n| *n > 1)
                }) {
                    let facts = SortFacts::of_printing(store, &printing.id, &printing.name);
                    own_piles.insert(printing.id.as_str(), sort.pile(&facts));
                }
            }
            let mut matching: Vec<(Option<Pile>, usize, usize, &Printing)> = pool
                .iter()
                .enumerate()
                .filter_map(|(opened, printing)| {
                    let (index, _, _) = order.get(&(printing.name.as_str(), printing.token))?;
                    let ranked = if words.is_empty() && sort.is_none() {
                        0
                    } else {
                        *index
                    };
                    let pile = own_piles.get(printing.id.as_str()).cloned();
                    Some((pile, ranked, opened, printing))
                })
                .collect();
            if own_piles.is_empty() {
                matching.sort_by_key(|(_, ranked, opened, _)| (*ranked, *opened));
            } else {
                // Piles first, each printing by its own pile or its name's.
                let name_pile = |printing: &Printing| {
                    let (index, _, _) = order[&(printing.name.as_str(), printing.token)];
                    piles[index].clone()
                };
                matching.sort_by_cached_key(|(own, ranked, opened, printing)| {
                    (
                        own.clone().or_else(|| name_pile(printing)),
                        *ranked,
                        *opened,
                    )
                });
            }
            let total = matching.len();
            let start = page * size;
            let rows = matching
                .iter()
                .skip(start)
                .take(size)
                .map(|(own, _, _, printing)| {
                    let (_, entry, pile) = order[&(printing.name.as_str(), printing.token)];
                    CardRow {
                        printing: (*printing).clone(),
                        printings: entry.printings,
                        pile: own.as_ref().map(|(_, name)| name).or(pile).cloned(),
                    }
                })
                .collect();
            return Ok(Results {
                rows,
                has_next: total > start + size,
                total,
            });
        }
        let total = ranked.len();
        let start = page * size;
        let has_next = total > start + size;
        let mut rows = Vec::new();
        for ((_, entry), pile) in ranked.iter().zip(&piles).skip(start).take(size) {
            if let Some(printing) = store.row_printing(&entry.name, entry.token, &filter.sets)? {
                rows.push(CardRow {
                    printing,
                    printings: entry.printings,
                    pile: pile.as_ref().map(|(_, name)| name.clone()),
                });
            }
        }
        Ok(Results {
            rows,
            has_next,
            total,
        })
    }
}

/// The cards that match what was typed, each with its score: by name, set and type, then close
/// names while few match, then by rules text.
fn rank<'a>(
    entries: impl Iterator<Item = &'a Entry> + Clone,
    query: &str,
    words: &[&str],
    within: SearchIn,
) -> Vec<(i64, &'a Entry)> {
    let mut ranked: Vec<(i64, &Entry)> = entries
        .clone()
        .filter_map(|entry| score(entry, query, words, false, within).map(|score| (score, entry)))
        .collect();
    let named = ranked.len();
    if named < FUZZY_BELOW && within.names {
        for entry in entries.clone() {
            if score(entry, query, words, false, within).is_none()
                && let Some(score) = score(entry, query, words, true, within)
            {
                ranked.push((score, entry));
            }
        }
    }
    if within.rules && query.len() >= RULES_FROM {
        let matched: std::collections::HashSet<*const Entry> = ranked
            .iter()
            .map(|(_, entry)| *entry as *const Entry)
            .collect();
        for entry in entries {
            if !matched.contains(&(entry as *const Entry))
                && let Some(score) = rules_score(entry, query, words)
            {
                ranked.push((score, entry));
            }
        }
    }
    ranked
}

/// Rules text counts from this many typed letters, so one or two letters don't match nearly
/// every card.
const RULES_FROM: usize = 3;

/// How well a card's rules say what was typed, below every name, set and type match: the
/// words together as typed first, then every word as a word or the start of one, in any order.
fn rules_score(entry: &Entry, query: &str, words: &[&str]) -> Option<i64> {
    let short = -(entry.plain.len() as i64);
    let padded = format!(" {} ", entry.rules);
    if padded.contains(&format!(" {query} ")) {
        Some(700 + short)
    } else if words
        .iter()
        .all(|word| padded.contains(&format!(" {word}")))
    {
        Some(400 + short)
    } else {
        None
    }
}

fn entry(card: CardName) -> Entry {
    let plain_name = plain(&card.name);
    let facts = SortFacts::from_faces(
        &card.name,
        &card.faces,
        card.rarity,
        Some(card.colours),
        (!card.identity.is_empty()).then_some(card.identity),
    );
    Entry {
        words: plain_name.split_whitespace().map(str::to_owned).collect(),
        plain: plain_name,
        other: plain(&format!("{} {}", card.type_line, card.sets)),
        rules: plain(&card.rules),
        lower_name: card.name.to_lowercase(),
        lower_type: card.type_line.to_lowercase(),
        lower_cost: facts.mana_cost.to_lowercase(),
        lower_rules: card.rules.to_lowercase(),
        name: card.name,
        token: card.token,
        printings: card.printings,
        facts,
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
fn score(entry: &Entry, query: &str, words: &[&str], fuzzy: bool, within: SearchIn) -> Option<i64> {
    // Shorter names first among equals, so "Urza" puts "Urza's Mine" before longer names.
    let short = -(entry.plain.len() as i64);
    if !within.names {
        // The type line and sets alone.
        return (!fuzzy && within.types && words.iter().all(|word| entry.other.contains(word)))
            .then_some(1_000 + short);
    }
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
        if within.types
            && words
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
    use crate::catalogue::Face;

    fn card(name: &str, sets: &str) -> Entry {
        entry(CardName {
            name: name.to_owned(),
            token: false,
            type_line: "Land".to_owned(),
            sets: sets.to_owned(),
            printings: 1,
            rules: String::new(),
            faces: Vec::new(),
            rarity: String::new(),
            colours: String::new(),
            identity: String::new(),
        })
    }

    fn rank<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a str> {
        let query = plain(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut ranked = super::rank(entries.iter(), &query, &words, SearchIn::default());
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
    fn rules_text_matches_come_last() {
        let ruled = |name: &str, rules: &str| {
            entry(CardName {
                name: name.to_owned(),
                token: false,
                type_line: "Instant".to_owned(),
                sets: "m10 magic 2010".to_owned(),
                printings: 1,
                rules: rules.to_owned(),
                faces: Vec::new(),
                rarity: String::new(),
                colours: String::new(),
                identity: String::new(),
            })
        };
        let entries = [
            ruled("Divination", "Draw two cards."),
            ruled("Opt", "Scry 1.\nDraw a card."),
            ruled("Card Draw Trick", "Untap target creature."),
            ruled(
                "Brainstorm",
                "Draw three cards, then put two cards from your hand on top.",
            ),
            ruled("Serra Angel", "Flying, vigilance"),
        ];
        assert_eq!(
            rank(&entries, "draw a card"),
            ["Card Draw Trick", "Opt"],
            "a name first, then the rules that say it"
        );
        assert_eq!(rank(&entries, "flying"), ["Serra Angel"]);
        assert_eq!(
            rank(&entries, "two cards draw"),
            ["Brainstorm", "Divination"],
            "every word, in any order, equals by name"
        );
        assert_eq!(
            rank(&entries, "dr"),
            ["Card Draw Trick"],
            "names match from one letter, rules text from three"
        );
    }

    #[test]
    fn symbols_quotes_and_the_stock_boxes_narrow_the_search() {
        assert_eq!(
            parse_query(r#"angel {W}{W} "gain 3 life" flying"#),
            Query {
                exact: vec!["gain 3 life".into()],
                symbols: vec!["{w}{w}".into()],
                words: "angel flying".into(),
            }
        );
        assert_eq!(
            parse_query(r#""draw"#).exact,
            ["draw"],
            "an open quote runs to the end"
        );
        let card = |name: &str, type_line: &str, cost: &str, rules: &str| {
            entry(CardName {
                name: name.to_owned(),
                token: false,
                type_line: type_line.to_owned(),
                sets: String::new(),
                printings: 1,
                rules: rules.to_owned(),
                faces: vec![Face {
                    name: name.to_owned(),
                    type_line: type_line.to_owned(),
                    mana_cost: cost.to_owned(),
                    rules: rules.to_owned(),
                    stats: String::new(),
                    sideways: false,
                }],
                rarity: "common".to_owned(),
                colours: String::new(),
                identity: String::new(),
            })
        };
        let angel = card(
            "Serra Angel",
            "Creature — Angel",
            "{3}{W}{W}",
            "Flying, vigilance",
        );
        let all = SearchIn::default();
        assert!(angel.has_symbol("{w}{w}", all) && !angel.has_symbol("{u}", all));
        assert!(angel.holds("flying, vig", all));
        let names_only = SearchIn {
            names: true,
            types: false,
            rules: false,
        };
        assert!(!angel.holds("flying", names_only) && angel.holds("serra", names_only));
        assert!(
            angel.has_symbol("{w}", names_only),
            "the cost counts whatever is chosen"
        );
        let words = ["angel"];
        assert!(score(&angel, "angel", &words, false, names_only).is_some());
        let types_only = SearchIn {
            names: false,
            types: true,
            rules: false,
        };
        let creature = ["creature"];
        assert!(score(&angel, "creature", &creature, false, types_only).is_some());
        assert!(score(&angel, "serra", &["serra"], false, types_only).is_none());
        // The stock sorts read the card's cost and type.
        assert_eq!(PileSort::CastingCost.pile(&angel.facts).0, 5);
        assert_eq!(PileSort::CardType.pile(&angel.facts).1, "Creature");
    }

    #[test]
    fn one_set_judges_each_printing_and_shows_the_sets_tokens() -> Result<()> {
        use crate::card_sort::PileSort;
        use crate::catalogue::KindFilter;
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let face = |name: &str, type_line: &str| Face {
            name: name.into(),
            type_line: type_line.into(),
            ..Face::default()
        };
        let angel = face("Serra Angel", "Creature — Angel");
        store.insert_test_printing("angel", "Serra Angel", "DOM", "33", &[angel])?;
        store.set_test_details("angel", "Creature — Angel", false)?;
        // Dominaria's tokens are Scryfall's TDOM; the two Birds differ in type.
        for (id, number, type_line) in [
            ("bird-1", "1", "Token Creature — Bird"),
            ("bird-4", "4", "Token Enchantment Creature — Bird"),
        ] {
            store.insert_test_printing(id, "Bird", "TDOM", number, &[face("Bird", type_line)])?;
            store.set_test_details(id, type_line, false)?;
            store.set_test_token(id)?;
        }
        let mut search = CardSearch::default();
        let mut found = |kind, types: Vec<&'static str>, sort| -> Result<Vec<CardRow>> {
            let filter = SearchFilter {
                kind,
                types,
                sets: vec!["dom".into()],
                ..Default::default()
            };
            Ok(search
                .search(&store, "", &filter, 0, SearchIn::default(), sort, None)?
                .rows)
        };
        let numbers = |rows: &[CardRow]| -> Vec<String> {
            rows.iter().map(|row| row.printing.number.clone()).collect()
        };
        assert_eq!(
            numbers(&found(KindFilter::Tokens, vec![], None)?),
            ["1", "4"]
        );
        assert_eq!(numbers(&found(KindFilter::Cards, vec![], None)?), ["33"]);
        assert_eq!(
            numbers(&found(KindFilter::Tokens, vec!["Enchantment"], None)?),
            ["4"],
            "the enchantment Bird only"
        );
        let piled = found(KindFilter::Tokens, vec![], Some(PileSort::CardType))?;
        assert_eq!(piled.len(), 2);
        assert_ne!(piled[0].pile, piled[1].pile, "each Bird in its own pile");
        Ok(())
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
