//! A deck's numbers, as MTG Arena's deck builder and the stock deck editor show them: the mana
//! curve with creatures and other spells apart, how many cards of each type, the coloured mana
//! symbols the spells ask for, and the average mana value of the spells.

/// One entry of the deck as the statistics see it: its front face's cost and type line.
#[derive(Clone, Debug, Default)]
pub struct StatCard {
    /// The mana cost, with " // " between the halves of a split card.
    pub cost: String,
    pub type_line: String,
    pub quantity: u32,
}

/// The card types in the order the statistics list them. A card counts once, under the first
/// of its types in this order.
pub const TYPES: [&str; 8] = [
    "Creature",
    "Planeswalker",
    "Battle",
    "Instant",
    "Sorcery",
    "Artifact",
    "Enchantment",
    "Land",
];

/// Mana values 0 to 6, then 7 and more together.
pub const CURVE_STEPS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Spells by mana value: creatures and other spells. Lands are left out.
    pub curve: [(u32, u32); CURVE_STEPS],
    /// Cards of each type in [`TYPES`], and cards with none of them.
    pub types: [u32; TYPES.len()],
    pub other_types: u32,
    /// Coloured mana symbols in the spells' costs, in WUBRG order; a hybrid counts for each.
    pub pips: [u32; 5],
    pub spells: u32,
    pub lands: u32,
    /// The spells' average mana value.
    pub average: f64,
}

/// The mana value of a cost: generic numbers as themselves, X as nothing, a coloured, hybrid
/// or Phyrexian symbol as one, and {2/W} as two. A split card adds both halves, as the rules do.
pub fn mana_value(cost: &str) -> u32 {
    let mut total = 0;
    let mut rest = cost;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        let symbol = &rest[open + 1..close];
        total += if let Ok(number) = symbol.parse::<u32>() {
            number
        } else if symbol
            .split('/')
            .next()
            .is_some_and(|first| first.parse::<u32>().is_ok())
        {
            // {2/W}: the generic half is the larger.
            symbol
                .split('/')
                .next()
                .and_then(|first| first.parse().ok())
                .unwrap_or(0)
        } else if matches!(symbol, "X" | "Y" | "Z") {
            0
        } else {
            1
        };
        rest = &rest[close + 1..];
    }
    total
}

fn pips(cost: &str, into: &mut [u32; 5], times: u32) {
    let mut rest = cost;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        for part in rest[open + 1..close].split('/') {
            if let Some(index) = ['W', 'U', 'B', 'R', 'G']
                .iter()
                .position(|colour| part == colour.to_string())
            {
                into[index] += times;
            }
        }
        rest = &rest[close + 1..];
    }
}

pub fn stats(cards: &[StatCard]) -> Stats {
    let mut stats = Stats::default();
    let mut value_total = 0u64;
    for card in cards {
        let quantity = card.quantity;
        let primary = TYPES
            .iter()
            .position(|kind| card.type_line.split_whitespace().any(|word| word == *kind));
        match primary {
            Some(index) => stats.types[index] += quantity,
            None => stats.other_types += quantity,
        }
        if primary == Some(TYPES.len() - 1) {
            stats.lands += quantity;
            continue;
        }
        stats.spells += quantity;
        let value = mana_value(&card.cost);
        value_total += u64::from(value) * u64::from(quantity);
        let step = (value as usize).min(CURVE_STEPS - 1);
        if primary == Some(0) {
            stats.curve[step].0 += quantity;
        } else {
            stats.curve[step].1 += quantity;
        }
        pips(&card.cost, &mut stats.pips, quantity);
    }
    if stats.spells > 0 {
        stats.average = value_total as f64 / f64::from(stats.spells);
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(cost: &str, type_line: &str, quantity: u32) -> StatCard {
        StatCard {
            cost: cost.into(),
            type_line: type_line.into(),
            quantity,
        }
    }

    #[test]
    fn mana_values_follow_the_rules() {
        assert_eq!(mana_value("{2}{R}{R}"), 4);
        assert_eq!(mana_value("{X}{R}"), 1);
        assert_eq!(mana_value("{R/G}{2/W}"), 3);
        assert_eq!(mana_value("{G/P}"), 1);
        assert_eq!(
            mana_value("{1}{R} // {1}{U}"),
            4,
            "split cards add both halves"
        );
        assert_eq!(mana_value(""), 0);
        assert_eq!(mana_value("{12}"), 12);
    }

    #[test]
    fn the_curve_splits_creatures_and_leaves_lands_out() {
        let deck = [
            card("{R}", "Instant", 4),
            card("{R}", "Creature — Human Monk", 4),
            card("{1}{B}{B}", "Artifact Creature — Golem", 2),
            card("{8}", "Artifact", 1),
            card("", "Basic Land — Mountain", 16),
            card("{W/U}", "Enchantment", 1),
        ];
        let stats = stats(&deck);
        assert_eq!(
            stats.curve[1],
            (4, 5),
            "one-drops: 4 creatures, 4 instants and the hybrid"
        );
        assert_eq!(stats.curve[3], (2, 0));
        assert_eq!(stats.curve[7], (0, 1), "eight goes with seven and more");
        assert_eq!(stats.lands, 16);
        assert_eq!(stats.spells, 12);
        assert_eq!(stats.types[0], 6, "artifact creatures count as creatures");
        assert_eq!(stats.types[5], 1);
        assert_eq!(stats.pips, [1, 1, 4, 8, 0]);
        assert!((stats.average - 23.0 / 12.0).abs() < 1e-9);
    }
}
