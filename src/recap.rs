//! What happened since your turn ended, told when your next turn starts, as XMage Nexus sums up
//! the opponents' turns and MTG Arena marks what is new: who played what, who cast what, who
//! attacked with what, what left the battlefield, and how life totals moved. Built from the
//! game views before, between and after and the game log's casts, so it needs nothing from
//! the server beyond them.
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
/// first of your next one), with the views between them for the attacks and the spells other
/// players cast meanwhile (caster and spell, in order, as the game log told them); none when
/// nothing worth telling happened.
pub fn recap(
    before: &GameView,
    after: &GameView,
    between: &[Arc<GameView>],
    cast: &[(String, String)],
    me: Uuid,
) -> Option<Recap> {
    let earlier = Permanents::of(before, me);
    let now = Permanents::of(after, me);
    let mut recap = Recap::default();
    // Your own line comes last, after what the others did to you, whoever went first.
    let mut yours = None;
    for player in &after.players {
        let previous = before.players.iter().find(|old| old.id == player.id);
        // Each permanent counts for its controller: an opponent's aura on your creature is
        // listed with your permanents, but it is theirs to have played.
        // A permanent that changed controller is gone for one and taken by the other. XMage
        // keeps a card's id across zones, so one that died and came back under another player
        // (reanimated by them) reads as taken too, which is true enough.
        let (taken, played): (Vec<&GameCard>, Vec<&GameCard>) = now
            .controlled_by(&player.name)
            .filter(|card| !earlier.controls(&player.name, card.id))
            .partition(|card| earlier.has(card.id));
        let gone: Vec<&GameCard> = if previous.is_some() {
            earlier
                .controlled_by(&player.name)
                .filter(|card| !now.controls(&player.name, card.id))
                .collect()
        } else {
            Vec::new()
        };
        let life = previous.map_or(0, |old| player.life - old.life);
        let mut parts = Vec::new();
        if player.id == me {
            if !taken.is_empty() {
                // Only other players' new permanents glow.
                parts.push(format!("you took {}", names(&now.labels(&taken))));
            }
            if !gone.is_empty() {
                parts.push(format!("you lost {}", names(&earlier.labels(&gone))));
            }
            if life != 0 {
                parts.push(life_change("you", life, player.life));
            }
            if !parts.is_empty() {
                yours = Some(capitalise(&parts.join("; ")));
            }
            continue;
        }
        if !played.is_empty() {
            parts.push(format!("played {}", names(&now.labels(&played))));
            recap.fresh.extend(played.iter().map(|card| card.id));
        }
        if !taken.is_empty() {
            parts.push(format!("took {}", names(&now.labels(&taken))));
            recap.fresh.extend(taken.iter().map(|card| card.id));
        }
        // A spell that became one of their new permanents is told once, as played; what is
        // left are spells that went to a graveyard or exile: an instant, a sorcery, a
        // countered creature.
        let mut permanents: Vec<&str> = played.iter().map(|card| card.name.as_str()).collect();
        let spells: Vec<String> = cast
            .iter()
            .filter(|(caster, _)| *caster == player.name)
            .filter_map(
                |(_, name)| match permanents.iter().position(|played| played == name) {
                    Some(index) => {
                        permanents.remove(index);
                        None
                    }
                    None => Some(name.clone()),
                },
            )
            .collect();
        if !spells.is_empty() {
            parts.push(format!("cast {}", names(&spells)));
        }
        let attackers: Vec<GameCard> = attacks(between, &player.name);
        if !attackers.is_empty() {
            let attackers: Vec<&GameCard> = attackers.iter().collect();
            parts.push(format!("attacked with {}", names(&now.labels(&attackers))));
        }
        if !gone.is_empty() {
            parts.push(format!("lost {}", names(&earlier.labels(&gone))));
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
    recap.lines.extend(yours);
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

/// The permanents in one view, each with its controller's name, and whether it is yours.
struct Permanents<'a> {
    cards: Vec<(&'a GameCard, &'a str)>,
    mine: Option<&'a str>,
}

impl<'a> Permanents<'a> {
    fn of(view: &'a GameView, me: Uuid) -> Self {
        let cards = view
            .players
            .iter()
            .flat_map(|player| {
                // Phased out permanents too, so phasing out or in isn't told as lost or played.
                player.permanents().map(|card| {
                    // A view without controllers (an old save) keeps the list's owner.
                    let controller = if card.controller.is_empty() {
                        player.name.as_str()
                    } else {
                        card.controller.as_str()
                    };
                    (card, controller)
                })
            })
            .collect();
        let mine = view
            .players
            .iter()
            .find(|player| player.id == me)
            .map(|player| player.name.as_str());
        Self { cards, mine }
    }

    fn has(&self, id: Uuid) -> bool {
        self.cards.iter().any(|(card, _)| card.id == id)
    }

    fn controls(&self, name: &str, id: Uuid) -> bool {
        self.cards
            .iter()
            .any(|(card, controller)| card.id == id && *controller == name)
    }

    fn controlled_by<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'a GameCard> + 'b {
        self.cards
            .iter()
            .filter(move |(_, controller)| *controller == name)
            .map(|(card, _)| *card)
    }

    /// Each card's name, and for an aura or equipment what it is on: "Pacifism on your
    /// Soldier Token". Those come last, so "Rancor on Llanowar Elves" never reads as if it
    /// were on the cards after it as well.
    fn labels(&self, cards: &[&GameCard]) -> Vec<String> {
        let mut cards = cards.to_vec();
        cards.sort_by_key(|card| card.attached_to.is_some());
        cards
            .iter()
            .map(|card| {
                let name = if card.name.is_empty() {
                    "a face-down card".to_owned()
                } else {
                    card.name.clone()
                };
                let host = card
                    .attached_to
                    .and_then(|id| self.cards.iter().find(|(host, _)| host.id == id));
                match host {
                    Some((host, controller)) if Some(*controller) == self.mine => {
                        let host = if host.name.is_empty() {
                            "face-down card"
                        } else {
                            &host.name
                        };
                        format!("{name} on your {host}")
                    }
                    Some((host, _)) => {
                        let host = if host.name.is_empty() {
                            "a face-down card"
                        } else {
                            &host.name
                        };
                        format!("{name} on {host}")
                    }
                    None => name,
                }
            })
            .collect()
    }
}

/// Names in order of first appearance, with a count for repeats: "Mountain, 2 × Goblin".
fn names(labels: &[String]) -> String {
    let mut counts: BTreeMap<usize, (String, usize)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for name in labels {
        let name = name.clone();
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
        let told = recap(&before, &after, &[combat], &[], me).expect("something happened");
        assert_eq!(
            told.lines,
            [
                "Computer 1 played Mountain, Goblin Guide and 2 × Goblin, attacked with Goblin Guide",
                "You lost Grizzly Bears; you lost 3 life (17 now)",
            ]
        );
        assert_eq!(told.fresh.len(), 4);
        assert!(!told.fresh.contains(&Uuid::from_u128(20)));
        assert_eq!(recap(&before, &before, &[], &[], me), None, "a quiet turn");
    }

    #[test]
    fn an_opponents_spells_are_told_as_cast() {
        // Seen on macOS, 2026-12-07: Computer 1 cast Sign in Blood on you while you auto-passed,
        // and the recap said only that you lost 2 life; no view showed the spell on the stack.
        // A creature spell that resolved is told once, as played; a countered one as cast.
        let me = Uuid::from_u128(1);
        let before = GameView {
            players: vec![
                player(1, "You", 20, vec![]),
                player(2, "Computer 1", 20, vec![card(20, "Swamp")]),
            ],
            ..GameView::default()
        };
        let after = GameView {
            players: vec![
                player(1, "You", 18, vec![]),
                player(
                    2,
                    "Computer 1",
                    20,
                    vec![card(20, "Swamp"), card(21, "Gravedigger")],
                ),
            ],
            ..GameView::default()
        };
        let cast = |spell: &str| ("Computer 1".to_owned(), spell.to_owned());
        let casts = [
            cast("Sign in Blood"),
            cast("Gravedigger"),
            cast("Gravedigger"),
        ];
        let told = recap(&before, &after, &[], &casts, me).expect("something happened");
        assert_eq!(
            told.lines,
            [
                "Computer 1 played Gravedigger, cast Sign in Blood and Gravedigger",
                "You lost 2 life (18 now)",
            ]
        );
        // Only spells: a turn of nothing but a cast is still told.
        let quiet = recap(&before, &before, &[], &[cast("Opt")], me);
        assert_eq!(
            quiet.map(|told| told.lines),
            Some(vec!["Computer 1 cast Opt".to_owned()])
        );
    }

    #[test]
    fn an_aura_is_told_after_the_other_permanents() {
        // Seen on macOS, 2026-12-07: "Computer 1 played Rancor on Llanowar Elves, Bloodbraid
        // Elf and Llanowar Elves" read as if Rancor were on all three.
        let me = Uuid::from_u128(1);
        let mut elves = card(20, "Llanowar Elves");
        elves.controller = "Computer 1".into();
        let before = GameView {
            players: vec![
                player(1, "You", 20, Vec::new()),
                player(2, "Computer 1", 20, vec![elves.clone()]),
            ],
            ..GameView::default()
        };
        let mut rancor = card(21, "Rancor");
        rancor.controller = "Computer 1".into();
        rancor.attached_to = Some(elves.id);
        let mut elf = card(22, "Bloodbraid Elf");
        elf.controller = "Computer 1".into();
        let mut cascaded = card(23, "Llanowar Elves");
        cascaded.controller = "Computer 1".into();
        let after = GameView {
            players: vec![
                player(1, "You", 20, Vec::new()),
                player(2, "Computer 1", 20, vec![elves, rancor, elf, cascaded]),
            ],
            ..GameView::default()
        };
        let told = recap(&before, &after, &[], &[], me).expect("something happened");
        assert_eq!(
            told.lines,
            ["Computer 1 played Bloodbraid Elf, Llanowar Elves and Rancor on Llanowar Elves"]
        );
    }

    #[test]
    fn a_creature_that_changed_controller_is_told_on_both_sides() {
        // Found in review, 2026-12-07: counting permanents for their controller left a stolen
        // creature out of the recap: on the battlefield both times, so neither played nor gone.
        let me = Uuid::from_u128(1);
        let mut bears = card(10, "Grizzly Bears");
        bears.controller = "You".into();
        let before = GameView {
            players: vec![
                player(1, "You", 20, vec![bears.clone()]),
                player(2, "Computer 1", 20, Vec::new()),
            ],
            ..GameView::default()
        };
        bears.controller = "Computer 1".into();
        let mut magic = card(20, "Control Magic");
        magic.controller = "Computer 1".into();
        magic.attached_to = Some(bears.id);
        let after = GameView {
            players: vec![
                player(1, "You", 20, Vec::new()),
                player(2, "Computer 1", 20, vec![bears.clone(), magic]),
            ],
            ..GameView::default()
        };
        let cast = [("Computer 1".to_owned(), "Control Magic".to_owned())];
        let told = recap(&before, &after, &[], &cast, me).expect("something happened");
        assert_eq!(
            told.lines,
            [
                "Computer 1 played Control Magic on Grizzly Bears, took Grizzly Bears",
                "You lost Grizzly Bears"
            ]
        );
        assert!(told.fresh.contains(&bears.id));
        // Taken back: yours again, theirs lost.
        let back = recap(&after, &before, &[], &[], me).expect("something happened");
        assert!(back.fresh.is_empty(), "yours don't glow");
        assert_eq!(
            back.lines,
            [
                "Computer 1 lost Grizzly Bears and Control Magic on Grizzly Bears",
                "You took Grizzly Bears"
            ]
        );
    }

    #[test]
    fn an_opponents_aura_on_your_creature_is_theirs_to_have_played() {
        // Seen on macOS, 2026-12-07: Computer 1 put Pacifism on a Soldier token, and the recap
        // said only that it played a Plains. XMage lists the aura with the token, under you.
        let me = Uuid::from_u128(1);
        let mut soldier = card(10, "Soldier Token");
        soldier.controller = "You".into();
        let mut finks = card(20, "Kitchen Finks");
        finks.controller = "Computer 1".into();
        let mut ours = card(11, "Pacifism");
        ours.controller = "You".into();
        ours.attached_to = Some(finks.id);
        let before = GameView {
            players: vec![
                player(1, "You", 18, vec![soldier.clone()]),
                player(2, "Computer 1", 15, vec![finks.clone(), ours.clone()]),
            ],
            ..GameView::default()
        };
        let mut theirs = card(21, "Pacifism");
        theirs.controller = "Computer 1".into();
        theirs.attached_to = Some(soldier.id);
        let mut plains = card(22, "Plains");
        plains.controller = "Computer 1".into();
        let after = GameView {
            players: vec![
                player(1, "You", 18, vec![soldier.clone(), theirs.clone()]),
                player(2, "Computer 1", 15, vec![finks.clone(), ours, plains]),
            ],
            ..GameView::default()
        };
        let told = recap(&before, &after, &[], &[], me).expect("something happened");
        assert_eq!(
            told.lines,
            ["Computer 1 played Plains and Pacifism on your Soldier Token"]
        );
        assert!(told.fresh.contains(&theirs.id));

        // The token dies and the aura with it: you lost the token, they lost their aura.
        let later = GameView {
            players: vec![
                player(1, "You", 18, Vec::new()),
                player(2, "Computer 1", 15, after.players[1].battlefield.clone()),
            ],
            ..GameView::default()
        };
        let told = recap(&after, &later, &[], &[], me).expect("something happened");
        assert_eq!(
            told.lines,
            [
                "Computer 1 lost Pacifism on your Soldier Token",
                "You lost Soldier Token",
            ]
        );
    }
}
