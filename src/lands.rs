//! Suggesting basic lands for a deck, as the stock client's land dialog does
//! (`Mage/src/main/java/mage/util/DeckBuildUtils.java`, `landCountSuggestion`): enough basics
//! to reach the deck size, split by the coloured mana symbols the deck's spells need, less the
//! colours its other lands already make.

/// One card of the deck as the suggestion sees it.
#[derive(Clone, Debug, Default)]
pub struct LandCard {
    /// The mana cost, with " // " between the halves of a split card.
    pub cost: String,
    pub land: bool,
    pub basic: bool,
    /// The colours a non-basic land makes, as WUBRG letters.
    pub identity: String,
}

pub const COLOURS: [char; 5] = ['W', 'U', 'B', 'R', 'G'];
pub const BASICS: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];

/// The symbols of a cost, such as `{2}`, `{G}` or `{R/G}`, without braces.
fn symbols(cost: &str) -> Vec<&str> {
    let mut symbols = Vec::new();
    let mut rest = cost;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        symbols.push(&rest[open + 1..close]);
        rest = &rest[close + 1..];
    }
    symbols
}

/// A symbol's colours: G for {G}, R and G for {R/G}, G for {2/G} and {G/P}, none for {2}.
fn symbol_colours(symbol: &str) -> Vec<usize> {
    symbol
        .split('/')
        .filter_map(|part| {
            let mut letters = part.chars();
            let letter = letters.next()?;
            (letters.next().is_none())
                .then(|| COLOURS.iter().position(|colour| *colour == letter))
                .flatten()
        })
        .collect()
}

/// The deck's colours, from symbols of one colour (two-colour hybrids don't decide). Split
/// cards decide only when nothing else does, so Ice doesn't make a red deck blue.
fn deck_colours(cards: &[LandCard]) -> Vec<usize> {
    let whole: Vec<&LandCard> = cards
        .iter()
        .filter(|card| !card.cost.contains(" // "))
        .collect();
    let deciding: Vec<&LandCard> = if whole.iter().any(|card| card.cost.contains('{')) {
        whole
    } else {
        cards.iter().collect()
    };
    let mut colours = Vec::new();
    for card in deciding {
        for symbol in symbols(&card.cost) {
            if let [colour] = symbol_colours(symbol).as_slice()
                && !colours.contains(colour)
            {
                colours.push(*colour);
            }
        }
    }
    colours
}

/// A card's symbols that count: for a split card only the halves the deck's colours can cast,
/// as Fire // Ice in a red deck needs Mountains only.
fn castable_symbols<'a>(card: &'a LandCard, colours: &[usize]) -> Vec<&'a str> {
    let halves: Vec<&str> = card.cost.split(" // ").collect();
    if halves.len() > 1 {
        let castable: Vec<&str> = halves
            .iter()
            .filter(|half| {
                symbols(half).iter().all(|symbol| {
                    let need = symbol_colours(symbol);
                    need.is_empty() || need.iter().any(|colour| colours.contains(colour))
                })
            })
            .flat_map(|half| symbols(half))
            .collect();
        if !castable.is_empty() {
            return castable;
        }
    }
    symbols(&card.cost)
}

/// How much of each colour the deck needs: each coloured symbol counts once, a hybrid split
/// between the deck's colours it can be paid with.
fn colour_need(cards: &[LandCard], colours: &[usize]) -> [f64; 5] {
    let mut need = [0.0; 5];
    for card in cards {
        for symbol in castable_symbols(card, colours) {
            let symbol_colours = symbol_colours(symbol);
            let mut pay: Vec<usize> = symbol_colours
                .iter()
                .copied()
                .filter(|colour| colours.contains(colour))
                .collect();
            if pay.is_empty() {
                pay = symbol_colours;
            }
            for colour in &pay {
                need[*colour] += 1.0 / pay.len() as f64;
            }
        }
    }
    need
}

/// Splits lands between colours by need; the total is always `lands` (largest remainder).
fn split(lands: u32, need: [f64; 5]) -> [u32; 5] {
    let mut result = [0; 5];
    let total: f64 = need.iter().sum();
    if lands == 0 || total <= 0.0 {
        return result;
    }
    let mut remainders = Vec::new();
    let mut used = 0;
    for (colour, amount) in need.iter().enumerate() {
        if *amount <= 0.0 {
            continue;
        }
        let exact = f64::from(lands) * amount / total;
        let whole = exact.floor() as u32;
        result[colour] = whole;
        used += whole;
        remainders.push((colour, exact - f64::from(whole)));
    }
    remainders.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    for (colour, _) in remainders.into_iter().cycle().take((lands - used) as usize) {
        result[colour] += 1;
    }
    result
}

/// The basic lands to add, as counts of Plains, Island, Swamp, Mountain and Forest, so that the
/// main deck reaches `deck_size`.
pub fn suggest(deck_size: u32, cards: &[LandCard]) -> [u32; 5] {
    let needed = deck_size.saturating_sub(cards.len() as u32);
    if needed == 0 {
        return [0; 5];
    }
    let colours = deck_colours(cards);
    let need = colour_need(cards, &colours);
    if need.iter().sum::<f64>() <= 0.0 {
        // No coloured symbols: the same of each.
        return split(needed, [1.0; 5]);
    }
    // Non-basic lands make some colours already, so basics cover only what's missing.
    let mut sources = [0u32; 5];
    let non_basic: Vec<&LandCard> = cards
        .iter()
        .filter(|card| card.land && !card.basic)
        .collect();
    for land in &non_basic {
        for letter in land.identity.chars() {
            if let Some(colour) = COLOURS.iter().position(|colour| *colour == letter) {
                sources[colour] += 1;
            }
        }
    }
    let total_need: f64 = need.iter().sum();
    if sources.iter().all(|source| *source == 0) {
        return split(needed, need);
    }
    let all_lands = f64::from(needed) + non_basic.len() as f64;
    let mut missing = [0.0; 5];
    for colour in 0..5 {
        let short = all_lands * need[colour] / total_need - f64::from(sources[colour]);
        if short > 0.0 {
            missing[colour] = short;
        }
    }
    if missing.iter().all(|short| *short <= 0.0) {
        return split(needed, need);
    }
    split(needed, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spell(cost: &str) -> LandCard {
        LandCard {
            cost: cost.into(),
            ..LandCard::default()
        }
    }

    #[test]
    fn lands_follow_the_colours_the_spells_need() {
        // 36 spells: twenty-four {R} symbols and twelve {B}: two Mountains for each Swamp.
        let mut cards: Vec<LandCard> = (0..24).map(|_| spell("{R}")).collect();
        cards.extend((0..12).map(|_| spell("{1}{B}")));
        assert_eq!(suggest(60, &cards), [0, 0, 8, 16, 0]);
        assert_eq!(suggest(36, &cards), [0; 5], "a full deck needs none");
    }

    #[test]
    fn hybrids_split_between_the_deck_colours_and_split_cards_count_castable_halves() {
        // Green deck: {R/G} is paid with green; Fire // Ice counts only its red half... which
        // the green deck can't cast, so both halves count.
        let cards = vec![spell("{G}"), spell("{R/G}"), spell("{G}{G}")];
        assert_eq!(suggest(7, &cards), [0, 0, 0, 0, 4]);
        let cards = vec![spell("{R}"), spell("{1}{R} // {1}{U}")];
        assert_eq!(
            suggest(4, &cards),
            [0, 0, 0, 2, 0],
            "Fire // Ice needs only Mountains"
        );
    }

    #[test]
    fn non_basic_lands_cover_their_colours_first() {
        let mut cards: Vec<LandCard> = (0..10).map(|_| spell("{G}")).collect();
        cards.extend((0..10).map(|_| spell("{W}")));
        cards.extend((0..4).map(|_| LandCard {
            land: true,
            identity: "G".into(),
            ..LandCard::default()
        }));
        // 16 basics for 20 lands: 10 sources of each colour, 4 green ones already there.
        assert_eq!(suggest(40, &cards), [10, 0, 0, 0, 6]);
    }

    #[test]
    fn colourless_decks_get_the_same_of_each() {
        let cards = vec![spell("{3}"); 5];
        assert_eq!(suggest(15, &cards), [2, 2, 2, 2, 2]);
    }
}
