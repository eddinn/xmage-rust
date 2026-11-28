//! Paying mana costs with your lands, as MTG Arena taps them for you. XMage asks for a cost one
//! source at a time ("Pay {1}{W} Healer's Hawk") and lets the player pick each land; this plans
//! the whole payment from lands that make exactly one kind of mana and gives up on anything it
//! can't decide plainly, such as Phyrexian or snow symbols or a land with a choice of colours.
//! The client then chooses the planned lands one prompt at a time, as a click on each would.
use uuid::Uuid;

/// One symbol of a cost still to pay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    /// One of W, U, B, R, G.
    Colour(char),
    /// {C}: colourless mana only.
    Colourless,
    /// Any mana, this many.
    Generic(u32),
    /// Either of two colours, as {W/U}.
    Hybrid(char, char),
}

/// A mana source you may tap: its object and the one kind of mana it makes (W, U, B, R, G or C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: Uuid,
    pub makes: char,
}

const COLOURS: [char; 5] = ['W', 'U', 'B', 'R', 'G'];

/// The cost in XMage's payment message: the symbols after "Pay " up to the first other text.
/// None when a symbol isn't one this plans for.
pub fn remaining_cost(message: &str) -> Option<Vec<Symbol>> {
    let mut rest = message.trim().strip_prefix("Pay ")?.trim_start();
    let mut symbols = Vec::new();
    while let Some(after) = rest.strip_prefix('{') {
        let close = after.find('}')?;
        let inner = &after[..close];
        let colour = |text: &str| {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(colour), None) if COLOURS.contains(&colour) => Some(colour),
                _ => None,
            }
        };
        let symbol = if let Ok(amount) = inner.parse::<u32>() {
            Symbol::Generic(amount)
        } else if inner == "C" {
            Symbol::Colourless
        } else if let Some(colour) = colour(inner) {
            Symbol::Colour(colour)
        } else if let Some((first, second)) = inner.split_once('/')
            && let (Some(first), Some(second)) = (colour(first), colour(second))
        {
            Symbol::Hybrid(first, second)
        } else {
            return None;
        };
        if symbol != Symbol::Generic(0) {
            symbols.push(symbol);
        }
        rest = &after[close + 1..];
    }
    (!symbols.is_empty()).then_some(symbols)
}

/// The one kind of mana a land makes, from its type line or a single "{T}: Add {X}." ability;
/// none for a land with a choice of mana, a cost besides tapping, or more than one ability.
pub fn single_mana(type_line: &str, rules: &str) -> Option<char> {
    let basic = [
        ("Plains", 'W'),
        ("Island", 'U'),
        ("Swamp", 'B'),
        ("Mountain", 'R'),
        ("Forest", 'G'),
    ];
    let types: Vec<char> = basic
        .iter()
        .filter(|(name, _)| type_line.split_whitespace().any(|word| word == *name))
        .map(|(_, colour)| *colour)
        .collect();
    let abilities: Vec<&str> = rules
        .lines()
        .flat_map(|line| line.split(". "))
        .filter(|part| part.contains("Add {"))
        .collect();
    match (types.as_slice(), abilities.as_slice()) {
        ([colour], []) => Some(*colour),
        ([colour], [ability]) if ability.contains(&format!("Add {{{colour}}}")) => Some(*colour),
        ([], [ability]) => {
            let ability = ability.trim().trim_end_matches('.');
            let produced = ability.strip_prefix("{T}: Add ")?;
            let symbol = produced.strip_prefix('{')?.strip_suffix('}')?;
            let mut chars = symbol.chars();
            match (chars.next(), chars.next()) {
                (Some(kind), None) if COLOURS.contains(&kind) || kind == 'C' => Some(kind),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The lands to tap for the whole cost, in order, or none when these sources can't pay it
/// plainly. Coloured symbols take the sources of their colour first, hybrids the colour there
/// is more of, and generic mana what is left, colourless first and then the colour there is
/// most of, keeping scarce colours for later.
pub fn plan(cost: &[Symbol], sources: &[Source]) -> Option<Vec<Uuid>> {
    let mut left: Vec<Source> = sources.to_vec();
    let mut chosen = Vec::new();
    let take = |left: &mut Vec<Source>, kind: char| -> Option<Uuid> {
        let index = left.iter().position(|source| source.makes == kind)?;
        Some(left.remove(index).id)
    };
    for symbol in cost {
        match symbol {
            Symbol::Colour(colour) => chosen.push(take(&mut left, *colour)?),
            Symbol::Colourless => chosen.push(take(&mut left, 'C')?),
            Symbol::Hybrid(..) | Symbol::Generic(_) => {}
        }
    }
    for symbol in cost {
        if let Symbol::Hybrid(first, second) = symbol {
            let count = |kind: char| left.iter().filter(|source| source.makes == kind).count();
            let colour = if count(*first) >= count(*second) {
                *first
            } else {
                *second
            };
            chosen.push(take(&mut left, colour)?);
        }
    }
    let generic: u32 = cost
        .iter()
        .map(|symbol| match symbol {
            Symbol::Generic(amount) => *amount,
            _ => 0,
        })
        .sum();
    for _ in 0..generic {
        let index = left
            .iter()
            .enumerate()
            .min_by_key(|(_, source)| {
                let same = left
                    .iter()
                    .filter(|other| other.makes == source.makes)
                    .count();
                // Colourless first, then the colour there is most of.
                (source.makes != 'C', std::cmp::Reverse(same))
            })
            .map(|(index, _)| index)?;
        chosen.push(left.remove(index).id);
    }
    Some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: u128, makes: char) -> Source {
        Source {
            id: Uuid::from_u128(id),
            makes,
        }
    }

    #[test]
    fn costs_read_from_the_payment_message() {
        assert_eq!(
            remaining_cost("Pay {1}{W} Healer's Hawk [27f]"),
            Some(vec![Symbol::Generic(1), Symbol::Colour('W')])
        );
        assert_eq!(
            remaining_cost("Pay {W/U}{C}"),
            Some(vec![Symbol::Hybrid('W', 'U'), Symbol::Colourless])
        );
        assert_eq!(
            remaining_cost("Pay {W/P} Dismember"),
            None,
            "Phyrexian is left to you"
        );
        assert_eq!(remaining_cost("Pay {S}"), None);
        assert_eq!(remaining_cost("Choose a target"), None);
    }

    #[test]
    fn lands_that_make_one_kind_of_mana() {
        assert_eq!(
            single_mana("Basic Land — Plains", "({T}: Add {W}.)"),
            Some('W')
        );
        assert_eq!(single_mana("Basic Land — Swamp", ""), Some('B'));
        assert_eq!(single_mana("Land", "{T}: Add {C}."), Some('C'));
        assert_eq!(
            single_mana("Land", "{T}: Add {R} or {G}."),
            None,
            "a choice of colours is left to you"
        );
        assert_eq!(
            single_mana("Land — Forest Plains", ""),
            None,
            "two basic types"
        );
        assert_eq!(
            single_mana("Land", "{T}: Add {C}.\n{1}, {T}: Add {B}."),
            None,
            "more than one ability"
        );
    }

    #[test]
    fn payments_use_colours_first_and_keep_colours_apart() {
        let lands = [
            source(1, 'W'),
            source(2, 'B'),
            source(3, 'B'),
            source(4, 'C'),
        ];
        assert_eq!(
            plan(&[Symbol::Generic(1), Symbol::Colour('W')], &lands),
            Some(vec![Uuid::from_u128(1), Uuid::from_u128(4)]),
            "white from the Plains, the generic from the colourless land"
        );
        let more = [
            source(1, 'W'),
            source(2, 'B'),
            source(3, 'B'),
            source(5, 'B'),
            source(4, 'C'),
        ];
        assert_eq!(
            plan(&[Symbol::Generic(2), Symbol::Colour('W')], &more),
            Some(vec![
                Uuid::from_u128(1),
                Uuid::from_u128(4),
                Uuid::from_u128(2)
            ]),
            "generic from the colourless land, then from black, the colour there is most of"
        );
        assert_eq!(
            plan(&[Symbol::Colour('G')], &lands),
            None,
            "no green source"
        );
        assert_eq!(
            plan(&[Symbol::Generic(5)], &lands),
            None,
            "not enough sources"
        );
        assert_eq!(
            plan(&[Symbol::Hybrid('W', 'B')], &lands),
            Some(vec![Uuid::from_u128(2)]),
            "the colour there is more of"
        );
    }
}
