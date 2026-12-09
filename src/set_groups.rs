//! The stock card selector's set choices (`ConstructedFormats`): "- All Sets", the format
//! groups of XMage's sets, the "* X Block" entries, and the sets themselves.
//!
//! The groups are worked out from XMage's own sets as stock does: by set type and release
//! date, the Standard validator's sets, and the block names. The sets are the catalogue's,
//! newest first, each block's entry just above its newest set.
use std::collections::HashSet;

use crate::catalogue::{XmageSet, xmage_sets};

/// What the stock selector shows for no set chosen.
pub const ALL_SETS: &str = "- All Sets";
/// What it shows for several chosen in the fast search.
pub const MULTIPLE: &str = "Multiple sets selected";

/// One entry of the set choice: its words, and the sets it stands for, by lower-case code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetEntry {
    pub label: String,
    pub codes: Vec<String>,
    /// The set's own code, for its icon; none for a group.
    pub set: Option<String>,
}

/// The stock format groups, in stock's order, each with the rule that puts a set in it.
/// XMage's inner set of its own tokens ("- XMAGE") has no Scryfall cards, so it is left out.
type Rule = fn(&XmageSet) -> bool;

const GROUPS: [(&str, Rule); 9] = [
    ("- Standard", |set| set.standard),
    ("- Extended", |set| {
        standard_legal(set) && set.released.as_str() > "2009-08-19"
    }),
    ("- Frontier", |set| {
        standard_legal(set) && set.released.as_str() > "2014-07-17"
    }),
    ("- Pioneer", |set| {
        standard_legal(set) && set.released.as_str() > "2012-10-04"
    }),
    ("- Modern", |set| {
        modern_legal(set) && set.released.as_str() > "2003-07-27"
    }),
    ("- Vintage / Legacy", |set| !joke_or_custom(set)),
    ("- Historic", |set| {
        (standard_legal(set) || set.kind == "MAGIC_ARENA") && set.released.as_str() > "2017-09-28"
    }),
    ("- Joke Sets", |set| set.kind == "JOKE_SET"),
    ("- Custom", |set| set.kind == "CUSTOM_SET"),
];

/// XMage's `SetType.isStandardLegal`.
fn standard_legal(set: &XmageSet) -> bool {
    matches!(
        set.kind.as_str(),
        "CORE" | "EXPANSION" | "SUPPLEMENTAL_STANDARD_LEGAL"
    )
}

/// XMage's `SetType.isModernLegal`.
fn modern_legal(set: &XmageSet) -> bool {
    standard_legal(set) || set.kind == "SUPPLEMENTAL_MODERN_LEGAL"
}

fn joke_or_custom(set: &XmageSet) -> bool {
    matches!(set.kind.as_str(), "JOKE_SET" | "CUSTOM_SET")
}

/// Every entry after "- All Sets": the groups, then the catalogue's sets (code and name,
/// newest first) with the block entries among them.
pub fn set_entries(catalogue: &[(String, String)]) -> Vec<SetEntry> {
    entries_from(xmage_sets(), catalogue)
}

fn entries_from(xmage: &[XmageSet], catalogue: &[(String, String)]) -> Vec<SetEntry> {
    let lower = |code: &str| code.to_lowercase();
    // Joke and custom sets go only in their own groups, as stock skips the rest for them.
    let mut entries: Vec<SetEntry> = GROUPS
        .iter()
        .map(|(label, rule)| SetEntry {
            label: (*label).to_owned(),
            codes: xmage
                .iter()
                .filter(|set| {
                    rule(set)
                        && (!joke_or_custom(set) || label.ends_with("Sets") || *label == "- Custom")
                })
                .map(|set| lower(&set.code))
                .collect(),
            set: None,
        })
        .collect();
    // Stock's blocks: expansions with a block name.
    let block_of = |code: &str| {
        xmage
            .iter()
            .find(|set| set.code.eq_ignore_ascii_case(code))
            .filter(|set| set.kind == "EXPANSION" && !set.block.is_empty())
            .map(|set| set.block.clone())
    };
    let mut shown = HashSet::new();
    for (code, name) in catalogue {
        if let Some(block) = block_of(code)
            && shown.insert(block.clone())
        {
            entries.push(SetEntry {
                label: format!("* {block} Block"),
                codes: xmage
                    .iter()
                    .filter(|set| set.kind == "EXPANSION" && set.block == block)
                    .map(|set| lower(&set.code))
                    .collect(),
                set: None,
            });
        }
        entries.push(SetEntry {
            label: format!("{name} ({code})"),
            codes: vec![lower(code)],
            set: Some(code.clone()),
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(code: &str, released: &str, kind: &str, standard: bool, block: &str) -> XmageSet {
        XmageSet {
            code: code.to_owned(),
            name: code.to_owned(),
            released: released.to_owned(),
            modern: false,
            standard,
            scryfall: true,
            wizards: false,
            grabbag: false,
            boosters: true,
            kind: kind.to_owned(),
            block: block.to_owned(),
            have: 0,
            missing: 0,
        }
    }

    #[test]
    fn the_groups_and_blocks_follow_stock_rules() {
        let xmage = [
            set("NEW", "2026-01-01", "EXPANSION", true, ""),
            set("KTK", "2014-09-26", "EXPANSION", false, "Khans of Tarkir"),
            set("FRF", "2015-01-23", "EXPANSION", false, "Khans of Tarkir"),
            set("RAV", "2005-09-24", "EXPANSION", false, "Ravnica"),
            set("LEA", "1993-08-05", "CORE", false, ""),
            set("UNH", "2004-11-19", "JOKE_SET", false, ""),
            set("MH1", "2019-06-14", "SUPPLEMENTAL_MODERN_LEGAL", false, ""),
            set("BBD", "2018-06-08", "SUPPLEMENTAL", false, "Battlebond"),
        ];
        let catalogue: Vec<(String, String)> =
            ["new", "mh1", "bbd", "frf", "ktk", "rav", "unh", "lea"]
                .iter()
                .map(|code| ((*code).to_owned(), code.to_uppercase()))
                .collect();
        let entries = entries_from(&xmage, &catalogue);
        let codes = |label: &str| {
            entries
                .iter()
                .find(|entry| entry.label == label)
                .map(|entry| entry.codes.clone())
                .unwrap_or_default()
        };
        assert_eq!(codes("- Standard"), ["new"]);
        assert_eq!(
            codes("- Frontier"),
            ["new", "ktk", "frf"],
            "after 17 July 2014"
        );
        assert_eq!(codes("- Modern"), ["new", "ktk", "frf", "rav", "mh1"]);
        assert_eq!(codes("- Joke Sets"), ["unh"]);
        assert!(!codes("- Vintage / Legacy").contains(&"unh".to_owned()));
        assert_eq!(codes("* Khans of Tarkir Block"), ["ktk", "frf"]);
        assert!(
            codes("* Battlebond Block").is_empty(),
            "only expansions make blocks"
        );
        let labels: Vec<&str> = entries[GROUPS.len()..]
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        assert_eq!(
            labels[..5],
            [
                "NEW (new)",
                "MH1 (mh1)",
                "BBD (bbd)",
                "* Khans of Tarkir Block",
                "FRF (frf)"
            ],
            "a block above its newest set"
        );
    }
}
