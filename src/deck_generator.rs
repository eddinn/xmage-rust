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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

/// The generator's choices, which the dialog remembers as stock's does.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// The colours to build in, as WUBRG letters.
    pub colours: Vec<char>,
    /// How many more colours to choose at random, as stock's X.
    pub random_colours: u32,
    pub size: u32,
    pub singleton: bool,
    pub artifacts: bool,
    pub non_basic_lands: bool,
    pub colourless: bool,
    /// A legendary creature of all the colours as the commander, in the sideboard; it makes
    /// the deck singleton, as stock's Commander.
    pub commander: bool,
    /// Stock's "Customize distribution": off, the curve and the shares are stock's defaults.
    pub advanced: bool,
    pub curve: Curve,
    /// Percentages of the deck: creatures, other spells and lands, as the stock defaults.
    pub creatures: u32,
    pub others: u32,
    pub lands: u32,
}

impl Options {
    /// The options a deck is built with: the random colours chosen from those not chosen, as
    /// stock's `getRandomColors`; without Customize distribution, stock's curve and shares.
    pub fn resolved(&self, random: &mut Random) -> Self {
        let mut options = self.clone();
        let mut left: Vec<char> = lands::COLOURS
            .iter()
            .copied()
            .filter(|colour| !options.colours.contains(colour))
            .collect();
        for _ in 0..self.random_colours {
            if left.is_empty() {
                break;
            }
            options.colours.push(left.remove(random.below(left.len())));
        }
        options.random_colours = 0;
        if !options.advanced {
            let defaults = Self::default();
            options.curve = defaults.curve;
            options.creatures = defaults.creatures;
            options.others = defaults.others;
            options.lands = defaults.lands;
        }
        options
    }
}

/// Stock's linked sliders (`RatioAdjustingSliderPanel`): when one share moves, the others
/// give or take the difference one point at a time in turn, so the three still make 100.
/// `next` is the share the turn starts at, kept between moves as stock keeps it.
pub fn link_shares(shares: &mut [u32; 3], moved: usize, before: u32, next: &mut usize) {
    let mut remaining = i64::from(shares[moved]) - i64::from(before);
    let mut guard = 0;
    while remaining != 0 && guard < 1000 {
        guard += 1;
        let index = *next;
        if index != moved && (remaining < 0 || shares[index] > 0) {
            let step = remaining.signum();
            shares[index] = (i64::from(shares[index]) - step).clamp(0, 100) as u32;
            remaining -= step;
        }
        *next = (*next + 1) % shares.len();
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            colours: vec!['B', 'R'],
            random_colours: 0,
            size: 60,
            singleton: false,
            artifacts: false,
            non_basic_lands: false,
            colourless: false,
            commander: false,
            advanced: false,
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
    /// The commander, by its place in the pool, for the sideboard.
    pub commander: Option<usize>,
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
    let mut creature_count = share(options.creatures);
    let other_count = share(options.others).min(size.saturating_sub(creature_count));
    let land_count = size.saturating_sub(creature_count + other_count);
    // A commander deck is singleton, as stock's.
    let singleton = options.singleton || options.commander;
    let most = if singleton { 1 } else { 4 };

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
    let (mut creatures, others) = (spells(true), spells(false));
    if creatures.is_empty() && others.is_empty() {
        return Err("The catalogue has no cards for those colours and that format.".into());
    }
    // Stock's commander: a legendary creature of every colour chosen, one of the creatures,
    // which goes to the sideboard.
    let mut commander = None;
    if options.commander {
        let possible: Vec<usize> = creatures
            .iter()
            .copied()
            .filter(|index| {
                let card = &pool[*index];
                card.is("Legendary")
                    && options
                        .colours
                        .iter()
                        .all(|colour| card.identity.contains(*colour))
            })
            .collect();
        if possible.is_empty() {
            return Err(
                "The catalogue has no legendary creature of all those colours to lead the deck."
                    .into(),
            );
        }
        let chosen = possible[random.below(possible.len())];
        creatures.retain(|index| *index != chosen);
        creature_count = creature_count.saturating_sub(1);
        commander = Some(chosen);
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
                let bunch = if singleton {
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
            left -= add(index, left.min(if singleton { 1 } else { 2 }), &mut copies);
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
                wanted.min(if singleton { 1 } else { 2 }),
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
        commander,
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
    fn commander_random_colours_and_linked_shares_work_as_stock() {
        let mut pool = pool();
        // Enough different cards for a singleton deck.
        for value in 0..40 {
            pool.push(card(
                &format!("Rakdos thug {value}"),
                "{B}{R}",
                "Creature — Human",
                f64::from(value % 7),
                "BR",
            ));
            pool.push(card(
                &format!("Rakdos spell {value}"),
                "{B}{R}",
                "Sorcery",
                f64::from(value % 7),
                "BR",
            ));
        }
        pool.push(card(
            "Rakdos Lord",
            "{2}{B}{R}",
            "Legendary Creature — Demon",
            4.0,
            "BR",
        ));
        let options = Options {
            commander: true,
            ..Options::default()
        };
        let deck = generate(&options, &pool, &mut Random::seeded(5)).unwrap();
        assert_eq!(
            deck.commander.map(|index| pool[index].name.as_str()),
            Some("Rakdos Lord")
        );
        assert!(deck.cards.iter().all(|(_, count)| *count == 1), "singleton");
        assert!(
            deck.cards
                .iter()
                .all(|(index, _)| Some(*index) != deck.commander)
        );
        let main: u32 = deck
            .cards
            .iter()
            .map(|(_, count)| u32::from(*count))
            .sum::<u32>()
            + deck.basics.iter().sum::<u32>();
        assert_eq!(main, 59, "the commander leaves the main deck");
        // No legendary creature of all the colours: stock's generator can't make the deck.
        let green = Options {
            colours: vec!['G'],
            commander: true,
            ..Options::default()
        };
        assert!(generate(&green, &pool, &mut Random::seeded(5)).is_err());

        // X: random colours from those not chosen; without Customize distribution, stock's
        // curve and shares.
        let wanted = Options {
            colours: vec!['W'],
            random_colours: 2,
            curve: Curve::High,
            creatures: 10,
            ..Options::default()
        };
        let resolved = wanted.resolved(&mut Random::seeded(9));
        assert_eq!(resolved.colours.len(), 3);
        assert_eq!(resolved.colours[0], 'W');
        assert!(!resolved.colours[1..].contains(&'W'));
        assert_ne!(resolved.colours[1], resolved.colours[2]);
        assert_eq!((resolved.curve, resolved.creatures), (Curve::Default, 38));
        let advanced = Options {
            advanced: true,
            ..wanted.clone()
        };
        let kept = advanced.resolved(&mut Random::seeded(9));
        assert_eq!((kept.curve, kept.creatures), (Curve::High, 10));
        let all = Options {
            colours: lands::COLOURS.to_vec(),
            random_colours: 3,
            ..Options::default()
        };
        assert_eq!(all.resolved(&mut Random::seeded(1)).colours.len(), 5);

        // Stock's linked sliders: the others give way in turn, the sum stays 100.
        let mut shares = [48, 21, 41];
        let mut next = 0;
        link_shares(&mut shares, 0, 38, &mut next);
        assert_eq!(shares, [48, 16, 36]);
        assert_eq!(shares.iter().sum::<u32>(), 100);
        let mut shares = [100, 21, 41];
        link_shares(&mut shares, 0, 38, &mut next);
        assert_eq!(shares, [100, 0, 0]);
        let mut shares = [0, 0, 0];
        link_shares(&mut shares, 2, 100, &mut next);
        assert_eq!(shares.iter().sum::<u32>(), 100);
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
