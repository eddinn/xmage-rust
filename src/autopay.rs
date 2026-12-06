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
/// or one of two colours; how much one tap makes (Urza's Tower with the other two Urza's lands
/// makes three), and whether the land has an ability besides making mana, such as Ghost
/// Quarter's, which is kept untapped where the cost allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: Uuid,
    pub makes: char,
    pub also: Option<char>,
    pub amount: u32,
    pub utility: bool,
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
        // XMage lists a dual land's mana as two abilities, "{T}: Add {R}." and "{T}: Add {G}.",
        // also for one with both basic types, as Stomping Ground (Mountain Forest).
        (_, [first, second]) => match (ability(first)?, ability(second)?) {
            ((first, None), (second, None)) if first != second && first != 'C' && second != 'C' => {
                // Basic types must agree with the abilities they bring.
                match types.as_slice() {
                    [] => Some((first, Some(second))),
                    [one, other]
                        if (*one, *other) == (first, second)
                            || (*one, *other) == (second, first) =>
                    {
                        Some((*one, Some(*other)))
                    }
                    _ => None,
                }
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

/// A rules line without XMage's italics and the parentheses of reminder text.
fn plain(line: &str) -> String {
    line.replace("<i>", "")
        .replace("</i>", "")
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim()
        .to_owned()
}

/// Whether a land has an activated ability besides making mana ("{T}, Sacrifice Ghost
/// Quarter: Destroy target land." or a land that becomes a creature).
pub fn has_other_ability(rules: &str) -> bool {
    rules.lines().map(plain).any(|line| {
        line.split_once(": ").is_some_and(|(cost, effect)| {
            cost.contains('{') && !effect.trim_start().starts_with("Add ")
        })
    })
}

/// How much mana one tap of a land makes: more than one when its ability says so on a
/// condition met now, as Urza's Tower's "If you control an Urza's Mine and an Urza's
/// Power-Plant, add {C}{C}{C} instead." with both on your side (`yours` are the type lines of
/// your permanents). One otherwise.
pub fn land_amount(rules: &str, yours: &[&str]) -> u32 {
    // XMage's type line comes from subtype constants ("Urzas Power Plant"), the rules from
    // the card ("Urza's Power-Plant"): words compare without apostrophes or hyphens.
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase()
            .replace(['\'', '\u{2019}'], "")
            .split(|c: char| c.is_whitespace() || c == '-' || c == '\u{2014}')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let lines: Vec<String> = rules.lines().map(plain).collect();
    for line in &lines {
        let Some(at) = line.find("If you control ") else {
            continue;
        };
        let rest = &line[at + "If you control ".len()..];
        let Some((condition, effect)) = rest.split_once(", add ") else {
            continue;
        };
        let Some(produced) = effect
            .strip_suffix(" instead.")
            .or(effect.strip_suffix(" instead"))
        else {
            continue;
        };
        let amount = produced.matches('{').count() as u32;
        if amount < 2 || produced.matches("{C}").count() as u32 != amount {
            continue;
        }
        let met = condition.split(" and ").all(|part| {
            let part = part.trim();
            let name = part
                .strip_prefix("an ")
                .or_else(|| part.strip_prefix("a "))
                .unwrap_or(part);
            let wanted = words(name);
            !wanted.is_empty()
                && yours.iter().any(|type_line| {
                    let have = words(type_line);
                    wanted.iter().all(|word| have.contains(word))
                })
        });
        if met {
            return amount;
        }
    }
    1
}

/// How a set of lands pays, lower first: lands with other abilities, duals, kept colours,
/// coloured lands, mana wasted, lands, and how scarce their colours are.
type Score = (u32, u32, u32, u32, u32, u32, usize);

/// The lands to tap for the whole cost, in order, or none when these sources can't pay it
/// plainly. Coloured symbols take the sources of their colour first, hybrids the colour there
/// is more of. Colourless symbols and generic mana are then paid together by the set of the
/// remaining lands that is best, in this order: lands with other abilities left untapped,
/// duals left untapped, colours in `keep` (those of the instants and flash cards still in
/// hand, as XMage Nexus's solver keeps them open) left untapped, as few coloured lands as can
/// be, as little mana wasted as can be (a Tower that makes three doesn't pay {1}), as few
/// lands as can be, and the colours there are most of. A land that makes several mana
/// counts them all.
pub fn plan(cost: &[Symbol], sources: &[Source], keep: &[char]) -> Option<Vec<Uuid>> {
    let kept = |source: &Source| {
        keep.contains(&source.makes) || source.also.is_some_and(|also| keep.contains(&also))
    };
    let mut left: Vec<Source> = sources.to_vec();
    let mut chosen = Vec::new();
    // Mana beyond the symbol a coloured land paid, which goes to the generic part.
    let mut spare = 0;
    // A one-kind source of this colour without other abilities, then any one-kind source,
    // then a two-colour one whose other colour the symbols `later` don't need (with {W}{U},
    // Temple Garden pays the white and leaves Hallowed Fountain for the blue), then any
    // two-colour one that makes it.
    let take = |left: &mut Vec<Source>, kind: char, later: &[char]| -> Option<Source> {
        let other = |source: &Source| {
            if source.makes == kind {
                source.also
            } else {
                Some(source.makes)
            }
        };
        let index = left
            .iter()
            .position(|source| source.makes == kind && source.also.is_none() && !source.utility)
            .or_else(|| {
                left.iter()
                    .position(|source| source.makes == kind && source.also.is_none())
            })
            .or_else(|| {
                left.iter().position(|source| {
                    source.makes(kind) && other(source).is_none_or(|other| !later.contains(&other))
                })
            })
            .or_else(|| left.iter().position(|source| source.makes(kind)))?;
        Some(left.remove(index))
    };
    // The colours the coloured and hybrid symbols still to pay need.
    let mut later: Vec<char> = cost
        .iter()
        .flat_map(|symbol| match symbol {
            Symbol::Colour(colour) => vec![*colour],
            Symbol::Hybrid(first, second) => vec![*first, *second],
            _ => Vec::new(),
        })
        .collect();
    let paying = |later: &mut Vec<char>, colours: &[char]| {
        for colour in colours {
            if let Some(index) = later.iter().position(|wanted| wanted == colour) {
                later.remove(index);
            }
        }
    };
    for symbol in cost {
        if let Symbol::Colour(colour) = symbol {
            paying(&mut later, &[*colour]);
            let source = take(&mut left, *colour, &later)?;
            spare += source.amount.saturating_sub(1);
            chosen.push(source.id);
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
            paying(&mut later, &[*first, *second]);
            let source = take(&mut left, colour, &later)?;
            spare += source.amount.saturating_sub(1);
            chosen.push(source.id);
        }
    }
    let colourless = cost
        .iter()
        .filter(|symbol| **symbol == Symbol::Colourless)
        .count() as u32;
    let generic: u32 = cost
        .iter()
        .map(|symbol| match symbol {
            Symbol::Generic(amount) => *amount,
            _ => 0,
        })
        .sum::<u32>()
        .saturating_sub(spare);
    let need = colourless + generic;
    if need == 0 {
        return Some(chosen);
    }
    // Lands alike are interchangeable: group them, keeping the table's order.
    let mut groups: Vec<Vec<Source>> = Vec::new();
    for source in left {
        let alike = |other: &Source| {
            other.makes == source.makes
                && other.also == source.also
                && other.amount == source.amount
                && other.utility == source.utility
        };
        match groups.iter_mut().find(|group| alike(&group[0])) {
            Some(group) => group.push(source),
            None => groups.push(vec![source]),
        }
    }
    // The colours there are most of rank first.
    let plenty = |colour: char| {
        groups
            .iter()
            .filter(|group| group[0].also.is_none() && group[0].makes == colour)
            .map(|group| group.len())
            .sum::<usize>()
    };
    let mut ranked: Vec<char> = COLOURS.to_vec();
    ranked.sort_by_key(|colour| std::cmp::Reverse(plenty(*colour)));
    let rank = |source: &Source| {
        ranked
            .iter()
            .position(|colour| *colour == source.makes)
            .unwrap_or(0)
    };
    let combinations: u64 = groups.iter().map(|group| group.len() as u64 + 1).product();
    if combinations > 200_000 {
        return None;
    }
    let mut counts = vec![0usize; groups.len()];
    let mut best: Option<(Score, Vec<usize>)> = None;
    loop {
        let (mut total, mut plain_colourless) = (0, 0);
        let mut score = (0, 0, 0, 0, 0, 0, 0);
        for (group, &count) in groups.iter().zip(&counts) {
            let source = &group[0];
            let count = count as u32;
            total += source.amount * count;
            if source.makes == 'C' && source.also.is_none() {
                plain_colourless += source.amount * count;
            }
            score.0 += u32::from(source.utility) * count;
            score.1 += u32::from(source.also.is_some()) * count;
            score.2 += u32::from(kept(source)) * count;
            score.3 += u32::from(source.makes != 'C') * count;
            score.5 += count;
            score.6 += rank(source) * count as usize;
        }
        if total >= need && plain_colourless >= colourless {
            score.4 = total - need;
            // Ties keep the table's order: the most lands from the earliest groups.
            let better = match &best {
                None => true,
                Some((known, known_counts)) => {
                    score < *known
                        || (score == *known
                            && counts
                                .iter()
                                .zip(known_counts)
                                .find(|(a, b)| a != b)
                                .is_some_and(|(a, b)| a > b))
                }
            };
            if better {
                best = Some((score, counts.clone()));
            }
        }
        // The next combination of counts.
        let mut index = 0;
        loop {
            if index == groups.len() {
                let (_, counts) = best?;
                let mut picked: Vec<&Source> = groups
                    .iter()
                    .zip(&counts)
                    .flat_map(|(group, &count)| group.iter().take(count))
                    .collect();
                // Colourless lands that make the most first, then the rest in the order above.
                picked.sort_by_key(|source| {
                    (
                        source.utility,
                        source.also.is_some(),
                        source.makes != 'C',
                        kept(source),
                        std::cmp::Reverse(source.amount),
                    )
                });
                chosen.extend(picked.iter().map(|source| source.id));
                return Some(chosen);
            }
            if counts[index] < groups[index].len() {
                counts[index] += 1;
                break;
            }
            counts[index] = 0;
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: u128, makes: char) -> Source {
        Source {
            id: Uuid::from_u128(id),
            makes,
            also: None,
            amount: 1,
            utility: false,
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
        assert_eq!(
            land_mana(
                "Land — Mountain Forest",
                "As Stomping Ground enters, you may pay 2 life. If you don't, it enters tapped.\n{T}: Add {R}.\n{T}: Add {G}."
            ),
            Some(('R', Some('G'))),
            "a dual with both basic types lists their abilities too"
        );
        assert_eq!(
            land_mana("Land — Forest Plains", "{T}: Add {R}.\n{T}: Add {G}."),
            None,
            "basic types that disagree with the abilities"
        );
    }

    #[test]
    fn two_colour_lands_come_after_one_colour_lands() {
        let dual = |id: u128, first: char, second: char| Source {
            id: Uuid::from_u128(id),
            makes: first,
            also: Some(second),
            amount: 1,
            utility: false,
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
        // {W}{U} with Hallowed Fountain (W/U) listed before Temple Garden (G/W).
        let lands = [dual(1, 'W', 'U'), dual(2, 'G', 'W')];
        assert_eq!(
            plan(&[Symbol::Colour('W'), Symbol::Colour('U')], &lands, &[]),
            Some(vec![Uuid::from_u128(2), Uuid::from_u128(1)]),
            "the Garden pays the white, the Fountain the blue"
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

    const TOWER: &str = "{T}: Add {C}. If you control an Urza's Mine and an Urza's Power-Plant, add {C}{C}{C} instead.";
    const MINE: &str = "{T}: Add {C}. If you control an Urza's Power-Plant and an Urza's Tower, add {C}{C} instead.";
    const QUARTER: &str = "{T}: Add {C}.\n{T}, Sacrifice Ghost Quarter: Destroy target land. Its controller may search their library for a basic land card, put it onto the battlefield, then shuffle.";

    fn made(id: u128, makes: char, amount: u32, utility: bool) -> Source {
        Source {
            id: Uuid::from_u128(id),
            makes,
            also: None,
            amount,
            utility,
        }
    }

    fn ids(plan: Option<Vec<Uuid>>) -> Vec<u128> {
        plan.expect("payable")
            .iter()
            .map(|id| id.as_u128())
            .collect()
    }

    #[test]
    fn urzas_lands_make_more_with_the_other_two() {
        // As the client builds type lines from XMage's subtype constants.
        let all = [
            "Land — Urzas Tower",
            "Land — Urzas Mine",
            "Land — Urzas Power Plant",
        ];
        assert_eq!(land_amount(TOWER, &all), 3);
        assert_eq!(land_amount(MINE, &all), 2);
        assert_eq!(
            land_amount(
                TOWER,
                &[
                    "Land — Urza\u{2019}s Tower",
                    "Land — Urza\u{2019}s Mine",
                    "Land — Urza\u{2019}s Power-Plant"
                ]
            ),
            3,
            "apostrophes and hyphens as the rules write them"
        );
        assert_eq!(
            land_amount(TOWER, &["Land — Urzas Tower", "Land — Urzas Mine"]),
            1,
            "without a Power-Plant"
        );
        assert_eq!(land_amount("{T}: Add {C}.", &all), 1);
        assert_eq!(land_mana("Land — Urza's Tower", TOWER), Some(('C', None)));
        assert_eq!(land_mana("Land", QUARTER), Some(('C', None)));
    }

    #[test]
    fn lands_with_other_abilities_are_told_apart() {
        assert!(has_other_ability(QUARTER));
        assert!(has_other_ability(
            "{T}: Add {C}.\n{2}{C}, {T}: Draw a card. Activate only if you have no cards in hand."
        ));
        assert!(!has_other_ability(TOWER));
        assert!(!has_other_ability("<i>({T}: Add {C}.)</i>"));
        assert!(!has_other_ability(
            "Rootbound Crag enters tapped unless you control a Mountain or a Forest.\n{T}: Add {R}.\n{T}: Add {G}."
        ));
    }

    #[test]
    fn tron_pays_without_waste_and_keeps_ghost_quarter() {
        // Ghost Quarter, Wastes, Urza's Tower (3), Urza's Mine (2), in that order on the table.
        let lands = [
            made(1, 'C', 1, true),
            made(2, 'C', 1, false),
            made(3, 'C', 3, false),
            made(4, 'C', 2, false),
        ];
        assert_eq!(
            ids(plan(&[Symbol::Generic(1)], &lands, &[])),
            [2],
            "{{1}} from Wastes"
        );
        assert_eq!(
            ids(plan(&[Symbol::Generic(2)], &lands, &[])),
            [4],
            "{{2}} from the Mine alone"
        );
        assert_eq!(
            ids(plan(&[Symbol::Generic(3)], &lands, &[])),
            [3],
            "{{3}} from the Tower alone"
        );
        assert_eq!(
            ids(plan(&[Symbol::Generic(5)], &lands, &[])),
            [3, 4],
            "{{5}}: Tower and Mine, the Tower first"
        );
        assert_eq!(
            ids(plan(&[Symbol::Generic(6)], &lands, &[])),
            [3, 4, 2],
            "Ghost Quarter only when nothing else will do"
        );
        assert_eq!(ids(plan(&[Symbol::Generic(7)], &lands, &[])), [3, 4, 2, 1]);
        assert_eq!(plan(&[Symbol::Generic(8)], &lands, &[]), None);
        // Thought-Knot Seer, {3}{C}: the Tower pays the {C} and two generic.
        assert_eq!(
            ids(plan(&[Symbol::Generic(3), Symbol::Colourless], &lands, &[])),
            [3, 2],
            "{{3}}{{C}}: Tower and Wastes, Ghost Quarter untapped"
        );
        // A {C} symbol needs a colourless land, not a coloured one.
        let swamp_only = [made(1, 'B', 1, false), made(2, 'B', 1, false)];
        assert_eq!(plan(&[Symbol::Colourless], &swamp_only, &[]), None);
    }
}
