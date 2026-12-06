//! Deck legality by format, as the stock deck editor's legality panel shows it
//! (`deckeditor/DeckLegalityPanel.java`), from the rules of XMage's validators in the server's
//! `mage-deck-constructed` jar: deck and sideboard sizes, copies, singleton, commanders and
//! colour identity exactly; banned, restricted and legal sets from Scryfall's legality data in
//! the catalogue, which follows the current lists rather than XMage 1.4.63's. XMage still checks
//! a deck when it takes a seat.
use std::collections::HashMap;

use crate::catalogue::CardRules;
use crate::deck::{Deck, Zone};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// At least 60 cards, at most 15 in the sideboard, at most four copies.
    Constructed,
    /// 100 cards with the commanders, singleton, commanders and a companion in the sideboard.
    Commander,
    /// 60 cards with the brawler, singleton, the brawler and a companion in the sideboard.
    Brawl,
    /// 60 cards with the oathbreaker and its signature spell in the sideboard, singleton.
    Oathbreaker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// The badge's name.
    pub name: &'static str,
    /// XMage's deck type, as tables name it.
    pub xmage: &'static str,
    /// Scryfall's key in each card's legalities.
    pub legality: &'static str,
    pub kind: Kind,
}

/// The formats the badges cover: the stock panel's, less those Scryfall has no data for.
pub const FORMATS: [Format; 10] = [
    Format {
        name: "Standard",
        xmage: "Constructed - Standard",
        legality: "standard",
        kind: Kind::Constructed,
    },
    Format {
        name: "Pioneer",
        xmage: "Constructed - Pioneer",
        legality: "pioneer",
        kind: Kind::Constructed,
    },
    Format {
        name: "Modern",
        xmage: "Constructed - Modern",
        legality: "modern",
        kind: Kind::Constructed,
    },
    Format {
        name: "Legacy",
        xmage: "Constructed - Legacy",
        legality: "legacy",
        kind: Kind::Constructed,
    },
    Format {
        name: "Vintage",
        xmage: "Constructed - Vintage",
        legality: "vintage",
        kind: Kind::Constructed,
    },
    Format {
        name: "Pauper",
        xmage: "Constructed - Pauper",
        legality: "pauper",
        kind: Kind::Constructed,
    },
    Format {
        name: "Historic",
        xmage: "Constructed - Historic",
        legality: "historic",
        kind: Kind::Constructed,
    },
    Format {
        name: "Commander",
        xmage: "Variant Magic - Commander",
        legality: "commander",
        kind: Kind::Commander,
    },
    Format {
        name: "Oathbreaker",
        xmage: "Variant Magic - Oathbreaker",
        legality: "oathbreaker",
        kind: Kind::Oathbreaker,
    },
    Format {
        name: "Brawl",
        xmage: "Variant Magic - Brawl",
        legality: "standardbrawl",
        kind: Kind::Brawl,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The card it concerns, by name, or none for the deck as a whole.
    pub card: Option<String>,
    pub text: String,
    /// Only the deck's size is off: the deck is incomplete rather than illegal.
    pub size: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Legal,
    /// Only the size is off, as the stock panel's "partly valid".
    Incomplete,
    NotLegal,
    /// The catalogue has no legality data yet.
    Unknown,
}

pub struct Check {
    pub verdict: Verdict,
    pub problems: Vec<Problem>,
}

fn deck_problem(text: String, size: bool) -> Problem {
    Problem {
        card: None,
        text,
        size,
    }
}

fn card_problem(card: &str, text: String) -> Problem {
    Problem {
        card: Some(card.to_owned()),
        text,
        size: false,
    }
}

/// Each of a deck's cards' rules by name from the catalogue, or none before a catalogue
/// refresh has stored them.
pub fn deck_rules(
    store: &crate::catalogue::Store,
    deck: &Deck,
) -> Option<HashMap<String, CardRules>> {
    store.has_card_rules().unwrap_or(false).then(|| {
        let mut rules = HashMap::new();
        for entry in deck
            .section(crate::deck::Zone::Main)
            .entries
            .iter()
            .chain(&deck.section(crate::deck::Zone::Sideboard).entries)
        {
            if let Ok(Some(card)) = store.card_rules(&entry.name) {
                rules.insert(entry.name.clone(), card);
            }
        }
        rules
    })
}

/// Checks a deck against a format. `rules` holds each card's rules by name; `None` when the
/// catalogue hasn't stored any yet.
pub fn check(deck: &Deck, format: &Format, rules: Option<&HashMap<String, CardRules>>) -> Check {
    let Some(rules) = rules else {
        return Check {
            verdict: Verdict::Unknown,
            problems: vec![deck_problem(
                "Refresh the card catalogue to check formats.".into(),
                false,
            )],
        };
    };
    let main = deck.section(Zone::Main);
    let sideboard = deck.section(Zone::Sideboard);
    let main_total = main.total();
    let side_total = sideboard.total();
    let mut problems = Vec::new();

    // Copies by name across main deck and sideboard, in the deck's order.
    let mut copies: Vec<(&str, u64)> = Vec::new();
    for entry in main.entries.iter().chain(&sideboard.entries) {
        match copies.iter_mut().find(|(name, _)| *name == entry.name) {
            Some((_, total)) => *total += u64::from(entry.quantity),
            None => copies.push((&entry.name, u64::from(entry.quantity))),
        }
    }
    let singleton = format.kind != Kind::Constructed;
    for (name, total) in &copies {
        let Some(card) = rules.get(*name) else {
            problems.push(card_problem(
                name,
                format!("{name} has no legality data in the catalogue."),
            ));
            continue;
        };
        match card.legal.get(format.legality).map(String::as_str) {
            None => problems.push(card_problem(
                name,
                format!("{name} isn't legal in {}.", format.name),
            )),
            Some("banned") => problems.push(card_problem(
                name,
                format!("{name} is banned in {}.", format.name),
            )),
            Some("restricted") if *total > 1 => problems.push(card_problem(
                name,
                format!(
                    "{name} is restricted in {} to one copy; the deck has {total}.",
                    format.name
                ),
            )),
            _ => {}
        }
        let limit = match card.copies {
            Some(0) => None,
            Some(own) => Some(u64::from(own)),
            None if singleton => Some(1),
            None => Some(4),
        };
        if let Some(limit) = limit
            && *total > limit
        {
            problems.push(card_problem(
                name,
                format!("{name}: {total} copies, at most {limit}."),
            ));
        }
    }

    match format.kind {
        Kind::Constructed => {
            if main_total < 60 {
                problems.push(deck_problem(
                    format!("The main deck needs at least 60 cards; it has {main_total}."),
                    true,
                ));
            }
            if side_total > 15 {
                problems.push(deck_problem(
                    format!("The sideboard holds at most 15 cards; it has {side_total}."),
                    false,
                ));
            }
        }
        Kind::Commander | Kind::Brawl | Kind::Oathbreaker => {
            let companions = sideboard
                .entries
                .iter()
                .filter(|entry| rules.get(&entry.name).is_some_and(|card| card.companion))
                .map(|entry| u64::from(entry.quantity))
                .sum::<u64>();
            let leaders = side_total - companions;
            let size = if format.kind == Kind::Commander {
                100
            } else {
                60
            };
            let wanted = size + companions.min(1);
            let total = main_total + side_total;
            if total != wanted {
                problems.push(deck_problem(
                    format!(
                        "The deck needs {wanted} cards with its {}; it has {total}.",
                        leader_word(format.kind)
                    ),
                    total < wanted,
                ));
            }
            let leaders_ok = match format.kind {
                Kind::Commander => (1..=2).contains(&leaders),
                Kind::Brawl => leaders == 1,
                _ => leaders == 2 || leaders == 4,
            };
            if !leaders_ok || companions > 1 {
                problems.push(deck_problem(
                    match format.kind {
                        Kind::Oathbreaker => "The sideboard holds the oathbreaker and its signature spell (two of each with partners).".into(),
                        _ => format!(
                            "The sideboard holds only the {} and at most one companion.",
                            leader_word(format.kind)
                        ),
                    },
                    false,
                ));
            }
            // Each card leading can lead, and two lead together only as partners or a
            // commander that chooses a Background with one (known after a catalogue refresh).
            let leading: Vec<(&str, crate::catalogue::Leader)> = sideboard
                .entries
                .iter()
                .filter_map(|entry| {
                    let card = rules.get(&entry.name)?;
                    (!card.companion).then_some((entry.name.as_str(), card.leader.clone()?))
                })
                .collect();
            if matches!(format.kind, Kind::Commander | Kind::Brawl) {
                let chooser = leading.iter().any(|(_, leader)| leader.chooses_background);
                for (name, leader) in &leading {
                    let can = match format.kind {
                        Kind::Brawl => leader.brawler,
                        _ => leader.commander || (leader.background && chooser),
                    };
                    if !can {
                        problems.push(card_problem(
                            name,
                            format!("{name} can't be your {}.", leader_word(format.kind)),
                        ));
                    }
                }
                if let [(first, a), (second, b)] = leading.as_slice()
                    && format.kind == Kind::Commander
                    && !a.pairs(first, b, second)
                    && !(a.chooses_background && b.background)
                    && !(b.chooses_background && a.background)
                {
                    problems.push(deck_problem(
                        format!(
                            "{first} and {second} can lead together only as partners, or a \
                             commander that chooses a Background with one."
                        ),
                        false,
                    ));
                }
            }
            // Every card fits the colours of the cards that lead the deck.
            let identity: String = sideboard
                .entries
                .iter()
                .filter_map(|entry| rules.get(&entry.name))
                .filter(|card| !card.companion)
                .flat_map(|card| card.identity.chars())
                .collect();
            if leaders > 0 {
                for entry in &main.entries {
                    if let Some(card) = rules.get(&entry.name)
                        && let Some(outside) = card
                            .identity
                            .chars()
                            .find(|colour| !identity.contains(*colour))
                    {
                        problems.push(card_problem(
                            &entry.name,
                            format!(
                                "{} is outside the {}'s colours ({outside}).",
                                entry.name,
                                leader_word(format.kind)
                            ),
                        ));
                    }
                }
            }
        }
    }

    let verdict = if problems.is_empty() {
        Verdict::Legal
    } else if problems.iter().all(|problem| problem.size) {
        Verdict::Incomplete
    } else {
        Verdict::NotLegal
    };
    Check { verdict, problems }
}

fn leader_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Commander => "commander",
        Kind::Brawl => "brawler",
        Kind::Oathbreaker => "oathbreaker",
        Kind::Constructed => "deck",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Entry;

    fn rules(legal: &[(&str, &str)], identity: &str, copies: Option<u16>) -> CardRules {
        CardRules {
            legal: legal
                .iter()
                .map(|(format, status)| ((*format).to_owned(), (*status).to_owned()))
                .collect(),
            identity: identity.into(),
            copies,
            companion: false,
            leader: None,
        }
    }

    fn deck(main: &[(&str, u16)], sideboard: &[(&str, u16)]) -> Deck {
        let mut deck = Deck::new("Test".into());
        for (zone, cards) in [(Zone::Main, main), (Zone::Sideboard, sideboard)] {
            for (index, (name, quantity)) in cards.iter().enumerate() {
                deck.add_printing(
                    zone,
                    Entry {
                        set_code: "TST".into(),
                        number: index.to_string(),
                        name: (*name).into(),
                        quantity: *quantity,
                    },
                )
                .unwrap();
            }
        }
        deck
    }

    fn format(name: &str) -> Format {
        *FORMATS.iter().find(|format| format.name == name).unwrap()
    }

    #[test]
    fn constructed_decks_check_size_copies_bans_and_restrictions() {
        let everywhere = [
            ("modern", "legal"),
            ("vintage", "legal"),
            ("legacy", "legal"),
        ];
        let mut cards = HashMap::from([
            ("Mountain".to_owned(), rules(&everywhere, "R", Some(0))),
            ("Lightning Bolt".to_owned(), rules(&everywhere, "R", None)),
            (
                "Black Lotus".to_owned(),
                rules(&[("vintage", "restricted"), ("legacy", "banned")], "", None),
            ),
        ]);
        let burn = deck(
            &[("Mountain", 20), ("Lightning Bolt", 4), ("Black Lotus", 1)],
            &[],
        );
        let modern = check(&burn, &format("Modern"), Some(&cards));
        assert_eq!(modern.verdict, Verdict::NotLegal);
        let texts: Vec<_> = modern
            .problems
            .iter()
            .map(|problem| problem.text.as_str())
            .collect();
        assert_eq!(
            texts,
            [
                "Black Lotus isn't legal in Modern.",
                "The main deck needs at least 60 cards; it has 25."
            ]
        );
        let legacy = check(&burn, &format("Legacy"), Some(&cards));
        assert!(
            legacy
                .problems
                .iter()
                .any(|problem| problem.text == "Black Lotus is banned in Legacy.")
        );

        let full = deck(
            &[("Mountain", 50), ("Lightning Bolt", 9), ("Black Lotus", 2)],
            &[],
        );
        let vintage = check(&full, &format("Vintage"), Some(&cards));
        let texts: Vec<_> = vintage
            .problems
            .iter()
            .map(|problem| problem.text.as_str())
            .collect();
        assert_eq!(
            texts,
            [
                "Lightning Bolt: 9 copies, at most 4.",
                "Black Lotus is restricted in Vintage to one copy; the deck has 2.",
            ],
            "basic lands may have any number"
        );

        cards.remove("Black Lotus");
        let short = deck(&[("Mountain", 40), ("Lightning Bolt", 4)], &[]);
        assert_eq!(
            check(&short, &format("Modern"), Some(&cards)).verdict,
            Verdict::Incomplete
        );
        assert_eq!(
            check(&short, &format("Modern"), None).verdict,
            Verdict::Unknown
        );
    }

    #[test]
    fn commander_decks_check_singleton_size_and_colour_identity() {
        let legal = [("commander", "legal")];
        let cards = HashMap::from([
            ("Krenko, Mob Boss".to_owned(), rules(&legal, "R", None)),
            ("Mountain".to_owned(), rules(&legal, "R", Some(0))),
            ("Sol Ring".to_owned(), rules(&legal, "", None)),
            ("Counterspell".to_owned(), rules(&legal, "U", None)),
            ("Relentless Rats".to_owned(), rules(&legal, "B", Some(0))),
        ]);
        let goblins = deck(
            &[("Mountain", 97), ("Sol Ring", 2)],
            &[("Krenko, Mob Boss", 1)],
        );
        let result = check(&goblins, &format("Commander"), Some(&cards));
        let texts: Vec<_> = result
            .problems
            .iter()
            .map(|problem| problem.text.as_str())
            .collect();
        assert_eq!(texts, ["Sol Ring: 2 copies, at most 1."]);

        let off_colour = deck(
            &[("Mountain", 98), ("Counterspell", 1)],
            &[("Krenko, Mob Boss", 1)],
        );
        let result = check(&off_colour, &format("Commander"), Some(&cards));
        assert_eq!(
            result.problems[0].text,
            "Counterspell is outside the commander's colours (U)."
        );
        assert_eq!(result.problems[0].card.as_deref(), Some("Counterspell"));

        // Which cards can lead, once the catalogue knows.
        let leading_with = |type_line: &str, text: &str, stats: &str| CardRules {
            leader: Some(crate::catalogue::Leader::of(type_line, text, stats)),
            ..rules(&legal, "G", None)
        };
        let leading = |type_line: &str, text: &str| leading_with(type_line, text, "");
        let mut cards = cards;
        cards.insert(
            "Llanowar Elves".into(),
            leading("Creature — Elf Druid", "{T}: Add {G}."),
        );
        cards.insert(
            "Forest".into(),
            CardRules {
                identity: "G".into(),
                ..rules(&legal, "G", Some(0))
            },
        );
        cards.insert(
            "Thrasios, Triton Hero".into(),
            leading(
                "Legendary Creature — Merfolk Wizard",
                "{4}: Scry 1.\nPartner",
            ),
        );
        cards.insert(
            "Tymna the Weaver".into(),
            leading("Legendary Creature — Human Cleric", "Lifelink\nPartner"),
        );
        cards.insert(
            "Wilson, Refined Grizzly".into(),
            leading(
                "Legendary Creature — Bear Warrior",
                "Choose a Background (You can have a Background as a second commander.)",
            ),
        );
        cards.insert(
            "Raised by Giants".into(),
            leading(
                "Legendary Enchantment — Background",
                "Commander creatures you own have base power and toughness 10/10.",
            ),
        );
        cards.insert(
            "Ghalta, Primal Hunger".into(),
            leading("Legendary Creature — Elder Dinosaur", "Trample"),
        );
        cards.insert(
            "Toothy, Imaginary Friend".into(),
            leading(
                "Legendary Creature — Illusion",
                "Partner with Pir, Imaginative Rascal (When this creature enters, target player \
                 may put Pir into their hand from their library, then shuffle.)",
            ),
        );
        cards.insert(
            "Pir, Imaginative Rascal".into(),
            leading(
                "Legendary Creature — Human",
                "Partner with Toothy, Imaginary Friend (When this creature enters, target player \
                 may put Toothy into their hand from their library, then shuffle.)",
            ),
        );
        cards.insert(
            "Vial Smasher the Fierce".into(),
            leading(
                "Legendary Creature — Goblin Berserker",
                "Partner (You can have two commanders if both have partner.)",
            ),
        );
        cards.insert(
            "Grist, the Hunger Tide".into(),
            leading(
                "Legendary Planeswalker — Grist",
                "As long as Grist, the Hunger Tide isn't on the battlefield, it's a 1/1 Insect \
                 creature in addition to its other types.",
            ),
        );
        cards.insert(
            "Parhelion II".into(),
            leading("Legendary Artifact — Vehicle", "Flying, vigilance\nCrew 4"),
        );
        // Scryfall's text and stats.
        cards.insert(
            "The Seriema".into(),
            leading_with(
                "Legendary Artifact — Spacecraft",
                "When The Seriema enters, search your library for a legendary creature card, \
                 reveal it, put it into your hand, then shuffle.\nStation (Tap another creature \
                 you control: Put charge counters equal to its power on this Spacecraft. Station \
                 only as a sorcery. It's an artifact creature at 7+.)\n7+ | Flying\nOther tapped \
                 legendary creatures you control have indestructible.",
                "5 / 5",
            ),
        );
        cards.insert(
            "The Eternity Elevator".into(),
            leading_with(
                "Legendary Artifact — Spacecraft",
                "{T}: Add {C}{C}{C}.\nStation (Tap another creature you control: Put charge \
                 counters equal to its power on this Spacecraft. Station only as a sorcery.)\n20+ \
                 | {T}: Add X mana of any one color.",
                "",
            ),
        );
        cards.insert(
            "The Tenth Doctor".into(),
            leading("Legendary Creature — Time Lord Doctor", "Allons-y!"),
        );
        cards.insert(
            "Rose Tyler".into(),
            leading(
                "Legendary Creature — Human",
                "Doctor's companion (You can have two commanders if the other is the Doctor.)",
            ),
        );
        let led_by = |leaders: &[&str]| {
            let side: Vec<(&str, u16)> = leaders.iter().map(|name| (*name, 1)).collect();
            let main = [("Forest", 100 - leaders.len() as u16)];
            check(&deck(&main, &side), &format("Commander"), Some(&cards))
        };
        let result = led_by(&["Llanowar Elves"]);
        assert_eq!(result.verdict, Verdict::NotLegal);
        assert_eq!(
            result.problems[0].text,
            "Llanowar Elves can't be your commander."
        );
        assert_eq!(led_by(&["Ghalta, Primal Hunger"]).verdict, Verdict::Legal);
        assert_eq!(
            led_by(&["Thrasios, Triton Hero", "Tymna the Weaver"]).verdict,
            Verdict::Legal
        );
        assert_eq!(
            led_by(&["Wilson, Refined Grizzly", "Raised by Giants"]).verdict,
            Verdict::Legal
        );
        assert_eq!(
            led_by(&["Ghalta, Primal Hunger", "Tymna the Weaver"]).verdict,
            Verdict::NotLegal,
            "only one is a partner"
        );
        assert_eq!(
            led_by(&["Ghalta, Primal Hunger", "Raised by Giants"]).verdict,
            Verdict::NotLegal,
            "a Background beside a commander that doesn't choose one"
        );

        assert_eq!(led_by(&["Grist, the Hunger Tide"]).verdict, Verdict::Legal);
        assert_eq!(led_by(&["Parhelion II"]).verdict, Verdict::Legal);
        // Brawl's leaders, as XMage's Brawl validator: no Vehicle (this test's cards carry no
        // Brawl legality, so only the leader's own problem is looked at).
        let may_lead_brawl = |leader: &str| {
            let side = [(leader, 1)];
            !check(
                &deck(&[("Forest", 59)], &side),
                &format("Brawl"),
                Some(&cards),
            )
            .problems
            .iter()
            .any(|problem| problem.text.contains("can't be your"))
        };
        assert!(!may_lead_brawl("Parhelion II"));
        assert!(may_lead_brawl("Grist, the Hunger Tide"));
        assert_eq!(led_by(&["The Seriema"]).verdict, Verdict::Legal);
        assert_eq!(
            led_by(&["The Eternity Elevator"]).verdict,
            Verdict::NotLegal,
            "a Spacecraft without power and toughness"
        );
        assert_eq!(
            led_by(&["Toothy, Imaginary Friend", "Pir, Imaginative Rascal"]).verdict,
            Verdict::Legal
        );
        assert_eq!(
            led_by(&["Toothy, Imaginary Friend", "Vial Smasher the Fierce"]).verdict,
            Verdict::NotLegal,
            "Toothy partners only with Pir"
        );
        assert_eq!(
            led_by(&["Vial Smasher the Fierce", "Tymna the Weaver"]).verdict,
            Verdict::Legal
        );
        assert_eq!(
            led_by(&["Rose Tyler", "The Tenth Doctor"]).verdict,
            Verdict::Legal
        );
        assert_eq!(
            led_by(&["Rose Tyler", "Tymna the Weaver"]).verdict,
            Verdict::NotLegal,
            "a Doctor's companion leads only with a Doctor"
        );

        let no_commander = deck(&[("Mountain", 99)], &[]);
        let result = check(&no_commander, &format("Commander"), Some(&cards));
        assert_eq!(result.verdict, Verdict::NotLegal);
        assert!(
            result
                .problems
                .iter()
                .any(|problem| problem.text.contains("needs 100 cards"))
        );
    }
}
