//! A random deck, as the stock client's deck generator makes one (`DeckGenerator`,
//! `DeckGeneratorPool`, `DeckGeneratorCMC`): cards whose colour identity fits the colours you
//! choose, split between creatures, other spells and lands by the stock percentages, spread
//! over a mana curve, with at most four copies of a card (one in singleton), and basic lands by
//! the colours the spells ask for.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::lands::{self, LandCard};

/// A card the generator may choose: its preferred printing and what the generator weighs.
#[derive(Clone, Debug, Default)]
pub struct PoolCard {
    pub name: String,
    pub set: String,
    pub number: String,
    pub cost: String,
    pub type_line: String,
    pub mana_value: f64,
    /// The colour identity as WUBRG letters.
    pub identity: String,
}

impl PoolCard {
    fn is(&self, kind: &str) -> bool {
        self.type_line.split_whitespace().any(|word| word == kind)
    }
}

/// The stock generator's mana curves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Curve {
    Low,
    #[default]
    Default,
    High,
}

impl Curve {
    pub const ALL: [Self; 3] = [Self::Low, Self::Default, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Default => "Average",
            Self::High => "High",
        }
    }

    /// Mana value ranges and their shares of the spells, as `DeckGeneratorCMC` has them for
    /// 40, 60 and 100 card decks.
    fn buckets(self, size: u32) -> &'static [(u32, u32, f64)] {
        match (self, size) {
            (Self::Low, 0..=40) => &[(0, 2, 0.65), (3, 4, 0.30), (5, 5, 0.05)],
            (Self::Low, 41..=60) => &[(0, 2, 0.60), (3, 4, 0.30), (5, 6, 0.10)],
            (Self::Low, _) => &[(0, 2, 0.55), (3, 4, 0.30), (5, 6, 0.15)],
            (Self::Default, 0..=40) => &[(0, 2, 0.30), (3, 4, 0.45), (5, 6, 0.20), (7, 100, 0.05)],
            (Self::Default, 41..=60) => &[(0, 2, 0.20), (3, 5, 0.50), (6, 7, 0.25), (8, 100, 0.05)],
            (Self::Default, _) => &[(0, 2, 0.15), (3, 5, 0.50), (6, 7, 0.30), (8, 100, 0.05)],
            (Self::High, 0..=40) => &[(0, 2, 0.10), (3, 4, 0.30), (5, 6, 0.45), (7, 100, 0.15)],
            (Self::High, 41..=60) => &[(0, 2, 0.05), (3, 5, 0.35), (6, 7, 0.40), (8, 100, 0.15)],
            (Self::High, _) => &[(0, 2, 0.05), (3, 5, 0.40), (6, 7, 0.40), (8, 100, 0.15)],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The colours to build in, as WUBRG letters.
    pub colours: Vec<char>,
    pub size: u32,
    pub singleton: bool,
    pub artifacts: bool,
    pub non_basic_lands: bool,
    pub colourless: bool,
    pub curve: Curve,
    /// Percentages of the deck: creatures, other spells and lands, as the stock defaults.
    pub creatures: u32,
    pub others: u32,
    pub lands: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            colours: vec!['B', 'R'],
            size: 60,
            singleton: false,
            artifacts: false,
            non_basic_lands: false,
            colourless: false,
            curve: Curve::Default,
            creatures: 38,
            others: 21,
            lands: 41,
        }
    }
}

/// A small random source (xorshift64*), seeded from the clock unless a test gives a seed.
pub struct Random(u64);

impl Random {
    pub fn seeded(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn from_clock() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |since| since.as_nanos() as u64);
        Self::seeded(nanos ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number below `bound`, which must not be zero.
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// The deck: pool cards with their copies, and the basic lands as Plains, Island, Swamp,
/// Mountain and Forest counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Generated {
    pub cards: Vec<(usize, u16)>,
    pub basics: [u32; 5],
}

fn fits(card: &PoolCard, options: &Options) -> bool {
    let inside = card
        .identity
        .chars()
        .all(|colour| options.colours.contains(&colour));
    let coloured = !card.identity.is_empty();
    inside
        && (coloured || options.colourless || (options.artifacts && card.is("Artifact")))
        && (options.artifacts || !card.is("Artifact"))
}

/// Builds a deck from the pool, or explains why it can't.
pub fn generate(
    options: &Options,
    pool: &[PoolCard],
    random: &mut Random,
) -> Result<Generated, String> {
    if options.colours.is_empty()
        || !options
            .colours
            .iter()
            .all(|colour| lands::COLOURS.contains(colour))
    {
        return Err("Choose at least one colour.".into());
    }
    let size = options.size.max(1);
    let share = |percent: u32| (f64::from(size) * f64::from(percent) / 100.0).ceil() as u32;
    let creature_count = share(options.creatures);
    let other_count = share(options.others).min(size.saturating_sub(creature_count));
    let land_count = size.saturating_sub(creature_count + other_count);
    let most = if options.singleton { 1 } else { 4 };

    let candidates: Vec<usize> = (0..pool.len())
        .filter(|index| {
            let card = &pool[*index];
            fits(card, options) && !card.is("Basic")
        })
        .collect();
    let spells = |creatures: bool| -> Vec<usize> {
        candidates
            .iter()
            .copied()
            .filter(|index| {
                let card = &pool[*index];
                !card.is("Land") && card.is("Creature") == creatures
            })
            .collect()
    };
    let (creatures, others) = (spells(true), spells(false));
    if creatures.is_empty() && others.is_empty() {
        return Err("The catalogue has no cards for those colours and that format.".into());
    }

    let mut copies: Vec<(usize, u16)> = Vec::new();
    let add = |index: usize, wanted: u32, copies: &mut Vec<(usize, u16)>| -> u32 {
        let held = copies
            .iter()
            .find(|(card, _)| *card == index)
            .map_or(0, |(_, count)| u32::from(*count));
        let added = wanted.min(most - held.min(most));
        if added > 0 {
            match copies.iter_mut().find(|(card, _)| *card == index) {
                Some((_, count)) => *count += added as u16,
                None => copies.push((index, added as u16)),
            }
        }
        added
    };
    // Each kind of spell fills the curve's buckets in turn; an empty bucket's share moves on.
    for (group, count) in [(&creatures, creature_count), (&others, other_count)] {
        if group.is_empty() {
            continue;
        }
        let mut left = count;
        let buckets = options.curve.buckets(size);
        for (position, (low, high, part)) in buckets.iter().enumerate() {
            let last = position + 1 == buckets.len();
            let mut wanted = if last {
                left
            } else {
                ((f64::from(count) * part).round() as u32).min(left)
            };
            let in_bucket: Vec<usize> = group
                .iter()
                .copied()
                .filter(|index| {
                    let value = pool[*index].mana_value.round() as u32;
                    (*low..=*high).contains(&value)
                })
                .collect();
            let mut tries = 0;
            while wanted > 0 && !in_bucket.is_empty() && tries < 200 {
                tries += 1;
                let index = in_bucket[random.below(in_bucket.len())];
                let bunch = if options.singleton {
                    1
                } else {
                    2 + random.below(3) as u32
                };
                let added = add(index, bunch.min(wanted), &mut copies);
                wanted -= added;
                left -= added;
            }
        }
        // What the buckets couldn't hold comes from any mana value.
        let mut tries = 0;
        while left > 0 && tries < 500 {
            tries += 1;
            let index = group[random.below(group.len())];
            left -= add(
                index,
                left.min(if options.singleton { 1 } else { 2 }),
                &mut copies,
            );
        }
    }

    // Non-basic lands fitting the colours, up to a quarter of the lands.
    let mut basics_needed = land_count;
    if options.non_basic_lands {
        let lands: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|index| pool[*index].is("Land") && !pool[*index].identity.is_empty())
            .collect();
        let mut wanted = land_count / 4;
        let mut tries = 0;
        while wanted > 0 && !lands.is_empty() && tries < 100 {
            tries += 1;
            let index = lands[random.below(lands.len())];
            let added = add(
                index,
                wanted.min(if options.singleton { 1 } else { 2 }),
                &mut copies,
            );
            wanted -= added;
            basics_needed -= added;
        }
    }

    // Basic lands by the colours the spells ask for, as the land dialog suggests them.
    let mut cards = Vec::new();
    for (index, count) in &copies {
        let card = &pool[*index];
        for _ in 0..*count {
            cards.push(LandCard {
                cost: card.cost.clone(),
                land: card.is("Land"),
                basic: false,
                identity: card.identity.clone(),
            });
        }
    }
    let target = cards.len() as u32 + basics_needed;
    let mut basics = lands::suggest(target, &cards);
    // A colour the spells don't ask for still gets no basics; a deck of artifacts alone gets
    // its colours' basics evenly.
    if basics.iter().sum::<u32>() == 0 && basics_needed > 0 {
        // Colours were checked to be WUBRG letters before, so some are chosen here.
        let chosen: Vec<usize> = options
            .colours
            .iter()
            .filter_map(|colour| lands::COLOURS.iter().position(|letter| letter == colour))
            .collect();
        for step in 0..basics_needed as usize {
            basics[chosen[step % chosen.len()]] += 1;
        }
    }
    Ok(Generated {
        cards: copies,
        basics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, cost: &str, type_line: &str, value: f64, identity: &str) -> PoolCard {
        PoolCard {
            name: name.into(),
            cost: cost.into(),
            type_line: type_line.into(),
            mana_value: value,
            identity: identity.into(),
            ..PoolCard::default()
        }
    }

    fn pool() -> Vec<PoolCard> {
        let mut pool = Vec::new();
        for value in 0..8 {
            let cost = format!("{{{value}}}{{R}}");
            pool.push(card(
                &format!("Red beast {value}"),
                &cost,
                "Creature — Beast",
                f64::from(value + 1),
                "R",
            ));
            pool.push(card(
                &format!("Red bolt {value}"),
                &cost,
                "Instant",
                f64::from(value + 1),
                "R",
            ));
            pool.push(card(
                &format!("Black rat {value}"),
                "{B}",
                "Creature — Rat",
                f64::from(value + 1),
                "B",
            ));
            pool.push(card(
                &format!("Green elf {value}"),
                "{G}",
                "Creature — Elf",
                1.0,
                "G",
            ));
        }
        pool.push(card("Mind Stone", "{2}", "Artifact", 2.0, ""));
        pool.push(card("Blood Crypt", "", "Land — Swamp Mountain", 0.0, "BR"));
        pool.push(card("Mountain", "", "Basic Land — Mountain", 0.0, "R"));
        pool
    }

    #[test]
    fn decks_fill_their_size_with_the_stock_split_in_their_colours() {
        let pool = pool();
        let options = Options::default();
        let deck = generate(&options, &pool, &mut Random::seeded(7)).unwrap();
        let spells: u32 = deck.cards.iter().map(|(_, count)| u32::from(*count)).sum();
        let basics: u32 = deck.basics.iter().sum();
        assert_eq!(spells + basics, 60);
        assert_eq!(
            spells,
            23 + 13,
            "38 % creatures and 21 % other spells of 60"
        );
        for (index, count) in &deck.cards {
            let card = &pool[*index];
            assert!(
                card.identity.chars().all(|c| "BR".contains(c)),
                "{}",
                card.name
            );
            assert!(*count <= 4);
            assert!(!card.is("Artifact") && !card.is("Land"));
        }
        assert_eq!(
            deck.basics[0] + deck.basics[1] + deck.basics[4],
            0,
            "only Swamps and Mountains"
        );
        assert!(deck.basics[2] > 0 && deck.basics[3] > 0);
    }

    #[test]
    fn singleton_artifacts_and_non_basic_lands_follow_their_options() {
        let pool = pool();
        let options = Options {
            singleton: true,
            artifacts: true,
            non_basic_lands: true,
            ..Options::default()
        };
        let deck = generate(&options, &pool, &mut Random::seeded(3)).unwrap();
        assert!(deck.cards.iter().all(|(_, count)| *count == 1));
        assert!(
            deck.cards
                .iter()
                .any(|(index, _)| pool[*index].name == "Blood Crypt"),
            "a quarter of the lands may be non-basic"
        );
        assert!(
            deck.cards
                .iter()
                .all(|(index, _)| pool[*index].name != "Mountain"),
            "basics come as counts"
        );
        let none = Options {
            colours: Vec::new(),
            ..Options::default()
        };
        assert!(generate(&none, &pool, &mut Random::seeded(3)).is_err());
    }

    #[test]
    fn the_same_seed_makes_the_same_deck() {
        let pool = pool();
        let options = Options::default();
        assert_eq!(
            generate(&options, &pool, &mut Random::seeded(11)),
            generate(&options, &pool, &mut Random::seeded(11))
        );
    }
}
