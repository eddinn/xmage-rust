//! Keyword abilities as small icons. MTG Arena marks a permanent's keywords, such as flying or
//! lifelink, with icons along the lower part of its frame and shows abilities a permanent
//! gained in blue. This client does the same with its own glyphs from egui's bundled fonts, and
//! explains each keyword in the card's tooltip and inspector.
use eframe::egui::Color32;

use crate::game::GameCard;

pub struct Keyword {
    /// The keyword as XMage starts a rules line with it, in lower case.
    pub name: &'static str,
    pub glyph: &'static str,
    pub color: Color32,
    /// A short explanation in plain words.
    pub meaning: &'static str,
}

const fn keyword(
    name: &'static str,
    glyph: &'static str,
    color: (u8, u8, u8),
    meaning: &'static str,
) -> Keyword {
    Keyword {
        name,
        glyph,
        color: Color32::from_rgb(color.0, color.1, color.2),
        meaning,
    }
}

const EVASION: (u8, u8, u8) = (176, 156, 222);
const POISON: (u8, u8, u8) = (150, 226, 96);

pub const KEYWORDS: &[Keyword] = &[
    keyword(
        "flying",
        "🕊",
        (125, 190, 255),
        "Can't be blocked except by creatures with flying or reach.",
    ),
    keyword(
        "reach",
        "🕸",
        (128, 204, 112),
        "Can block creatures with flying.",
    ),
    keyword(
        "first strike",
        "🗡",
        (255, 176, 88),
        "Deals combat damage before creatures without first strike.",
    ),
    keyword(
        "double strike",
        "⚔",
        (255, 146, 64),
        "Deals combat damage twice: with first strikers, then with everyone else.",
    ),
    keyword(
        "deathtouch",
        "☠",
        (176, 224, 128),
        "Any damage it deals to a creature destroys that creature.",
    ),
    keyword(
        "lifelink",
        "♥",
        (255, 116, 146),
        "Damage it deals also gains its controller that much life.",
    ),
    keyword(
        "vigilance",
        "👁",
        (250, 222, 112),
        "Attacking doesn't tap it.",
    ),
    keyword(
        "haste",
        "⚡",
        (255, 124, 84),
        "Can attack and use its tap abilities as soon as it comes under your control.",
    ),
    keyword(
        "trample",
        "👣",
        (156, 212, 96),
        "Combat damage beyond what its blockers need goes through to what it attacks.",
    ),
    keyword(
        "menace",
        "😈",
        (240, 96, 96),
        "Can't be blocked except by two or more creatures.",
    ),
    keyword("defender", "🏰", (190, 190, 200), "Can't attack."),
    keyword(
        "crew",
        "⚓",
        (200, 170, 120),
        "Tap creatures with this much total power: this Vehicle becomes an artifact creature \
         until end of turn.",
    ),
    keyword(
        "hexproof",
        "🛡",
        (96, 212, 200),
        "Can't be the target of spells or abilities opponents control.",
    ),
    keyword(
        "shroud",
        "🚫",
        (176, 184, 196),
        "Can't be the target of any spells or abilities.",
    ),
    keyword(
        "ward",
        "🔒",
        (124, 182, 255),
        "When an opponent targets it, their spell or ability is countered unless they pay \
         the ward cost.",
    ),
    keyword(
        "indestructible",
        "💎",
        (242, 212, 124),
        "Lethal damage and \"destroy\" effects don't destroy it.",
    ),
    keyword("defender", "🚧", (206, 166, 116), "Can't attack."),
    keyword(
        "flash",
        "✨",
        (146, 194, 255),
        "Can be cast any time you could cast an instant.",
    ),
    keyword(
        "protection",
        "✚",
        (236, 236, 236),
        "Can't be blocked, targeted, dealt damage, enchanted or equipped by anything with the \
         named quality.",
    ),
    keyword(
        "prowess",
        "💪",
        (255, 172, 124),
        "Whenever its controller casts a noncreature spell, it gets +1/+1 until end of turn.",
    ),
    keyword(
        "exalted",
        "★",
        (250, 222, 112),
        "Whenever a creature its controller controls attacks alone, that creature gets \
         +1/+1 until end of turn.",
    ),
    keyword(
        "infect",
        "☣",
        POISON,
        "Deals damage to creatures as -1/-1 counters and to players as poison counters.",
    ),
    keyword(
        "toxic",
        "☣",
        POISON,
        "Players it deals combat damage to also get that many poison counters.",
    ),
    keyword(
        "fear",
        "👻",
        EVASION,
        "Can't be blocked except by artifact creatures and black creatures.",
    ),
    keyword(
        "intimidation",
        "👻",
        EVASION,
        "Can't be blocked except by artifact creatures and creatures that share a colour \
         with it.",
    ),
    keyword(
        "shadow",
        "👻",
        EVASION,
        "Can block or be blocked only by creatures with shadow.",
    ),
    keyword(
        "skulk",
        "👻",
        EVASION,
        "Can't be blocked by creatures with greater power.",
    ),
    keyword(
        "horsemanship",
        "👻",
        EVASION,
        "Can't be blocked except by creatures with horsemanship.",
    ),
    keyword("can't be blocked", "👻", EVASION, "Can't be blocked."),
    keyword("can't block", "🚫", (224, 124, 104), "Can't block."),
];

/// A keyword a card has, with XMage's text for it, such as "Ward {2}" or "Protection from red".
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub keyword: &'static Keyword,
    pub text: String,
    /// The permanent gained it; the card as printed doesn't have it.
    pub gained: bool,
}

impl std::fmt::Debug for Keyword {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name)
    }
}

impl PartialEq for Keyword {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

/// The keyword starting `part`, which must be the keyword alone or followed by its parameter.
fn lookup(part: &str) -> Option<&'static Keyword> {
    let lower = part.to_lowercase();
    KEYWORDS.iter().find(|keyword| {
        lower.strip_prefix(keyword.name).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with([' ', '—', '-', '{', '–']) || rest == ":"
        })
    })
}

/// Rules text without the reminder text in parentheses.
fn without_reminders(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut depth = 0_usize;
    for character in line.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(character),
            _ => {}
        }
    }
    plain
}

/// The keywords in rules text, one per keyword, in the order the card lists them. A line counts
/// only when every comma-separated part of it is a keyword, so "Flying, vigilance" does and
/// "Creatures with flying get +1/+1" doesn't. `name` finds "Name can't block." lines.
pub fn in_rules(rules: &str, name: &str) -> Vec<(&'static Keyword, String)> {
    let mut found: Vec<(&'static Keyword, String)> = Vec::new();
    for line in rules.lines() {
        let line = without_reminders(line);
        let line = line.trim().trim_end_matches('.').trim();
        let own = (!name.is_empty())
            .then(|| line.strip_prefix(name))
            .flatten()
            .map(str::trim)
            .and_then(|rest| {
                KEYWORDS
                    .iter()
                    .filter(|keyword| keyword.name.starts_with("can't"))
                    .find(|keyword| rest.eq_ignore_ascii_case(keyword.name))
            });
        let parts: Vec<(&'static Keyword, String)> = if let Some(keyword) = own {
            vec![(keyword, capitalised(keyword.name))]
        } else {
            let parts: Vec<&str> = line
                .split([',', ';'])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect();
            let keywords: Vec<_> = parts.iter().map(|part| lookup(part)).collect();
            if parts.is_empty() || keywords.iter().any(Option::is_none) {
                continue;
            }
            keywords
                .into_iter()
                .zip(parts)
                .filter_map(|(keyword, part)| keyword.map(|keyword| (keyword, capitalised(part))))
                .collect()
        };
        for (keyword, text) in parts {
            if let Some((_, existing)) = found
                .iter_mut()
                .find(|(known, _)| known.name == keyword.name)
            {
                // Several instances, such as two protections, share one icon.
                if !existing.eq_ignore_ascii_case(&text) {
                    existing.push_str(", ");
                    existing.push_str(&text);
                }
            } else {
                found.push((keyword, text));
            }
        }
    }
    found
}

/// The keyword each of XMage's ability icons stands for (`CardIconType`, 1.4.63-V2): the
/// server marks these on a card from its abilities, as the stock client draws them.
const ICON_KEYWORDS: [(&str, &str); 13] = [
    ("ABILITY_FLYING", "flying"),
    ("ABILITY_DEFENDER", "defender"),
    ("ABILITY_DEATHTOUCH", "deathtouch"),
    ("ABILITY_LIFELINK", "lifelink"),
    ("ABILITY_DOUBLE_STRIKE", "double strike"),
    ("ABILITY_FIRST_STRIKE", "first strike"),
    ("ABILITY_CREW", "crew"),
    ("ABILITY_TRAMPLE", "trample"),
    ("ABILITY_HEXPROOF", "hexproof"),
    ("ABILITY_INFECT", "infect"),
    ("ABILITY_INDESTRUCTIBLE", "indestructible"),
    ("ABILITY_VIGILANCE", "vigilance"),
    ("ABILITY_REACH", "reach"),
];

/// A card's keywords, marking those its permanent gained over the printed card. The keywords
/// come from its rules text, and from XMage's ability icons for one the text doesn't show as a
/// keyword line, so every icon the stock client draws is here too.
pub fn of_card(card: &GameCard) -> Vec<Found> {
    let printed = card
        .original_rules
        .as_ref()
        .map(|rules| in_rules(rules, &card.name));
    let mut found: Vec<Found> = in_rules(&card.rules, &card.name)
        .into_iter()
        .map(|(keyword, text)| Found {
            keyword,
            text,
            gained: printed.as_ref().is_some_and(|printed| {
                !printed.iter().any(|(known, _)| known.name == keyword.name)
            }),
        })
        .collect();
    for icon in &card.icons {
        let Some(keyword) = ICON_KEYWORDS
            .iter()
            .find(|(kind, _)| *kind == icon.kind)
            .and_then(|(_, name)| KEYWORDS.iter().find(|keyword| keyword.name == *name))
        else {
            continue;
        };
        if found.iter().any(|known| known.keyword.name == keyword.name) {
            continue;
        }
        found.push(Found {
            keyword,
            text: capitalised(keyword.name),
            gained: printed.as_ref().is_some_and(|printed| {
                !printed.iter().any(|(known, _)| known.name == keyword.name)
            }),
        });
    }
    found
}

fn capitalised(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rules: &str, name: &str) -> Vec<(&'static str, String)> {
        in_rules(rules, name)
            .into_iter()
            .map(|(keyword, text)| (keyword.name, text))
            .collect()
    }

    #[test]
    fn keyword_lines_become_icons_and_other_text_does_not() {
        assert_eq!(
            names(
                "Flying, vigilance\nLifelink (Damage dealt by this creature also causes you \
                 to gain that much life.)\nCreatures you control with flying get +1/+1.",
                "Serra Angel",
            ),
            vec![
                ("flying", "Flying".to_owned()),
                ("vigilance", "Vigilance".to_owned()),
                ("lifelink", "Lifelink".to_owned()),
            ]
        );
        assert_eq!(
            names("Ward {2}\nprotection from red\nProtection from blue", ""),
            vec![
                ("ward", "Ward {2}".to_owned()),
                (
                    "protection",
                    "Protection from red, Protection from blue".to_owned()
                ),
            ]
        );
        // Flashback is not flash, and a keyword inside a sentence is not the card's own.
        assert!(names("Flashback {2}{R}", "").is_empty());
        assert!(names("Target creature gains flying until end of turn.", "").is_empty());
        assert_eq!(
            names("Wall of Stone can't block.\nDefender", "Wall of Stone"),
            vec![
                ("can't block", "Can't block".to_owned()),
                ("defender", "Defender".to_owned())
            ]
        );
    }

    #[test]
    fn every_icon_is_in_the_bundled_fonts() {
        // A glyph the fonts lack would draw as an empty box on the card.
        let context = eframe::egui::Context::default();
        let _ = context.run(eframe::egui::RawInput::default(), |_| {});
        let font = eframe::egui::FontId::proportional(14.0);
        context.fonts_mut(|fonts| {
            for keyword in KEYWORDS {
                assert!(
                    fonts.has_glyphs(&font, keyword.glyph),
                    "{} uses {}",
                    keyword.name,
                    keyword.glyph
                );
            }
            // The seat arrows, the overflow mark, XMage's arrow entity and the tags of XMage's
            // card icons (crown, ring, targets, restrictions) use them too.
            assert!(fonts.has_glyphs(&font, "⏶⏷…➡👑💍⛔"));
        });
    }

    #[test]
    fn keywords_a_permanent_gained_are_marked() {
        let card = GameCard {
            name: "Bear".into(),
            rules: "Trample\nFlying".into(),
            original_rules: Some("Trample".into()),
            ..GameCard::default()
        };
        let found = of_card(&card);
        assert_eq!(
            found
                .iter()
                .map(|found| (found.keyword.name, found.gained))
                .collect::<Vec<_>>(),
            vec![("trample", false), ("flying", true)]
        );
        // Without the printed card, as for an opponent's face-down card, nothing counts as gained.
        let unknown = GameCard {
            original_rules: None,
            ..card
        };
        assert!(of_card(&unknown).iter().all(|found| !found.gained));
    }

    #[test]
    fn xmage_ability_icons_add_the_keywords_the_text_lacks() {
        let icon = |kind: &str| crate::game::CardIcon {
            kind: kind.into(),
            ..crate::game::CardIcon::default()
        };
        let card = GameCard {
            name: "Vehicle".into(),
            rules: "Flying\nCrew 3 (Tap any number of creatures you control with total power 3 \
                    or more: This Vehicle becomes an artifact creature until end of turn.)"
                .into(),
            icons: vec![
                icon("ABILITY_FLYING"),
                icon("ABILITY_CREW"),
                icon("ABILITY_DEFENDER"),
                icon("OTHER_COST_X"),
            ],
            ..GameCard::default()
        };
        assert_eq!(
            of_card(&card)
                .iter()
                .map(|found| (found.keyword.name, found.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("flying", "Flying"),
                ("crew", "Crew 3"),
                ("defender", "Defender")
            ]
        );
    }
}
