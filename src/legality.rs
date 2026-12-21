//! Deck legality by format, as the stock deck editor's legality panel shows it
//! (`deckeditor/DeckLegalityPanel.java`), from the rules of XMage's validators in the server's
//! `mage-deck-constructed` jar: deck and sideboard sizes, copies, singleton, commanders and
//! colour identity, banned and restricted lists, and eligible sets. The bundled snapshot of
//! the stock validators supplies the release's card pools, including Penny Dreadful.
//! XMage still checks the final deck when it takes a seat.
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
    /// At least 100 cards, singleton, no sideboard: European and Canadian Highlander.
    Highlander,
}

/// A format checked here by XMage's own rules, as Scryfall has no data for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    /// Cards from Standard sets since Magic 2015 (`Frontier`).
    Frontier,
    /// A deck that fits one past Standard (`HistoricalType2`).
    HistoricalType2,
    /// Cards from any official set, less its banned list (`EuropeanHighlander`).
    EuropeanHighlander,
    /// Any cards, at most 10 points of its points list (`CanadianHighlander`).
    CanadianHighlander,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// The badge's name.
    pub name: &'static str,
    /// XMage's deck type, as tables name it.
    pub xmage: &'static str,
    /// Scryfall's key in each card's legalities; empty for a format checked here.
    pub legality: &'static str,
    pub kind: Kind,
    /// XMage's own rules, for a format Scryfall has no data for.
    pub local: Option<Local>,
}

impl Format {
    /// Whether the catalogue's legality data covers the format, so its cards can be searched.
    pub fn searchable(&self) -> bool {
        !self.legality.is_empty()
    }
}

/// The cards every XMage constructed validator bans (`Constructed`'s constructor, magefree/mage
/// c5a5215): conspiracies, dexterity, sub-game, ante, offensive and Acorn-stamp cards, and Gleemox.
const CONSTRUCTED_BANNED: &[&str] = &[
    "Adriana's Valor",
    "Advantageous Proclamation",
    "Assemble the Rank and Vile",
    "Backup Plan",
    "Brago's Favor",
    "Double Stroke",
    "Echoing Boon",
    "Emissary's Ploy",
    "Hired Heist",
    "Hold the Perimeter",
    "Hymn of the Wilds",
    "Immediate Action",
    "Incendiary Dissent",
    "Iterative Analysis",
    "Muzzio's Preparations",
    "Natural Unity",
    "Power Play",
    "Secrets of Paradise",
    "Secret Summoning",
    "Sentinel Dispatch",
    "Sovereign's Realm",
    "Summoner's Bond",
    "Unexpected Potential",
    "Weight Advantage",
    "Worldknit",
    "Chaos Orb",
    "Falling Star",
    "Shahrazad",
    "Amulet of Quoz",
    "Bronze Tablet",
    "Contract from Below",
    "Darkpact",
    "Demonic Attorney",
    "Jeweled Bird",
    "Rebirth",
    "Tempest Efreet",
    "Timmerian Fiends",
    "Cleanse",
    "Crusade",
    "Imprison",
    "Invoke Prejudice",
    "Jihad",
    "Pradesh Gypsies",
    "Stone-Throwing Devils",
    "\"Brims\" Barone, Midway Mobster",
    "A Real Handful",
    "Aardwolf's Advantage",
    "Alpha Guard",
    "Amped Up",
    "An Incident Has Occurred",
    "Angelic Harold",
    "Animate Graveyard",
    "Animate Object",
    "Art Appreciation",
    "Assembled Ensemble",
    "Astroquarium",
    "Autograph Book",
    "Bag Check",
    "Bar Entry",
    "Blue Ribbon",
    "Blufferfish",
    "Busted!",
    "Carnival Barker",
    "Case of the Lost Witness",
    "Centrifuge",
    "Claire D'Loon, Joy Sculptor",
    "Cover the Spot",
    "D00-DL, Caricaturist",
    "Dart Throw",
    "Decisions, Decisions",
    "Devil K. Nevil",
    "Disemvowel",
    "Don't Try This at Home",
    "Emerald Collector",
    "Euru, Acorn Scrounger",
    "Exit Through the Grift Shop",
    "Far Out",
    "Fluros of Myra's Marvels",
    "Focused Funambulist",
    "Form of the Approach of the Second Sun",
    "Gallery of Legends",
    "Get Your Head in the Game",
    "Gift Shop",
    "Goblin Blastronauts",
    "Goblin Cruciverbalist",
    "Goblin Girder Gang",
    "Gobsmacked",
    "Grand Marshal Macie",
    "Gray Merchant of Alphabet",
    "Greatest Show in the Multiverse",
    "Guess Your Fate",
    "Haberthrasher",
    "Hardy of Myra's Marvels",
    "Hat Trick",
    "How Is This a Par Three?!",
    "Icing Manipulator",
    "Ignacio of Myra's Marvels",
    "Impounding Lot-Bot",
    "It Came from Planet Glurg",
    "Jermane, Pride of the Circus",
    "Jetpack Janitor",
    "Jet Collector",
    "Juggletron",
    "Katerina of Myra's Marvels",
    "Killer Cosplay",
    "Knife and Death",
    "Knight in _____ Armor",
    "Leading Performance",
    "Lila, Hospitality Hostess",
    "Log Flume",
    "Main Event Horizon",
    "Meet and Greet \"Sisay\"",
    "Memory Test",
    "Mistakes Were Made",
    "Mobile Clone",
    "Nearby Planet",
    "Nocturno of Myra's Marvels",
    "Now You See Me . . .",
    "Octo Opus",
    "Omniclown Colossus",
    "Oracle of the Alpha",
    "Opening Ceremony",
    "Overcooked",
    "Park Map",
    "Park Re-Entry",
    "Pearl Collector",
    "Perforator Crocodile",
    "Phone a Friend",
    "Photo Op",
    "Pie-Eating Contest",
    "Pietra, Crafter of Clowns",
    "Plate Spinning",
    "Plot Armor",
    "Push Your Luck",
    "Questionable Cuisine",
    "Rat in the Hat",
    "Rock Star",
    "Ruby Collector",
    "Scavenger Hunt",
    "Scooch",
    "Sapphire Collector",
    "Solaflora, Intergalactic Icon",
    "Sole Performer",
    "Souvenir T-Shirt",
    "Spelling Bee",
    "Squirrel Stack",
    "Standard Procedure",
    "Super-Duper Lost",
    "Surprise Party",
    "T.A.P.P.E.R.",
    "Tchotchke Elemental",
    "The Big Top",
    "The Superlatorium",
    "Ticking Mime Bomb",
    "Trapeze Artist",
    "Treacherous Trapezist",
    "Trigger Happy",
    "Trivia Contest",
    "Truss, Chief Engineer",
    "Tug of War",
    "Urza's Fun House",
    "Vorthos, Steward of Myth",
    "Water Gun Balloon Game",
    "Well Done",
    "Gleemox",
];

/// European Highlander's own banned list (`EuropeanHighlander`, last updated 2020-11-15).
const EUROPEAN_BANNED: &[&str] = &[
    "Ancestral Recall",
    "Balance",
    "Birthing Pod",
    "Black Lotus",
    "Flash",
    "Gifts Ungiven",
    "Library of Alexandria",
    "Mana Crypt",
    "Mana Vault",
    "Mind Twist",
    "Mystical Tutor",
    "Mox Emerald",
    "Mox Jet",
    "Mox Pearl",
    "Mox Ruby",
    "Mox Sapphire",
    "Natural Order",
    "Sensei's Divining Top",
    "Skullclamp",
    "Sol Ring",
    "Strip Mine",
    "Survival of the Fittest",
    "Time Vault",
    "Time Walk",
    "Tinker",
    "Tolarian Academy",
    "Treasure Cruise",
    "True-Name Nemesis",
    "Umezawa's Jitte",
    "Vampiric Tutor",
];

/// Historical Type 2's banned list (`HistoricalType2`).
const HISTORICAL_BANNED: &[&str] = &[
    "Balance",
    "Earthcraft",
    "Memory Jar",
    "Mind Over Matter",
    "Mind Twist",
    "Skullclamp",
    "Time Spiral",
    "Tolarian Academy",
    "Yawgmoth's Bargain",
];

/// Historical Type 2's Standards up to Kamigawa and Ravnica, where rotation settled
/// (`HistoricalType2.standards`).
const HISTORICAL_STANDARDS: &[&[&str]] = &[
    &["DRK", "FEM", "4ED"],
    &["FEM", "4ED", "ICE", "CHR", "HML", "ALL", "MIR"],
    &["4ED", "CHR", "ALL", "MIR", "VIS"],
    &["ICE", "HML", "ALL", "MIR", "VIS", "5ED", "WTH"],
    &["MIR", "VIS", "5ED", "WTH", "TMP", "STH", "EXO"],
    &["5ED", "TMP", "STH", "EXO", "USG", "ULG"],
    &["TMP", "STH", "EXO", "USG", "ULG", "6ED", "UDS"],
    &["USG", "ULG", "6ED", "UDS", "MMQ", "NEM", "PCY"],
    &["6ED", "MMQ", "NEM", "PCY", "INV", "PLS"],
    &["7ED", "MMQ", "NEM", "PCY", "INV", "PLS", "APC"],
    &["7ED", "INV", "APC", "PLS", "ODY", "TOR", "JUD"],
    &["7ED", "ODY", "TOR", "JUD", "ONS", "LGN", "SCG"],
    &["8ED", "ODY", "TOR", "JUD", "ONS", "LGN", "SCG"],
    &["8ED", "ONS", "LGN", "SCG", "MRD", "DST", "5DN"],
    &["8ED", "MRD", "DST", "5DN", "CHK", "BOK", "SOK"],
    &["9ED", "MRD", "DST", "5DN", "CHK", "BOK", "SOK"],
    &["9ED", "CHK", "BOK", "SOK", "RAV", "GPT", "DIS", "CSP"],
    &[
        "9ED", "RAV", "GPT", "DIS", "CSP", "TSP", "TSB", "PLC", "FUT",
    ],
    &[
        "10E", "RAV", "GPT", "DIS", "CSP", "TSP", "TSB", "PLC", "FUT",
    ],
    &[
        "10E", "CSP", "TSP", "TSB", "PLC", "FUT", "LRW", "MOR", "SHM", "EVE",
    ],
    &["10E", "LRW", "MOR", "SHM", "EVE", "ALA", "CON", "ARB"],
];

/// Canadian Highlander's points (`CanadianHighlander.pointMap`); a deck has at most 10.
const CANADIAN_POINTS: &[(&str, u32)] = &[
    ("Ancestral Recall", 8),
    ("Ancient Tomb", 1),
    ("Balance", 1),
    ("Black Lotus", 7),
    ("Demonic Tutor", 3),
    ("Dig Through Time", 1),
    ("Enlightened Tutor", 1),
    ("Flash", 7),
    ("Forth Eorlingas!", 1),
    ("Gifts Ungiven", 1),
    ("Imperial Seal", 1),
    ("Intuition", 1),
    ("Mana Crypt", 5),
    ("Mana Drain", 1),
    ("Mana Vault", 1),
    ("Merchant Scroll", 1),
    ("Mox Emerald", 3),
    ("Mox Jet", 3),
    ("Mox Pearl", 3),
    ("Mox Ruby", 3),
    ("Mox Sapphire", 3),
    ("Mystical Tutor", 2),
    ("Nadu, Winged Wisdom", 1),
    ("Natural Order", 1),
    ("Psychic Frog", 1),
    ("Reanimate", 1),
    ("Sol Ring", 3),
    ("Spellseeker", 1),
    ("Strip Mine", 1),
    ("Tainted Pact", 1),
    ("Tamiyo, Inquisitive Student", 1),
    ("Thassa's Oracle", 5),
    ("The Fantasticar", 1),
    ("The One Ring", 1),
    ("Time Vault", 7),
    ("Time Walk", 5),
    ("Tinker", 3),
    ("Tolarian Academy", 2),
    ("Treasure Cruise", 1),
    ("True-Name Nemesis", 1),
    ("Underworld Breach", 3),
    ("Urza's Saga", 1),
    ("Vampiric Tutor", 2),
    ("White Plume Adventurer", 1),
    ("Wishclaw Talisman", 1),
    ("Wrenn and Six", 1),
];

/// XMage's set type rules (`SetType`): sets that were in Standard, and every official set.
fn standard_type(kind: &str) -> bool {
    matches!(kind, "CORE" | "EXPANSION" | "SUPPLEMENTAL_STANDARD_LEGAL")
}

fn eternal_type(kind: &str) -> bool {
    !matches!(kind, "CUSTOM_SET" | "JOKE_SET" | "REMIX" | "MAGIC_ARENA")
}

/// Today's date as "YYYY-MM-DD", from the system clock.
fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400) as i64;
    // Days since 1970-01-01 to the civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Historical Type 2's Standards: the fixed ones, then each two years of Standard sets from
/// September 2007 on (`HistoricalType2.validate`), as far as `today`.
fn historical_standards(today: &str) -> Vec<Vec<String>> {
    let mut standards: Vec<Vec<String>> = HISTORICAL_STANDARDS
        .iter()
        .map(|sets| sets.iter().map(|code| (*code).to_owned()).collect())
        .collect();
    // Stock moves its window on while the window's end is before today.
    let mut year = 2006;
    while format!("{:04}-09-01", year + 2).as_str() < today {
        year += 1;
        let (start, end) = (format!("{year:04}-09-01"), format!("{:04}-09-01", year + 2));
        standards.push(
            crate::catalogue::xmage_sets()
                .iter()
                .filter(|set| {
                    standard_type(&set.kind) && set.released > start && set.released < end
                })
                .map(|set| set.code.clone())
                .collect(),
        );
    }
    standards
}

impl Local {
    /// The sets the format takes cards from, by XMage's codes; none for any.
    fn sets(self) -> Option<Vec<String>> {
        let sets = crate::catalogue::xmage_sets().iter();
        match self {
            Self::Frontier => Some(
                sets.filter(|set| {
                    standard_type(&set.kind) && set.released.as_str() >= "2014-07-18"
                })
                .map(|set| set.code.clone())
                .collect(),
            ),
            Self::EuropeanHighlander => Some(
                sets.filter(|set| eternal_type(&set.kind))
                    .map(|set| set.code.clone())
                    .collect(),
            ),
            Self::HistoricalType2 | Self::CanadianHighlander => None,
        }
    }

    /// The cards it bans: every constructed validator's, and its own; Canadian Highlander,
    /// which checks only its points, none.
    fn banned(self, name: &str) -> bool {
        match self {
            Self::CanadianHighlander => false,
            Self::Frontier => CONSTRUCTED_BANNED.contains(&name),
            Self::EuropeanHighlander => {
                CONSTRUCTED_BANNED.contains(&name) || EUROPEAN_BANNED.contains(&name)
            }
            Self::HistoricalType2 => {
                CONSTRUCTED_BANNED.contains(&name) || HISTORICAL_BANNED.contains(&name)
            }
        }
    }
}

/// The formats the badges cover: the stock panel's fifteen, in its order.
pub const FORMATS: [Format; 15] = [
    Format {
        name: "Standard",
        xmage: "Constructed - Standard",
        legality: "standard",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Pioneer",
        xmage: "Constructed - Pioneer",
        legality: "pioneer",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Modern",
        xmage: "Constructed - Modern",
        legality: "modern",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Legacy",
        xmage: "Constructed - Legacy",
        legality: "legacy",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Vintage",
        xmage: "Constructed - Vintage",
        legality: "vintage",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Pauper",
        xmage: "Constructed - Pauper",
        legality: "pauper",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Historic",
        xmage: "Constructed - Historic",
        legality: "historic",
        kind: Kind::Constructed,
        local: None,
    },
    Format {
        name: "Commander",
        xmage: "Variant Magic - Commander",
        legality: "commander",
        kind: Kind::Commander,
        local: None,
    },
    Format {
        name: "Oathbreaker",
        xmage: "Variant Magic - Oathbreaker",
        legality: "oathbreaker",
        kind: Kind::Oathbreaker,
        local: None,
    },
    Format {
        name: "Brawl",
        xmage: "Variant Magic - Brawl",
        legality: "standardbrawl",
        kind: Kind::Brawl,
        local: None,
    },
    // The stock panel's others. Scryfall has no data for four of them, so they are checked
    // here by XMage's own rules: its sets and banned lists.
    Format {
        name: "Frontier",
        xmage: "Constructed - Frontier",
        legality: "",
        kind: Kind::Constructed,
        local: Some(Local::Frontier),
    },
    Format {
        name: "Historical Type 2",
        xmage: "Constructed - Historical Type 2",
        legality: "",
        kind: Kind::Constructed,
        local: Some(Local::HistoricalType2),
    },
    Format {
        name: "Penny Dreadful Commander",
        xmage: "Variant Magic - Penny Dreadful Commander",
        legality: "penny",
        kind: Kind::Commander,
        local: None,
    },
    Format {
        name: "European Highlander",
        xmage: "Constructed - European Highlander",
        legality: "",
        kind: Kind::Highlander,
        local: Some(Local::EuropeanHighlander),
    },
    Format {
        name: "Canadian Highlander",
        xmage: "Constructed - Canadian Highlander",
        legality: "",
        kind: Kind::Highlander,
        local: Some(Local::CanadianHighlander),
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
    /// The catalogue lacks data needed to check the deck.
    Unknown,
}

pub struct Check {
    pub verdict: Verdict,
    pub problems: Vec<Problem>,
    /// Missing catalogue data is displayed separately from confirmed violations.
    pub missing: Vec<String>,
}

impl Check {
    pub fn details(&self) -> impl Iterator<Item = &str> {
        self.problems
            .iter()
            .map(|problem| problem.text.as_str())
            .chain(self.missing.iter().map(String::as_str))
    }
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
            if let Ok(Some(mut card)) = store.card_rules(&entry.name) {
                // The sets XMage has the card in, as its validators read them; a two-faced
                // card by its front name.
                card.sets = if let Some(stock) = crate::stock_cards::find(&entry.name) {
                    Some(stock.sets.clone())
                } else {
                    store
                        .printings_oldest_first(&entry.name)
                        .ok()
                        .and_then(|printings| {
                            if printings.is_empty() {
                                // Distinguish an unsupported printing from a partial catalogue.
                                store.card_named(&entry.name, false).ok().flatten()?;
                            }
                            Some(
                                printings
                                    .iter()
                                    .map(|printing| printing.set_code.to_uppercase())
                                    .collect(),
                            )
                        })
                };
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
            problems: Vec::new(),
            missing: vec!["Refresh the card catalogue to check formats.".into()],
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
    let mut missing = Vec::new();
    let singleton = format.kind != Kind::Constructed;
    for (name, total) in &copies {
        let banned = format.local.is_some_and(|local| local.banned(name));
        if banned {
            problems.push(card_problem(
                name,
                format!("{name} is banned in {}.", format.name),
            ));
        }
        let Some(card) = rules.get(*name) else {
            if !banned {
                missing.push(format!("{name} has no legality data in the catalogue."));
            }
            continue;
        };
        if let Some(local) = format.local {
            if !banned && local != Local::CanadianHighlander {
                match card.sets.as_deref() {
                    None => missing.push(format!(
                        "{name} has no printings in the catalogue to check."
                    )),
                    Some([]) => problems.push(card_problem(
                        name,
                        format!("{name} has no printing on the local XMage list."),
                    )),
                    Some(prints)
                        if local
                            .sets()
                            .is_some_and(|sets| !prints.iter().any(|set| sets.contains(set))) =>
                    {
                        problems.push(card_problem(
                            name,
                            format!(
                                "{name} isn't legal in {}: none of its printings is from a set \
                             the format allows.",
                                format.name
                            ),
                        ));
                    }
                    Some(_) => {}
                }
            }
        } else {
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

    // Historical Type 2: the whole deck from one past Standard; when none fits, the problems
    // of the one it comes closest to, as stock's least invalid.
    if format.local == Some(Local::HistoricalType2) {
        let has = |name: &str| copies.iter().any(|(card, _)| *card == name);
        if has("Stoneforge Mystic") && has("Batterskull") {
            problems.push(deck_problem(
                "Stoneforge Mystic and Batterskull can't be played together.".into(),
                false,
            ));
        }
        let misfits = |sets: &[String]| -> Vec<&str> {
            copies
                .iter()
                .filter(|(name, _)| {
                    rules
                        .get(*name)
                        .and_then(|card| card.sets.as_ref())
                        .is_some_and(|prints| {
                            !prints.is_empty() && !prints.iter().any(|set| sets.contains(set))
                        })
                })
                .map(|(name, _)| *name)
                .collect()
        };
        let closest = historical_standards(&today())
            .into_iter()
            .map(|sets| (misfits(&sets), sets))
            .min_by_key(|(misfits, _)| misfits.len());
        if let Some((misfits, sets)) = closest
            && !misfits.is_empty()
        {
            for name in misfits {
                problems.push(card_problem(
                    name,
                    format!(
                        "{name} isn't from the past Standard closest to the deck ({}).",
                        sets.join(", ")
                    ),
                ));
            }
        }
    }

    match format.kind {
        Kind::Highlander => {
            if main_total < 100 {
                problems.push(deck_problem(
                    format!("The main deck needs at least 100 cards; it has {main_total}."),
                    true,
                ));
            }
            if side_total > 0 {
                problems.push(deck_problem(
                    format!("The sideboard can't hold any cards; it has {side_total}."),
                    false,
                ));
            }
            if format.local == Some(Local::CanadianHighlander) {
                let pointed: Vec<(&str, u32)> = copies
                    .iter()
                    .filter_map(|(name, _)| {
                        CANADIAN_POINTS
                            .iter()
                            .find(|(card, _)| card == name)
                            .map(|(_, points)| (*name, *points))
                    })
                    .collect();
                let total: u32 = pointed.iter().map(|(_, points)| points).sum();
                if total > 10 {
                    let list: Vec<String> = pointed
                        .iter()
                        .map(|(name, points)| format!("{name} {points}"))
                        .collect();
                    problems.push(deck_problem(
                        format!(
                            "The deck has {total} points, at most 10: {}.",
                            list.join(", ")
                        ),
                        false,
                    ));
                }
            }
        }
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
            // Unknown cards might be leaders or a companion. Keep any error that
            // holds for every possible companion count.
            let unknown_side: u64 = sideboard
                .entries
                .iter()
                .filter(|entry| !rules.contains_key(&entry.name))
                .map(|entry| u64::from(entry.quantity))
                .sum();
            let size = if format.kind == Kind::Commander {
                100
            } else {
                60
            };
            let total = main_total + side_total;
            let leaders_ok = |count| match format.kind {
                Kind::Commander => (1..=2).contains(&count),
                Kind::Brawl => count == 1,
                _ => count == 2 || count == 4,
            };
            let possible = companions..=companions + u64::from(unknown_side > 0 && companions == 0);
            let mut sizes: Vec<_> = possible
                .filter(|&n| n <= 1 && leaders_ok(side_total - n))
                .map(|n| size + n)
                .collect();
            let bad_side = sizes.is_empty();
            if bad_side {
                sizes.push(size + companions.min(1));
            }
            if !sizes.contains(&total) {
                let wanted = if sizes.len() == 1 {
                    crate::theme::counted(sizes[0], "card", "cards")
                } else {
                    format!("{} or {} cards", sizes[0], sizes[1])
                };
                problems.push(deck_problem(
                    format!(
                        "The deck needs {wanted} with its {}. It has {total}.",
                        leader_word(format.kind)
                    ),
                    total < sizes[0],
                ));
            }
            if bad_side {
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
            // If one missing card must be the companion to make the deck size
            // and leader count work, it cannot add colours or choose a Background.
            let unknown_leader = unknown_side > 0
                && !(unknown_side == 1
                    && companions == 0
                    && total == size + 1
                    && !bad_side
                    && sizes.contains(&total));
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
                let mut chooser =
                    unknown_leader || leading.iter().any(|(_, leader)| leader.chooses_background);
                for entry in &sideboard.entries {
                    if let Some(card) = rules.get(&entry.name)
                        && !card.companion
                        && card.leader.is_none()
                    {
                        missing.push(format!(
                            "{} has no leader data in the catalogue.",
                            entry.name
                        ));
                        chooser = true;
                    }
                }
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
            if !unknown_leader && side_total > companions {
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

    let verdict = if problems.is_empty() && !missing.is_empty() {
        Verdict::Unknown
    } else if problems.is_empty() {
        Verdict::Legal
    } else if problems.iter().all(|problem| problem.size) {
        Verdict::Incomplete
    } else {
        Verdict::NotLegal
    };
    Check {
        verdict,
        problems,
        missing,
    }
}

fn leader_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Commander => "commander",
        Kind::Brawl => "brawler",
        Kind::Oathbreaker => "oathbreaker",
        Kind::Constructed | Kind::Highlander => "deck",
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
            sets: None,
        }
    }

    /// A card printed in the sets given, as the formats checked here read it.
    fn printed(sets: &[&str]) -> CardRules {
        CardRules {
            copies: None,
            sets: (!sets.is_empty()).then(|| sets.iter().map(|set| (*set).to_owned()).collect()),
            ..CardRules::default()
        }
    }

    fn texts(check: &Check) -> Vec<&str> {
        check.details().collect()
    }

    #[test]
    fn the_formats_checked_here_follow_xmage_rules() {
        assert_eq!(FORMATS.len(), 15, "the stock panel's fifteen");
        // Frontier: a printing from a Standard set since Magic 2015, less the banned cards.
        let mut cards = HashMap::from([
            ("Mountain".to_owned(), printed(&["M10", "KTK"])),
            ("Old Bolt".to_owned(), printed(&["M10"])),
            ("Chaos Orb".to_owned(), printed(&["KTK"])),
            ("Unknown".to_owned(), printed(&[])),
        ]);
        cards.get_mut("Mountain").unwrap().copies = Some(0);
        let frontier = check(
            &deck(
                &[
                    ("Mountain", 57),
                    ("Old Bolt", 1),
                    ("Chaos Orb", 1),
                    ("Unknown", 1),
                ],
                &[],
            ),
            &format("Frontier"),
            Some(&cards),
        );
        assert_eq!(
            texts(&frontier),
            [
                "Old Bolt isn't legal in Frontier: none of its printings is from a set the \
                 format allows.",
                "Chaos Orb is banned in Frontier.",
                "Unknown has no printings in the catalogue to check.",
            ]
        );
        assert_eq!(
            check(
                &deck(&[("Mountain", 60)], &[]),
                &format("Frontier"),
                Some(&cards)
            )
            .verdict,
            Verdict::Legal
        );

        // The Highlanders: 100 singleton cards, no sideboard; Canadian's points, no set check.
        let names: Vec<String> = (0..99).map(|index| format!("Card {index}")).collect();
        for name in &names {
            cards.insert(name.clone(), printed(&["LEA"]));
        }
        cards.insert("Sol Ring".into(), printed(&["LEA"]));
        cards.insert("Black Lotus".into(), printed(&["LEA"]));
        cards.insert("Mana Crypt".into(), printed(&[]));
        let mut main: Vec<(&str, u16)> = names.iter().map(|name| (name.as_str(), 1)).collect();
        main.push(("Sol Ring", 1));
        let euro = check(
            &deck(&main, &[]),
            &format("European Highlander"),
            Some(&cards),
        );
        assert_eq!(texts(&euro), ["Sol Ring is banned in European Highlander."]);
        let canadian = check(
            &deck(&main, &[]),
            &format("Canadian Highlander"),
            Some(&cards),
        );
        assert_eq!(canadian.verdict, Verdict::Legal);
        main.push(("Black Lotus", 1));
        main.push(("Mana Crypt", 1));
        main[0].1 = 2;
        let canadian = check(
            &deck(&main, &[("Card 1", 1)]),
            &format("Canadian Highlander"),
            Some(&cards),
        );
        assert_eq!(
            texts(&canadian),
            [
                "Card 0: 2 copies, at most 1.",
                "Card 1: 2 copies, at most 1.",
                "The sideboard can't hold any cards; it has 1.",
                "The deck has 15 points, at most 10: Sol Ring 3, Black Lotus 7, Mana Crypt 5.",
            ]
        );
        let short = check(
            &deck(&[("Card 0", 1)], &[]),
            &format("European Highlander"),
            Some(&cards),
        );
        assert_eq!(short.verdict, Verdict::Incomplete);

        // Historical Type 2: the whole deck from one past Standard.
        let mut cards = HashMap::from([
            ("Mirage Card".to_owned(), printed(&["MIR"])),
            ("Visions Card".to_owned(), printed(&["VIS", "4ED"])),
            ("Dark Card".to_owned(), printed(&["DRK"])),
            ("Alara Card".to_owned(), printed(&["ARB"])),
            ("Balance".to_owned(), printed(&["LEA", "4ED"])),
        ]);
        let fits = deck(&[("Mirage Card", 4), ("Visions Card", 4)], &[]);
        let historical = check(&fits, &format("Historical Type 2"), Some(&cards));
        assert_eq!(
            historical.verdict,
            Verdict::Incomplete,
            "only its size is off"
        );
        let apart = deck(&[("Dark Card", 4), ("Alara Card", 4), ("Balance", 1)], &[]);
        let historical = check(&apart, &format("Historical Type 2"), Some(&cards));
        let problems = texts(&historical);
        assert!(problems.contains(&"Balance is banned in Historical Type 2."));
        assert_eq!(
            problems
                .iter()
                .filter(|text| text.contains("past Standard closest"))
                .count(),
            1,
            "{problems:?}"
        );
        cards.insert("Stoneforge Mystic".into(), printed(&["WWK"]));
        cards.insert("Batterskull".into(), printed(&["NPH"]));
        let pair = deck(&[("Stoneforge Mystic", 1), ("Batterskull", 1)], &[]);
        assert!(
            texts(&check(&pair, &format("Historical Type 2"), Some(&cards)))
                .contains(&"Stoneforge Mystic and Batterskull can't be played together.")
        );

        // The Standards to try: stock's fixed ones and a window a year after 2007 to today.
        assert_eq!(historical_standards("2010-01-01").len(), 23);
        assert!(historical_standards("2010-01-01")[22].contains(&"M10".to_owned()));
        let today = today();
        assert_eq!(today.len(), 10);
        assert!(today.as_str() > "2026-01-01" && today.as_str() < "2100-01-01");

        // Penny Dreadful Commander: the catalogue's Penny Dreadful list, with Commander rules.
        let penny = format("Penny Dreadful Commander");
        assert_eq!((penny.legality, penny.kind), ("penny", Kind::Commander));
        assert!(!format("Frontier").searchable() && penny.searchable());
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
    fn partial_catalogues_do_not_turn_missing_rules_into_bans_or_hide_known_errors() {
        let cards = HashMap::from([
            (
                "Island".into(),
                rules(&[("legacy", "legal"), ("commander", "legal")], "U", Some(0)),
            ),
            (
                "Counterspell".into(),
                rules(&[("legacy", "legal")], "U", None),
            ),
            (
                "Black Lotus".into(),
                rules(&[("legacy", "banned")], "", None),
            ),
        ]);
        let legacy =
            |entries: &[(&str, u16)]| check(&deck(entries, &[]), &format("Legacy"), Some(&cards));
        let unknown = legacy(&[("Island", 56), ("Snap", 4)]);
        assert_eq!(unknown.verdict, Verdict::Unknown);
        assert!(unknown.problems.is_empty());
        assert_eq!(
            texts(&unknown),
            ["Snap has no legality data in the catalogue."]
        );
        for entry in [("Counterspell", 5), ("Black Lotus", 1)] {
            let bad = legacy(&[("Island", 55), ("Snap", 4), entry]);
            assert_eq!(bad.verdict, Verdict::NotLegal);
            assert_eq!(bad.problems.len(), 1);
            assert_eq!(bad.missing.len(), 1);
            assert_eq!(bad.problems[0].card.as_deref(), Some(entry.0));
        }
        let commander = deck(&[("Island", 99)], &[("Talrand, Sky Summoner", 1)]);
        assert_eq!(
            check(&commander, &format("Commander"), Some(&cards)).verdict,
            Verdict::Unknown
        );
    }

    #[test]
    fn missing_printings_and_unknown_leaders_preserve_independent_checks() {
        let cards = HashMap::from([
            (
                "Island".into(),
                rules(&[("commander", "legal")], "U", Some(0)),
            ),
            (
                "Llanowar Elves".into(),
                CardRules {
                    leader: Some(crate::catalogue::Leader::of(
                        "Creature — Elf Druid",
                        "",
                        "1 / 1",
                    )),
                    ..rules(&[("commander", "legal")], "G", None)
                },
            ),
        ]);
        for name in ["Frontier", "Historical Type 2"] {
            let result = check(&deck(&[("Island", 60)], &[]), &format(name), Some(&cards));
            assert_eq!(result.verdict, Verdict::Unknown);
            assert!(result.problems.is_empty());
        }
        let unsupported = HashMap::from([(
            "Island".into(),
            CardRules {
                sets: Some(Vec::new()),
                ..cards["Island"].clone()
            },
        )]);
        let result = check(
            &deck(&[("Island", 60)], &[]),
            &format("Frontier"),
            Some(&unsupported),
        );
        assert_eq!(result.verdict, Verdict::NotLegal);
        assert!(result.missing.is_empty());
        let banned = check(
            &deck(&[("Island", 59), ("Chaos Orb", 1)], &[]),
            &format("Frontier"),
            Some(&cards),
        );
        assert_eq!(banned.verdict, Verdict::NotLegal);
        assert_eq!(banned.problems[0].text, "Chaos Orb is banned in Frontier.");
        let lead = |n, side: &[(&str, u16)]| {
            check(
                &deck(&[("Island", n)], side),
                &format("Commander"),
                Some(&cards),
            )
        };
        assert_eq!(lead(40, &[("Unknown", 1)]).verdict, Verdict::Incomplete);
        assert_eq!(
            lead(97, &[("A", 1), ("B", 1), ("C", 1), ("D", 1)]).verdict,
            Verdict::NotLegal
        );
        let invalid = lead(98, &[("Llanowar Elves", 1), ("Unknown", 1)]);
        assert_eq!(invalid.verdict, Verdict::NotLegal);
        assert_eq!(invalid.problems.len(), 1);
        assert!(invalid.problems[0].text.contains("can't be your commander"));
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

        let old = deck(&[("Mountain", 99)], &[("Krenko, Mob Boss", 1)]);
        let result = check(&old, &format("Commander"), Some(&cards));
        assert_eq!(result.verdict, Verdict::Unknown);
        assert!(result.missing[0].contains("leader data"));
        let companion = deck(
            &[("Mountain", 98), ("Counterspell", 1)],
            &[("Krenko, Mob Boss", 1), ("Unknown", 1)],
        );
        let result = check(&companion, &format("Commander"), Some(&cards));
        assert_eq!(result.verdict, Verdict::NotLegal);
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
