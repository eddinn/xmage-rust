//! Announcements over the seats, as MTG Arena shows a player's choice as a bubble over their
//! portrait ("Scry: 0 top, 1 bottom."), so everyone sees what was chosen without reading the
//! log. They are read from XMage's game log: the lines that tell a choice or a result the board
//! doesn't show by itself, in the words XMage writes them (`PlayerImpl`, the mulligans,
//! `VoteHandler` and the `Choose…Effect` classes of 1.4.63):
//!
//! - "Alice scries 2", "Alice surveils 1"
//! - "Alice keeps hand", "Alice decides to take mulligan", "Alice mulligans down to 6 cards",
//!   "Alice mulligans for free."
//! - "Alice chose heads", "Alice chose to keep tails", "Alice won the flip"
//! - "[Roll a die] Alice rolled 1d20, result: 17"
//! - "Alice discards Shock"
//! - "Iona, Shield of Emeria: Alice has chosen Blue", "Pithing Needle: Alice, chosen name: [Shock]",
//!   "Council's Judgment: Alice voted for Grizzly Bears"
//!
//! A line names its player either first, after a die roll's tag, or after its source and a
//! colon. A trailing " (source: …)" is left out, as the bubble sits by the player anyway.
use uuid::Uuid;

/// The player a log line tells about and what to show over their seat, when the line is one
/// worth announcing.
pub fn announcement(line: &str, players: &[(Uuid, &str)]) -> Option<(Uuid, String)> {
    let line = line.trim();
    let line = line.split(" (source: ").next().unwrap_or(line);
    let line = line.trim().trim_end_matches('.').trim();
    // Where the player's name may stand: first, after a die roll's tag, or after a source and
    // a colon (any colon, as a name such as "Circle of Protection: Red" holds one too).
    let mut starts = vec![0];
    for tag in ["[Roll a die] ", "[Roll a planar die] "] {
        if line.starts_with(tag) {
            starts.push(tag.len());
        }
    }
    starts.extend(line.match_indices(": ").map(|(colon, _)| colon + 2));
    // The longest name first, so "Computer 10" isn't read as "Computer 1".
    let mut named: Vec<&(Uuid, &str)> = players
        .iter()
        .filter(|(_, name)| !name.is_empty())
        .collect();
    named.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));
    for start in starts {
        let text = &line[start..];
        for (id, name) in &named {
            let Some(rest) = text.strip_prefix(name) else {
                continue;
            };
            let said = match rest.strip_prefix(' ') {
                Some(rest) => words(rest),
                None => rest
                    .strip_prefix(", chosen name: [")
                    .map(|card| format!("Named {}", card.trim_end_matches(']'))),
            };
            if let Some(said) = said {
                return Some((*id, without_object_tags(&said)));
            }
        }
    }
    None
}

/// The words without XMage's short object tags, as in "Mountain [26d]", which help in the log
/// but not over a seat or in a question.
pub fn without_object_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(" [") {
        let tag = &rest[open + 2..];
        let is_tag = tag.len() >= 4
            && tag.as_bytes()[3] == b']'
            && tag[..3].bytes().all(|byte| byte.is_ascii_hexdigit());
        if is_tag {
            out.push_str(&rest[..open]);
            rest = &tag[4..];
        } else {
            out.push_str(&rest[..open + 2]);
            rest = tag;
        }
    }
    out.push_str(rest);
    out
}

/// What a player did, from the words after their name, put short.
fn words(rest: &str) -> Option<String> {
    let after = |prefix: &str| rest.strip_prefix(prefix).map(str::trim);
    let said = if let Some(amount) = after("scries ") {
        format!("Scry {amount}")
    } else if let Some(amount) = after("surveils ") {
        format!("Surveil {amount}")
    } else if rest == "keeps hand" {
        "Kept the hand".to_owned()
    } else if rest == "decides to take mulligan" {
        "Mulligan".to_owned()
    } else if let Some(size) = after("mulligans down to ") {
        let size = size.trim_end_matches(" cards").trim_end_matches(" card");
        format!("Mulligan to {size}")
    } else if rest == "mulligans for free" {
        "Free mulligan".to_owned()
    } else if let Some(side) = after("chose to keep ") {
        format!("Kept {side}")
    } else if rest.starts_with("won the flip") {
        "Won the flip".to_owned()
    } else if rest.starts_with("lost the flip") {
        "Lost the flip".to_owned()
    } else if let Some(roll) = after("rolled ") {
        format!("Rolled {roll}")
    } else if let Some(card) = after("discards ") {
        format!("Discarded {card}")
    } else if rest == "has secretly chosen an opponent" {
        "Chose an opponent in secret".to_owned()
    } else if let Some(choice) = after("has chosen:").or_else(|| after("has chosen ")) {
        format!("Chose {choice}")
    } else if let Some(choice) = after("chose ") {
        format!("Chose {choice}")
    } else {
        format!("Voted for {}", after("voted for ")?)
    };
    Some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmage_log_lines_become_announcements() {
        let alice = Uuid::from_u128(1);
        let computer = Uuid::from_u128(2);
        let tenth = Uuid::from_u128(3);
        let players = [
            (alice, "Alice"),
            (computer, "Computer 1"),
            (tenth, "Computer 10"),
        ];
        let said = |line: &str| announcement(line, &players);
        let to = |id: Uuid, text: &str| Some((id, text.to_owned()));
        assert_eq!(said("Alice scries 2 (source: Opt)"), to(alice, "Scry 2"));
        assert_eq!(said("Alice surveils 1"), to(alice, "Surveil 1"));
        assert_eq!(said("Alice keeps hand"), to(alice, "Kept the hand"));
        assert_eq!(
            said("Computer 1 decides to take mulligan"),
            to(computer, "Mulligan")
        );
        assert_eq!(
            said("Computer 1 mulligans down to 6 cards"),
            to(computer, "Mulligan to 6")
        );
        assert_eq!(
            said("Alice mulligans down to 1 card"),
            to(alice, "Mulligan to 1")
        );
        assert_eq!(
            said("Alice mulligans for free."),
            to(alice, "Free mulligan")
        );
        assert_eq!(said("Computer 10 chose heads"), to(tenth, "Chose heads"));
        assert_eq!(said("Alice chose to keep tails"), to(alice, "Kept tails"));
        assert_eq!(
            said("Alice won the flip (source: Krark's Thumb)"),
            to(alice, "Won the flip")
        );
        assert_eq!(
            said("[Roll a die] Alice rolled 1d20, result: 17"),
            to(alice, "Rolled 1d20, result: 17")
        );
        assert_eq!(said("Alice discards Shock"), to(alice, "Discarded Shock"));
        assert_eq!(
            said("Alice discards Mountain [26d]"),
            to(alice, "Discarded Mountain"),
            "XMage's object tag"
        );
        assert_eq!(
            said("Pithing Needle [a1b]: Alice, chosen name: [Shock]"),
            to(alice, "Named Shock")
        );
        assert_eq!(
            said("Iona, Shield of Emeria: Computer 1 has chosen Blue"),
            to(computer, "Chose Blue")
        );
        assert_eq!(
            said("Mirror of the Forebears: Alice has chosen: Elf"),
            to(alice, "Chose Elf")
        );
        assert_eq!(
            said("Pithing Needle: Alice, chosen name: [Shock]"),
            to(alice, "Named Shock")
        );
        assert_eq!(
            said("Council's Judgment: Computer 1 voted for Grizzly Bears"),
            to(computer, "Voted for Grizzly Bears")
        );
        assert_eq!(
            said("Stalking Leonin: Alice has secretly chosen an opponent."),
            to(alice, "Chose an opponent in secret")
        );
        // Lines the board shows by itself, and lines about no player, aren't announced.
        assert_eq!(
            said("Alice casts Shock [a30] targeting Computer 1 from hand"),
            None
        );
        assert_eq!(said("Computer 1 draws a card"), None);
        assert_eq!(
            said("Island Sanctuary:  Chosen basic land type is Island"),
            None
        );
        assert_eq!(said("Bob scries 2"), None, "not a player of this game");
        assert_eq!(
            said("Circle of Protection: Red: Alice has chosen Elf"),
            to(alice, "Chose Elf"),
            "a colon in the source's name"
        );
    }
}
