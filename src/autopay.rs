//! Paying mana costs with your lands, as MTG Arena taps them for you. XMage asks for a cost one
//! source at a time ("Pay {1}{W} Healer's Hawk") and lets the player pick each land; this plans
//! the whole payment from lands that make one kind of mana, or one of two colours, and gives up
//! on anything it can't decide plainly, such as Phyrexian or snow symbols. XMage picks a
//! two-colour land's ability itself when only one of its colours is still owed
//! (`ManaUtil.tryToAutoPay`), so those lands pay coloured symbols after the one-colour lands,
//! and generic mana last; when XMage asks which ability anyway, the player chooses.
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

/// A mana source you may tap: its object and the kind of mana it makes (W, U, B, R, G or C),
/// or one of two colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: Uuid,
    pub makes: char,
    pub also: Option<char>,
}

impl Source {
    fn makes(&self, kind: char) -> bool {
        self.makes == kind || self.also == Some(kind)
    }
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

/// The mana a land makes, from its basic land types or a single "{T}: Add {X}." or "{T}: Add
/// {X} or {Y}." ability: one kind, or one of two colours. None for a cost besides tapping,
/// more than one ability, or anything else.
pub fn land_mana(type_line: &str, rules: &str) -> Option<(char, Option<char>)> {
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
    let kind = |symbol: &str| {
        let inner = symbol.trim().strip_prefix('{')?.strip_suffix('}')?;
        let mut chars = inner.chars();
        match (chars.next(), chars.next()) {
            (Some(kind), None) if COLOURS.contains(&kind) || kind == 'C' => Some(kind),
            _ => None,
        }
    };
    // A reminder in parentheses, as basic lands carry, is the same ability.
    let ability = |text: &str| {
        let text = text.trim().trim_start_matches('(').trim_end_matches(')');
        let produced = text.trim_end_matches('.').strip_prefix("{T}: Add ")?;
        match produced.split_once(" or ") {
            Some((first, second)) => {
                let (first, second) = (kind(first)?, kind(second)?);
                (first != 'C' && second != 'C').then_some((first, Some(second)))
            }
            None => kind(produced).map(|kind| (kind, None)),
        }
    };
    match (types.as_slice(), abilities.as_slice()) {
        ([colour], []) => Some((*colour, None)),
        ([first, second], []) => Some((*first, Some(*second))),
        // XMage lists a dual land's mana as two abilities, "{T}: Add {R}." and "{T}: Add {G}.".
        ([], [first, second]) => match (ability(first)?, ability(second)?) {
            ((first, None), (second, None)) if first != second && first != 'C' && second != 'C' => {
                Some((first, Some(second)))
            }
            _ => None,
        },
        (_, [text]) => {
            let found = ability(text)?;
            // A basic type must agree with the ability it brings.
            let agrees = match types.as_slice() {
                [] => true,
                [colour] => found == (*colour, None),
                [first, second] => {
                    found == (*first, Some(*second)) || found == (*second, Some(*first))
                }
                _ => false,
            };
            agrees.then_some(found)
        }
        _ => None,
    }
}

/// The colours a card's mana cost asks for ("{1}{U}{R/G}" asks for U, R and G), for keeping
/// them open while paying something else.
pub fn colours_in(mana: &str) -> Vec<char> {
    let mut colours = Vec::new();
    for symbol in mana
        .split('{')
        .filter_map(|part| part.split_once('}'))
        .map(|(inner, _)| inner)
    {
        for colour in symbol.split('/').filter_map(|part| {
            let mut chars = part.chars();
            match (chars.next(), chars.next()) {
                (Some(colour), None) if COLOURS.contains(&colour) => Some(colour),
                _ => None,
            }
        }) {
            if !colours.contains(&colour) {
                colours.push(colour);
            }
        }
    }
    colours
}

/// The lands to tap for the whole cost, in order, or none when these sources can't pay it
/// plainly. Coloured symbols take the sources of their colour first, hybrids the colour there
/// is more of, and generic mana what is left, colourless first and then the colour there is
/// most of, keeping scarce colours for later. Colours in `keep` (those of the instants and
/// flash cards still in hand, as XMage Nexus's solver keeps them open) are spent last where
/// the cost allows: a hybrid takes the other colour, and generic mana other lands first.
pub fn plan(cost: &[Symbol], sources: &[Source], keep: &[char]) -> Option<Vec<Uuid>> {
    let kept = |source: &Source| {
        keep.contains(&source.makes) || source.also.is_some_and(|also| keep.contains(&also))
    };
    let mut left: Vec<Source> = sources.to_vec();
    let mut chosen = Vec::new();
    // A one-kind source of this kind, or else a two-colour one that makes it.
    let take = |left: &mut Vec<Source>, kind: char| -> Option<Uuid> {
        let index = left
            .iter()
            .position(|source| source.makes == kind && source.also.is_none())
            .or_else(|| left.iter().position(|source| source.makes(kind)))?;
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
            let count = |kind: char| left.iter().filter(|source| source.makes(kind)).count();
            let colour = match (keep.contains(first), keep.contains(second)) {
                (true, false) if count(*second) > 0 => *second,
                (false, true) if count(*first) > 0 => *first,
                _ if count(*first) >= count(*second) => *first,
                _ => *second,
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
                    .filter(|other| other.makes == source.makes && other.also.is_none())
                    .count();
                // One-kind sources first, colourless before colours, colours kept open for
                // instants after the others, then the colour there is most of; two-colour
                // lands last, as XMage may ask which colour they give.
                (
                    source.also.is_some(),
                    source.makes != 'C',
                    kept(source),
                    std::cmp::Reverse(same),
                )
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
            also: None,
        }
    }

    #[test]
    fn colours_for_instants_in_hand_stay_open() {
        assert_eq!(colours_in("{1}{U}{R/G}"), ['U', 'R', 'G']);
        assert_eq!(colours_in("{2}{C}"), Vec::<char>::new());
        let lands = [
            source(1, 'U'),
            source(2, 'U'),
            source(3, 'R'),
            source(4, 'R'),
            source(5, 'R'),
        ];
        // A {2}{R} spell with Counterspell ({U}{U}) in hand.
        let spell = [Symbol::Generic(2), Symbol::Colour('R')];
        let tapped = |keep: &[char]| {
            let mut ids: Vec<u128> = plan(&spell, &lands, keep)
                .expect("payable")
                .iter()
                .map(|id| id.as_u128())
                .collect();
            ids.sort_unstable();
            ids
        };
        assert!(
            tapped(&[]).contains(&1),
            "an Island goes when nothing is kept"
        );
        assert_eq!(
            tapped(&['U']),
            [3, 4, 5],
            "both Islands stay open for Counterspell"
        );
        assert_eq!(
            plan(&[Symbol::Hybrid('U', 'R')], &lands, &['U']).map(|ids| ids[0].as_u128()),
            Some(3),
            "a hybrid pays with the colour not kept"
        );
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
    fn lands_and_the_mana_they_make() {
        assert_eq!(
            land_mana("Basic Land — Plains", "({T}: Add {W}.)"),
            Some(('W', None))
        );
        assert_eq!(land_mana("Basic Land — Swamp", ""), Some(('B', None)));
        assert_eq!(land_mana("Land", "{T}: Add {C}."), Some(('C', None)));
        assert_eq!(
            land_mana("Land", "{T}: Add {R} or {G}."),
            Some(('R', Some('G'))),
            "a land with a choice of two colours"
        );
        assert_eq!(
            land_mana("Land — Forest Plains", ""),
            Some(('W', Some('G'))),
            "two basic types, in WUBRG order"
        );
        assert_eq!(
            land_mana("Land", "{T}: Add {C}.\n{1}, {T}: Add {B}."),
            None,
            "more than one ability"
        );
        assert_eq!(land_mana("Land", "{T}: Add one mana of any color."), None);
        assert_eq!(
            land_mana(
                "Land",
                "Rootbound Crag enters tapped unless you control a Mountain or a Forest.\n{T}: Add {R}.\n{T}: Add {G}."
            ),
            Some(('R', Some('G'))),
            "a dual land as XMage lists it: two abilities"
        );
    }

    #[test]
    fn two_colour_lands_come_after_one_colour_lands() {
        let dual = |id: u128, first: char, second: char| Source {
            id: Uuid::from_u128(id),
            makes: first,
            also: Some(second),
        };
        let lands = [dual(1, 'R', 'G'), source(2, 'R'), dual(3, 'R', 'G')];
        assert_eq!(
            plan(&[Symbol::Colour('R'), Symbol::Colour('G')], &lands, &[]),
            Some(vec![Uuid::from_u128(2), Uuid::from_u128(1)]),
            "red from the Mountain, green from a dual"
        );
        assert_eq!(
            plan(&[Symbol::Generic(1), Symbol::Colour('G')], &lands, &[]),
            Some(vec![Uuid::from_u128(1), Uuid::from_u128(2)]),
            "generic from the Mountain before the other dual"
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
            plan(&[Symbol::Generic(1), Symbol::Colour('W')], &lands, &[]),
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
            plan(&[Symbol::Generic(2), Symbol::Colour('W')], &more, &[]),
            Some(vec![
                Uuid::from_u128(1),
                Uuid::from_u128(4),
                Uuid::from_u128(2)
            ]),
            "generic from the colourless land, then from black, the colour there is most of"
        );
        assert_eq!(
            plan(&[Symbol::Colour('G')], &lands, &[]),
            None,
            "no green source"
        );
        assert_eq!(
            plan(&[Symbol::Generic(5)], &lands, &[]),
            None,
            "not enough sources"
        );
        assert_eq!(
            plan(&[Symbol::Hybrid('W', 'B')], &lands, &[]),
            Some(vec![Uuid::from_u128(2)]),
            "the colour there is more of"
        );
    }
}
