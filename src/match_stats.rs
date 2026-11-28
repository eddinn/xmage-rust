//! A game in numbers for the result window, as XMage Nexus closes a game with its statistics:
//! turns, damage dealt and life lost, spells cast, creatures that died on each side, and your
//! star, the creature of yours that attacked most. Counted from the views the client recorded
//! (the last view of each step), so it reads what the views show: damage is life lost by the
//! opponents, whatever its cause.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use crate::game::GameView;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchStats {
    pub turns: i64,
    /// Life the opponents lost.
    pub damage_dealt: i64,
    pub life_lost: i64,
    pub life_gained: i64,
    /// Spells you cast: cards from your hand that reached the stack.
    pub spells_cast: usize,
    /// Creatures that died: yours, and the opponents'.
    pub creatures_died: (usize, usize),
    /// Your creature that attacked most, and how many times.
    pub star: Option<(String, usize)>,
}

/// The game in numbers, from its recorded steps in order; none for a game with fewer than two.
pub fn stats(steps: &[Arc<GameView>], me: Uuid) -> Option<MatchStats> {
    if steps.len() < 2 {
        return None;
    }
    let mut stats = MatchStats {
        turns: steps.last().map_or(0, |view| view.turn),
        ..MatchStats::default()
    };
    let mut from_hand: HashSet<Uuid> = HashSet::new();
    let mut cast: HashSet<Uuid> = HashSet::new();
    let mut attacks: HashMap<Uuid, (String, HashSet<(i64, Uuid)>)> = HashMap::new();
    for pair in steps.windows(2) {
        let (before, after) = (&pair[0], &pair[1]);
        for player in &after.players {
            let Some(old) = before.players.iter().find(|old| old.id == player.id) else {
                continue;
            };
            let change = player.life - old.life;
            if player.id == me {
                if change < 0 {
                    stats.life_lost -= change;
                } else {
                    stats.life_gained += change;
                }
            } else if change < 0 {
                stats.damage_dealt -= change;
            }
            // Creatures that left the battlefield for a graveyard died.
            for card in old.battlefield.iter().filter(|card| card.is_creature()) {
                let gone = !after
                    .players
                    .iter()
                    .any(|seat| seat.battlefield.iter().any(|now| now.id == card.id));
                let buried = after
                    .players
                    .iter()
                    .any(|seat| seat.graveyard.iter().any(|dead| dead.id == card.id));
                if gone && buried {
                    if player.id == me {
                        stats.creatures_died.0 += 1;
                    } else {
                        stats.creatures_died.1 += 1;
                    }
                }
            }
        }
        from_hand.extend(before.hand.iter().map(|card| card.id));
        for card in &after.stack {
            if from_hand.contains(&card.id) {
                cast.insert(card.id);
            }
        }
        let mine: HashSet<Uuid> = after
            .players
            .iter()
            .filter(|player| player.id == me)
            .flat_map(|player| player.battlefield.iter().map(|card| card.id))
            .collect();
        for group in &after.combat {
            for attacker in group
                .attackers
                .iter()
                .filter(|card| mine.contains(&card.id))
            {
                attacks
                    .entry(attacker.id)
                    .or_insert_with(|| (attacker.name.clone(), HashSet::new()))
                    .1
                    .insert((after.turn, group.defender_id.unwrap_or_default()));
            }
        }
    }
    stats.spells_cast = cast.len();
    stats.star = attacks
        .into_values()
        .map(|(name, times)| (name, times.len()))
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{CombatGroup, GameCard, GamePlayer};

    fn card(id: u128, name: &str, types: &str) -> GameCard {
        GameCard {
            id: Uuid::from_u128(id),
            name: name.into(),
            types: types.into(),
            ..GameCard::default()
        }
    }

    #[test]
    fn a_game_is_counted_from_its_steps() {
        let me = Uuid::from_u128(1);
        let bears = card(10, "Grizzly Bears", "CREATURE");
        let rats = card(20, "Typhoid Rats", "CREATURE");
        let bolt = card(11, "Lightning Bolt", "INSTANT");
        let step = |turn: i64,
                    my_life: i64,
                    their_life: i64,
                    hand: Vec<GameCard>,
                    stack: Vec<GameCard>,
                    theirs: Vec<GameCard>,
                    graveyard: Vec<GameCard>,
                    attack: bool| {
            Arc::new(GameView {
                turn,
                hand,
                stack,
                combat: if attack {
                    vec![CombatGroup {
                        defender_id: Some(Uuid::from_u128(2)),
                        attackers: vec![bears.clone()],
                        ..CombatGroup::default()
                    }]
                } else {
                    Vec::new()
                },
                players: vec![
                    GamePlayer {
                        id: me,
                        life: my_life,
                        battlefield: vec![bears.clone()],
                        ..GamePlayer::default()
                    },
                    GamePlayer {
                        id: Uuid::from_u128(2),
                        life: their_life,
                        battlefield: theirs,
                        graveyard,
                        ..GamePlayer::default()
                    },
                ],
                ..GameView::default()
            })
        };
        let steps = [
            step(
                1,
                20,
                20,
                vec![bolt.clone()],
                vec![],
                vec![rats.clone()],
                vec![],
                false,
            ),
            step(
                1,
                20,
                20,
                vec![],
                vec![bolt.clone()],
                vec![rats.clone()],
                vec![],
                false,
            ),
            step(1, 20, 20, vec![], vec![], vec![], vec![rats.clone()], false),
            step(2, 18, 20, vec![], vec![], vec![], vec![rats], false),
            step(3, 18, 18, vec![], vec![], vec![], vec![], true),
            step(5, 19, 16, vec![], vec![], vec![], vec![], true),
        ];
        let stats = stats(&steps, me).expect("a game");
        assert_eq!(
            stats,
            MatchStats {
                turns: 5,
                damage_dealt: 4,
                life_lost: 2,
                life_gained: 1,
                spells_cast: 1,
                creatures_died: (0, 1),
                star: Some(("Grizzly Bears".into(), 2)),
            }
        );
        assert_eq!(super::stats(&steps[..1], me), None);
    }
}
