//! A game in numbers for the result window, as XMage Nexus closes a game with its statistics:
//! turns, life lost by each side, spells cast, creatures that died on each side, and your
//! star, the creature of yours that attacked most. Counted from the views the client recorded
//! (the last view of each step). A life total can drop for any reason, including payment
//! of a cost or damage from a third player. Spells and deaths are counted by the game panel as each view
//! and log line arrives, since most spells are cast and resolved within one step, and a
//! creature cast and killed in the same main phase shows in no step's last view.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use crate::game::GameView;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchStats {
    pub turns: i64,
    /// Life the opponents lost.
    pub opponents_life_lost: i64,
    pub life_lost: i64,
    pub life_gained: i64,
    /// Spells you cast: cards from your hand that reached the stack.
    pub spells_cast: usize,
    /// Creatures that died: yours, and the opponents'.
    pub creatures_died: (usize, usize),
    /// Your creature that attacked most, and how many times.
    pub star: Option<(String, usize)>,
}

/// The game in numbers, from its recorded steps in order, the spells you cast and the
/// creatures that died (see `deaths`); none for a game with fewer than two steps.
pub fn stats(
    steps: &[Arc<GameView>],
    me: Uuid,
    spells_cast: usize,
    creatures_died: (usize, usize),
) -> Option<MatchStats> {
    if steps.len() < 2 {
        return None;
    }
    let mut stats = MatchStats {
        turns: steps.last().map_or(0, |view| view.turn),
        spells_cast,
        creatures_died,
        ..MatchStats::default()
    };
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
                stats.opponents_life_lost -= change;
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
    stats.star = attacks
        .into_values()
        .map(|(name, times)| (name, times.len()))
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
    Some(stats)
}

/// The creatures that died between two views, yours and the opponents': those that left the
/// battlefield for a graveyard. A token is never seen in a graveyard (it ceases to exist
/// there), so a creature token that left counts as died; one exiled or returned to hand
/// instead can't be told apart in the views.
pub fn deaths(before: &GameView, after: &GameView, me: Uuid) -> (usize, usize) {
    let mut died = (0, 0);
    for player in &before.players {
        for card in player.battlefield.iter().filter(|card| card.is_creature()) {
            let gone = !after
                .players
                .iter()
                .any(|seat| seat.battlefield.iter().any(|now| now.id == card.id));
            let buried = card.token
                || after
                    .players
                    .iter()
                    .any(|seat| seat.graveyard.iter().any(|dead| dead.id == card.id));
            if gone && buried {
                if player.id == me {
                    died.0 += 1;
                } else {
                    died.1 += 1;
                }
            }
        }
    }
    died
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
        let died = steps.windows(2).fold((0, 0), |sum, pair| {
            let died = deaths(&pair[0], &pair[1], me);
            (sum.0 + died.0, sum.1 + died.1)
        });
        let stats = stats(&steps, me, 1, died).expect("a game");
        assert_eq!(
            stats,
            MatchStats {
                turns: 5,
                opponents_life_lost: 4,
                life_lost: 2,
                life_gained: 1,
                spells_cast: 1,
                creatures_died: (0, 1),
                star: Some(("Grizzly Bears".into(), 2)),
            }
        );
        assert_eq!(super::stats(&steps[..1], me, 0, (0, 0)), None);
    }

    #[test]
    fn a_creature_token_that_left_the_battlefield_died() {
        // Seen on macOS, 2026-12-07: two Soldier tokens died blocking and the result said one
        // creature of theirs died, the Savannah Lions that reached the graveyard.
        let me = Uuid::from_u128(1);
        let mut soldier = card(20, "Soldier Token", "CREATURE");
        soldier.token = true;
        let view = |theirs: Vec<GameCard>| {
            Arc::new(GameView {
                turn: 3,
                players: vec![
                    GamePlayer {
                        id: me,
                        ..GamePlayer::default()
                    },
                    GamePlayer {
                        id: Uuid::from_u128(2),
                        battlefield: theirs,
                        ..GamePlayer::default()
                    },
                ],
                ..GameView::default()
            })
        };
        assert_eq!(deaths(&view(vec![soldier]), &view(Vec::new()), me), (0, 1));
    }
}
