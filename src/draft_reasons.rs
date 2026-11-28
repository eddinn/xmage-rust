//! Reasons to take a card from a draft pack, from your picks so far, as XMage Nexus's draft
//! helper gives them beside its picks (it never picks for you, and neither does this). They sit
//! beside the server's own suggestions, which rank by card ratings: rarity, whether the card is
//! in the two colours your picks lean to, whether it removes creatures, and whether your picks
//! are short of creatures or of cheap spells.

/// What a card is, as far as the reasons go.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub cost: String,
    pub type_line: String,
    pub rules: String,
    pub rarity: String,
}

impl Facts {
    fn colours(&self) -> Vec<char> {
        crate::autopay::colours_in(&self.cost)
    }

    fn land(&self) -> bool {
        self.type_line.split_whitespace().any(|word| word == "Land")
    }

    fn creature(&self) -> bool {
        self.type_line
            .split_whitespace()
            .any(|word| word == "Creature")
    }
}

/// The colours your picks lean to: the two they ask for most, by coloured symbols, when those
/// are ahead of the third; only the first when the second ties with the third; none when the
/// first ties too.
fn leaning(picks: &[Facts]) -> Vec<char> {
    let mut counts: Vec<(char, usize)> = "WUBRG".chars().map(|colour| (colour, 0)).collect();
    for pick in picks {
        for symbol in pick
            .cost
            .split('{')
            .filter_map(|part| part.split_once('}'))
            .map(|(s, _)| s)
        {
            for (colour, count) in counts.iter_mut() {
                if symbol
                    .split('/')
                    .any(|part| part.len() == 1 && part.starts_with(*colour))
                {
                    *count += 1;
                }
            }
        }
    }
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let ahead = |place: usize| counts[place].1 > counts[place + 1].1;
    let lead = if ahead(1) {
        2
    } else if ahead(0) {
        1
    } else {
        0
    };
    counts
        .into_iter()
        .take(lead)
        .filter(|(_, count)| *count > 0)
        .map(|(colour, _)| colour)
        .collect()
}

/// The reasons to take this card now, best first; none for a card with nothing to say.
pub fn reasons(card: &Facts, picks: &[Facts]) -> Vec<String> {
    let mut reasons = Vec::new();
    match card.rarity.to_lowercase().as_str() {
        "mythic" => reasons.push("Mythic rare".to_owned()),
        "rare" => reasons.push("Rare".to_owned()),
        _ => {}
    }
    let rules = card.rules.to_lowercase();
    // Removal destroys, exiles, damages, fights or shrinks a target, in one sentence; one that
    // prevents damage protects instead.
    let removal = rules
        .split(['.', '\n'])
        .filter(|sentence| !sentence.contains("prevent"))
        .any(|sentence| {
            [
                "destroy target",
                "exile target",
                "fights target",
                "damage to any target",
            ]
            .iter()
            .any(|phrase| sentence.contains(phrase))
                || (sentence.contains("damage to target") && sentence.contains("creature"))
                || (sentence.contains("target creature") && sentence.contains("gets -"))
        });
    if removal {
        reasons.push("Removal".to_owned());
    }
    let colours = card.colours();
    let spells: Vec<&Facts> = picks.iter().filter(|pick| !pick.land()).collect();
    if spells.len() >= 4 {
        let leaning = leaning(picks);
        let names: Vec<String> = leaning.iter().map(char::to_string).collect();
        if leaning.is_empty() {
            // Picks spread evenly over colours: nothing to say about colour yet.
        } else if colours.is_empty() && !card.land() {
            reasons.push("Colourless: fits any deck".to_owned());
        } else if !colours.is_empty() && colours.iter().all(|colour| leaning.contains(colour)) {
            reasons.push(format!("In your colours ({})", names.join("/")));
        } else if !colours.is_empty() {
            reasons.push(format!("Outside your colours ({})", names.join("/")));
        }
        let creatures = spells.iter().filter(|pick| pick.creature()).count();
        if card.creature() && creatures * 2 < spells.len() {
            reasons.push(format!(
                "Your picks need creatures ({creatures} of {})",
                spells.len()
            ));
        }
        let cheap = spells
            .iter()
            .filter(|pick| crate::deck_stats::mana_value(&pick.cost) <= 2)
            .count();
        if !card.land()
            && crate::deck_stats::mana_value(&card.cost) <= 2
            && cheap * 4 < spells.len()
        {
            reasons.push(format!("Fills your early curve ({cheap} cheap so far)"));
        }
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(cost: &str, type_line: &str, rules: &str, rarity: &str) -> Facts {
        Facts {
            cost: cost.into(),
            type_line: type_line.into(),
            rules: rules.into(),
            rarity: rarity.into(),
        }
    }

    #[test]
    fn reasons_follow_the_picks_so_far() {
        let sorcery = |cost: &str| card(cost, "Sorcery", "", "common");
        let picks = vec![
            sorcery("{3}{B}"),
            sorcery("{4}{B}"),
            sorcery("{3}{R}"),
            sorcery("{2}{R}{R}"),
            card("{4}{B}", "Creature — Zombie", "", "common"),
        ];
        let doom_blade = card(
            "{1}{B}",
            "Instant",
            "Destroy target nonblack creature.",
            "rare",
        );
        assert_eq!(
            reasons(&doom_blade, &picks),
            [
                "Rare",
                "Removal",
                "In your colours (B/R)",
                "Fills your early curve (0 cheap so far)"
            ]
        );
        let bears = card("{1}{G}", "Creature — Bear", "", "common");
        assert_eq!(
            reasons(&bears, &picks),
            [
                "Outside your colours (B/R)",
                "Your picks need creatures (1 of 5)",
                "Fills your early curve (0 cheap so far)"
            ]
        );
        let mind_stone = card("{2}", "Artifact", "", "uncommon");
        assert_eq!(reasons(&mind_stone, &picks)[0], "Colourless: fits any deck");
        assert!(
            reasons(&bears, &picks[..2]).is_empty(),
            "too few picks to lean"
        );
        let reproach = card(
            "{1}{W}",
            "Instant",
            "Gideon's Reproach deals 4 damage to target attacking or blocking creature.",
            "common",
        );
        assert!(reasons(&reproach, &[]).contains(&"Removal".to_owned()));
        let shield = card(
            "{W}",
            "Instant",
            "Prevent the next 4 damage that would be dealt to target creature this turn.",
            "common",
        );
        assert!(
            !reasons(&shield, &[]).contains(&"Removal".to_owned()),
            "prevention protects"
        );
        // White, blue and red two symbols each: no lean to name.
        let even = vec![
            sorcery("{1}{W}{W}"),
            sorcery("{1}{U}{U}"),
            sorcery("{1}{R}{R}"),
            card("{4}", "Artifact", "", "common"),
        ];
        assert!(
            !reasons(&bears, &even)
                .iter()
                .any(|reason| reason.contains("colours")),
            "a tie names no colours"
        );
    }
}
