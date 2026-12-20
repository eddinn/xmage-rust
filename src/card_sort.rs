//! The stock client's card sorts (`mage.client.util.comparators`), shared by the deck grid and
//! the draft picks: what each sort reads from a card, how two cards compare, and the name a
//! pile or column of cards carries.

use crate::catalogue::{Face, Store};

/// What the sorts read from a printing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortFacts {
    pub name: String,
    /// The front face's type line.
    pub type_line: String,
    /// The mana cost: a split card's halves joined by " // ".
    pub mana_cost: String,
    pub mana_value: u32,
    /// The card's colours and colour identity, as WUBRG letters.
    pub colours: String,
    pub identity: String,
    /// Scryfall's rarity word, such as "common".
    pub rarity: String,
    /// Every face's rules text, a line each.
    pub rules: Vec<String>,
}

/// The stock selector's colour, type and rarity filters over cards' facts: a card shows when
/// it has any colour chosen (C for colourless), any type chosen and any rarity chosen
/// (special taking in bonus); nothing chosen in a row leaves that row open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardFilter {
    pub colours: String,
    pub types: Vec<&'static str>,
    pub rarities: Vec<&'static str>,
}

impl CardFilter {
    pub fn narrows(&self) -> bool {
        !self.colours.is_empty() || !self.types.is_empty() || !self.rarities.is_empty()
    }

    pub fn passes(&self, facts: &SortFacts) -> bool {
        let colour = self.colours.is_empty()
            || self.colours.chars().any(|letter| {
                if letter == 'C' {
                    facts.colours.is_empty()
                } else {
                    facts.colours.contains(letter)
                }
            });
        let kind =
            self.types.is_empty() || self.types.iter().any(|kind| facts.type_line.contains(kind));
        let rarity = self.rarities.is_empty()
            || self.rarities.iter().any(|rarity| {
                facts.rarity == *rarity || (*rarity == "special" && facts.rarity == "bonus")
            });
        colour && kind && rarity
    }
}

/// The stock card types (`CardType`), in their stock order.
pub const CARD_TYPES: [&str; 15] = [
    "Artifact",
    "Battle",
    "Conspiracy",
    "Creature",
    "Dungeon",
    "Enchantment",
    "Instant",
    "Kindred",
    "Land",
    "Phenomenon",
    "Plane",
    "Planeswalker",
    "Scheme",
    "Sorcery",
    "Vanguard",
];

impl SortFacts {
    /// The facts of a printing, from its faces; the colours and identity come from the
    /// catalogue, or from the cost when it lacks them.
    pub fn from_faces(
        name: &str,
        faces: &[Face],
        rarity: String,
        colours: Option<String>,
        identity: Option<String>,
    ) -> Self {
        let mana_cost = if name.contains(" // ") && faces.len() > 1 {
            faces
                .iter()
                .map(|face| face.mana_cost.as_str())
                .collect::<Vec<_>>()
                .join(" // ")
        } else {
            faces
                .first()
                .map(|face| face.mana_cost.clone())
                .unwrap_or_default()
        };
        let colours = colours.unwrap_or_else(|| {
            let found = crate::autopay::colours_in(&mana_cost);
            "WUBRG".chars().filter(|c| found.contains(c)).collect()
        });
        Self {
            name: name.to_owned(),
            type_line: faces
                .first()
                .map(|face| face.type_line.clone())
                .unwrap_or_default(),
            mana_value: crate::deck_stats::mana_value(&mana_cost),
            mana_cost,
            identity: identity.unwrap_or_else(|| colours.clone()),
            colours,
            rarity,
            rules: faces
                .iter()
                .flat_map(|face| face.rules.lines().map(str::to_owned))
                .collect(),
        }
    }

    /// One printing's facts by its catalogue id, a token's as well as a card's; the name
    /// alone when the catalogue doesn't have it.
    pub fn of_printing(store: &Store, id: &str, name: &str) -> Self {
        let (faces, rarity, colours) = store
            .printing_sort_source(id)
            .ok()
            .flatten()
            .unwrap_or_default();
        Self::from_faces(name, &faces, rarity, Some(colours), None)
    }

    /// A printing's facts as the catalogue knows them; the name alone when it doesn't.
    pub fn read(store: &Store, set: &str, number: &str, name: &str) -> Self {
        let (found, faces) = store
            .card_by_printing(set, number)
            .ok()
            .flatten()
            .or_else(|| {
                store
                    .preferred_printing(name)
                    .ok()
                    .flatten()
                    .map(|(printing, faces)| (printing.name, faces))
            })
            .unwrap_or_else(|| (name.to_owned(), Vec::new()));
        let rarity = store
            .rarity_of(set, number)
            .ok()
            .flatten()
            .unwrap_or_default();
        let colours = store.colours_of(set, number).ok().flatten();
        let identity = store
            .card_rules(&found)
            .ok()
            .flatten()
            .map(|rules| rules.identity);
        Self::from_faces(&found, &faces, rarity, colours, identity)
    }

    /// The card types on the front face's type line, in its order, as stock lists them
    /// (Tribal read as Kindred).
    /// The card types, each once: a split card's two sorceries are one Sorcery, as stock
    /// merges the halves' types.
    pub fn types(&self) -> Vec<&'static str> {
        let mut types = Vec::new();
        for kind in self
            .type_line
            .split('—')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .map(|word| if word == "Tribal" { "Kindred" } else { word })
            .filter_map(|word| CARD_TYPES.iter().find(|kind| **kind == word).copied())
        {
            if !types.contains(&kind) {
                types.push(kind);
            }
        }
        types
    }

    pub fn has_type(&self, kind: &str) -> bool {
        self.types().contains(&kind)
    }

    pub fn is_creature(&self) -> bool {
        self.has_type("Creature")
    }

    pub fn is_land(&self) -> bool {
        self.has_type("Land")
    }

    /// The supertypes and subtypes: every word of the type line that isn't a card type.
    pub fn other_types(&self) -> Vec<&str> {
        self.type_line
            .split_whitespace()
            .filter(|word| *word != "—" && *word != "//")
            .filter(|word| !CARD_TYPES.contains(word) && *word != "Tribal")
            .collect()
    }

    pub fn is_basic(&self) -> bool {
        self.type_line
            .split('—')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .any(|word| word == "Basic")
    }

    /// Stock `ObjectColor.compareTo`: colorless, black, blue, green, red, white, then every
    /// multicolored card alike.
    pub fn colour_key(&self) -> u32 {
        colour_key(&self.colours)
    }

    /// Stock `ManaUtil.getColorIdentityHash`: W, U, B, R, G as base-23 digits after 3.
    pub fn identity_hash(&self) -> u32 {
        identity_hash(&self.identity)
    }

    /// Stock `Rarity`: its name and sorting. XMage gives basic lands the Land rarity.
    pub fn rarity(&self) -> (&'static str, u32) {
        if self.is_basic() && self.is_land() {
            return ("Land", 1);
        }
        match self.rarity.to_lowercase().as_str() {
            "common" => ("Common", 2),
            "uncommon" => ("Uncommon", 3),
            "rare" => ("Rare", 4),
            "mythic" => ("Mythic", 5),
            "special" => ("Special", 6),
            "bonus" => ("Bonus", 7),
            _ => ("", 0),
        }
    }

    /// The stock EDH power level of the card.
    pub fn edh_power(&self) -> u32 {
        let rules = crate::stock_cards::find(&self.name).map_or(&self.rules, |c| &c.rules);
        crate::edh_power::power_level(&self.name, rules, self.has_type("Planeswalker"))
    }
}

pub fn colour_key(letters: &str) -> u32 {
    let mut one = letters.chars().filter(|c| "WUBRG".contains(*c));
    match (one.next(), one.next()) {
        (None, _) => 0,
        (Some(letter), None) => "?BUGRW".find(letter).unwrap_or(6) as u32,
        _ => 7,
    }
}

pub fn identity_hash(letters: &str) -> u32 {
    "WUBRG".chars().fold(3, |hash, letter| {
        23 * hash + u32::from(letters.contains(letter))
    })
}

/// Colour letters as stock writes them in a label: `{W}{U}` in WUBRG order, or `{C}`.
pub fn colour_symbols(letters: &str) -> String {
    let symbols: String = "WUBRG"
        .chars()
        .filter(|letter| letters.contains(*letter))
        .map(|letter| format!("{{{letter}}}"))
        .collect();
    if symbols.is_empty() {
        "{C}".to_owned()
    } else {
        symbols
    }
}

/// The stock Sort by choices of card lists (`Constants.SortBy`): the draft picks' view and
/// the card selector's results.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PileSort {
    CardType,
    CastingCost,
    Colour,
    ColourIdentity,
    Name,
    Rarity,
    Unsorted,
    EdhPower,
}

impl PileSort {
    pub const ALL: [Self; 8] = [
        Self::CardType,
        Self::CastingCost,
        Self::Colour,
        Self::ColourIdentity,
        Self::Name,
        Self::Rarity,
        Self::Unsorted,
        Self::EdhPower,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CardType => "Card Type",
            Self::CastingCost => "Casting Cost",
            Self::Colour => "Color",
            Self::ColourIdentity => "Color Identity",
            Self::Name => "Name",
            Self::Rarity => "Rarity",
            Self::Unsorted => "Unsorted",
            Self::EdhPower => "EDH Power Level",
        }
    }

    /// The card's pile under this sort: a key to order by and the pile's name.
    pub fn pile(self, facts: &SortFacts) -> (u32, String) {
        let word = |letter: char| match letter {
            'W' => "White",
            'U' => "Blue",
            'B' => "Black",
            'R' => "Red",
            _ => "Green",
        };
        // Stock ObjectColor.compareTo: colorless, black, blue, green, red, white, then every
        // multicolored card in one pile.
        let colours = |letters: &str| -> (u32, String) {
            let mut one = letters.chars();
            match (one.next(), one.next()) {
                (None, _) => (0, "Colorless".to_owned()),
                (Some(letter), None) => (
                    "?BUGRW".find(letter).unwrap_or(6) as u32,
                    word(letter).to_owned(),
                ),
                _ => (7, "Multicolor".to_owned()),
            }
        };
        // Stock CardViewColorIdentityComparator: a pile for each combination, ordered by
        // ManaUtil.getColorIdentityHash (W, U, B, R, G as base-23 digits).
        let identity = |letters: &str| -> (u32, String) {
            let hash = "WUBRG".chars().fold(3, |hash, letter| {
                23 * hash + u32::from(letters.contains(letter))
            });
            let name = "WUBRG"
                .chars()
                .filter(|letter| letters.contains(*letter))
                .map(word)
                .collect::<Vec<_>>()
                .join(", ");
            (
                hash,
                if name.is_empty() {
                    "Colorless".to_owned()
                } else {
                    name
                },
            )
        };
        match self {
            // Stock CardViewCardTypeComparator: every card type, in the card's order, as one
            // pile name ("Artifact, Creature"); piles in that name's order.
            Self::CardType => (0, facts.types().join(", ")),
            Self::CastingCost => {
                // The front face's cost, as stock's casting-cost sort reads a split card.
                let value = crate::deck_stats::mana_value(
                    facts.mana_cost.split(" // ").next().unwrap_or(""),
                );
                (value, format!("Mana value {value}"))
            }
            Self::Colour => colours(&facts.colours),
            Self::ColourIdentity => identity(&facts.identity),
            // Stock CardViewRarityComparator: Rarity's order, basic lands as Land first.
            Self::Rarity => {
                let (name, order) = facts.rarity();
                (order, name.to_owned())
            }
            Self::EdhPower => {
                let power = facts.edh_power();
                (power, format!("EDH: {power}"))
            }
            // Stock CardViewNameComparator: a pile for each name.
            Self::Name => (0, facts.name.clone()),
            Self::Unsorted => (0, "Cards".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(type_line: &str, colours: &str, rarity: &str) -> SortFacts {
        SortFacts {
            name: "Card".into(),
            type_line: type_line.into(),
            colours: colours.into(),
            identity: colours.into(),
            rarity: rarity.into(),
            ..SortFacts::default()
        }
    }

    #[test]
    fn facts_read_as_the_stock_sorts_read_cards() {
        let elf = card("Kindred Artifact — Elf", "G", "rare");
        assert_eq!(elf.types(), ["Kindred", "Artifact"]);
        assert_eq!(
            card("Sorcery // Sorcery", "", "").types(),
            ["Sorcery"],
            "a split card's halves' types once"
        );
        assert_eq!(
            card("Tribal Instant — Elf", "", "").types(),
            ["Kindred", "Instant"]
        );
        assert_eq!(
            card("Legendary Creature — Elf Druid", "", "").other_types(),
            ["Legendary", "Elf", "Druid"]
        );
        // Colour: colorless, black, blue, green, red, white, then multicolored alike.
        let order: Vec<u32> = ["", "B", "U", "G", "R", "W", "UR"]
            .iter()
            .map(|letters| colour_key(letters))
            .collect();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(colour_key("WB"), colour_key("UR"));
        assert!(identity_hash("") < identity_hash("G"));
        assert!(identity_hash("B") < identity_hash("U"));
        assert_ne!(identity_hash("WB"), identity_hash("UR"));
        // Basic lands carry XMage's Land rarity, sorted first.
        assert_eq!(
            card("Basic Land — Forest", "", "common").rarity(),
            ("Land", 1)
        );
        assert_eq!(card("Land", "", "common").rarity(), ("Common", 2));
        assert_eq!(card("Creature", "", "bonus").rarity(), ("Bonus", 7));
        assert_eq!(colour_symbols("UR"), "{U}{R}");
        assert_eq!(colour_symbols(""), "{C}");
    }
}
