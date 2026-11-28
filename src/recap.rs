//! What happened since your turn ended, told when your next turn starts, as XMage Nexus sums up
//! the opponents' turns and MTG Arena marks what is new: who played what, who attacked with
//! what, what left the battlefield, and how life totals moved. Built from the game views
//! before and after, so it needs nothing from the server beyond them.
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use crate::game::{GameCard, GameView};

/// The summary, and the permanents new since your turn ended, to mark on the table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recap {
    pub lines: Vec<String>,
    pub fresh: HashSet<Uuid>,
}

/// The recap of the turns between `before` (the last view of your turn) and `after` (the
/// first of your next one), with the views between them for the attacks; none when nothing
/// worth telling happened.
pub fn recap(
    before: &GameView,
    after: &GameView,
    between: &[Arc<GameView>],
    me: Uuid,
) -> Option<Recap> {
    let on_battlefield = |view: &GameView| -> HashSet<Uuid> {
        view.players
            .iter()
            .flat_map(|player| player.battlefield.iter().map(|card| card.id))
            .collect()
    };
    let earlier = on_battlefield(before);
    let mut recap = Recap::default();
    for player in &after.players {
        let previous = before.players.iter().find(|old| old.id == player.id);
        let played: Vec<&GameCard> = player
            .battlefield
            .iter()
            .filter(|card| !earlier.contains(&card.id))
            .collect();
        let gone: Vec<&GameCard> = previous
            .map(|old| {
                old.battlefield
                    .iter()
                    .filter(|card| !player.battlefield.iter().any(|now| now.id == card.id))
                    .collect()
            })
            .unwrap_or_default();
        let life = previous.map_or(0, |old| player.life - old.life);
        let mut parts = Vec::new();
        if player.id == me {
            if !gone.is_empty() {
                parts.push(format!("you lost {}", names(&gone)));
            }
            if life != 0 {
                parts.push(life_change("you", life, player.life));
            }
            if !parts.is_empty() {
                recap.lines.push(capitalise(&parts.join("; ")));
            }
            continue;
        }
        if !played.is_empty() {
            parts.push(format!("played {}", names(&played)));
            recap.fresh.extend(played.iter().map(|card| card.id));
        }
        let attackers: Vec<GameCard> = attacks(between, &player.name);
        if !attackers.is_empty() {
            let attackers: Vec<&GameCard> = attackers.iter().collect();
            parts.push(format!("attacked with {}", names(&attackers)));
        }
        if !gone.is_empty() {
            parts.push(format!("lost {}", names(&gone)));
        }
        if life != 0 {
            parts.push(life_change("", life, player.life));
        }
        if !parts.is_empty() {
            recap
                .lines
                .push(format!("{} {}", player.name, parts.join(", ")));
        }
    }
    (!recap.lines.is_empty()).then_some(recap)
}

/// The creatures a player attacked with in the views between, each once.
fn attacks(between: &[Arc<GameView>], player: &str) -> Vec<GameCard> {
    let mut seen = HashSet::new();
    let mut attackers = Vec::new();
    for view in between.iter().filter(|view| view.active_player == player) {
        for group in &view.combat {
            for card in &group.attackers {
                if seen.insert(card.id) {
                    attackers.push(card.clone());
                }
            }
        }
    }
    attackers
}

/// Names in order of first appearance, with a count for repeats: "Mountain, 2 × Goblin".
fn names(cards: &[&GameCard]) -> String {
    let mut counts: BTreeMap<usize, (String, usize)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for card in cards {
        let name = if card.name.is_empty() {
            "a face-down card".to_owned()
        } else {
            card.name.clone()
        };
        match order.iter().position(|known| *known == name) {
            Some(index) => counts.entry(index).or_default().1 += 1,
            None => {
                counts.insert(order.len(), (name.clone(), 1));
                order.push(name);
            }
        }
    }
    let parts: Vec<String> = counts
        .into_values()
        .map(|(name, count)| {
            if count > 1 {
                format!("{count} × {name}")
            } else {
                name
            }
        })
        .collect();
    match parts.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn life_change(who: &str, change: i64, now: i64) -> String {
    let verb = if change < 0 { "lost" } else { "gained" };
    let subject = if who.is_empty() {
        String::new()
    } else {
        format!("{who} ")
    };
    format!("{subject}{verb} {} life ({now} now)", change.abs())
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{CombatGroup, GamePlayer};

    fn card(id: u128, name: &str) -> GameCard {
        GameCard {
            id: Uuid::from_u128(id),
            name: name.into(),
            ..GameCard::default()
        }
    }

    fn player(id: u128, name: &str, life: i64, battlefield: Vec<GameCard>) -> GamePlayer {
        GamePlayer {
            id: Uuid::from_u128(id),
            name: name.into(),
            life,
            battlefield,
            ..GamePlayer::default()
        }
    }

    #[test]
    fn the_opponents_turn_is_told_in_a_line_each() {
        let me = Uuid::from_u128(1);
        let bears = card(10, "Grizzly Bears");
        let before = GameView {
            players: vec![
                player(1, "You", 20, vec![bears.clone(), card(11, "Forest")]),
                player(2, "Computer 1", 20, vec![card(20, "Mountain")]),
            ],
            ..GameView::default()
        };
        let guide = card(21, "Goblin Guide");
        let after = GameView {
            players: vec![
                player(1, "You", 17, vec![card(11, "Forest")]),
                player(
                    2,
                    "Computer 1",
                    20,
                    vec![
                        card(20, "Mountain"),
                        card(22, "Mountain"),
                        guide.clone(),
                        card(23, "Goblin"),
                        card(24, "Goblin"),
                    ],
                ),
            ],
            ..GameView::default()
        };
        let combat = Arc::new(GameView {
            active_player: "Computer 1".into(),
            combat: vec![CombatGroup {
                attackers: vec![guide],
                ..CombatGroup::default()
            }],
            ..GameView::default()
        });
        let told = recap(&before, &after, &[combat], me).expect("something happened");
        assert_eq!(
            told.lines,
            [
                "You lost Grizzly Bears; you lost 3 life (17 now)",
                "Computer 1 played Mountain, Goblin Guide and 2 × Goblin, attacked with Goblin Guide",
            ]
        );
        assert_eq!(told.fresh.len(), 4);
        assert!(!told.fresh.contains(&Uuid::from_u128(20)));
        assert_eq!(recap(&before, &before, &[], me), None, "a quiet turn");
    }
}
