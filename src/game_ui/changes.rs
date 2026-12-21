//! What changed between two views of a game: spells cast and resolved, cards leaving the
//! stack, draws, numbers that moved, permanents that entered, commander damage, the mechanics
//! in play and the stock client's sounds for each change.
use super::*;

/// A spell you cast, rising from your hand to the middle of the table, then going to the stack.
pub(super) struct CastFlight {
    pub(super) stack_id: Uuid,
    pub(super) card: GameCard,
    pub(super) start: std::time::Instant,
    /// Where its card was in your hand, when the view that cast it came.
    pub(super) from: Option<egui::Rect>,
    /// Whether the stack's card has been set to glide in from the middle of the table.
    pub(super) seeded: bool,
}

/// Where a cast spell holds in the middle of the table: as large as another player's spell
/// shows.
pub(super) fn cast_centre(table: egui::Rect) -> egui::Rect {
    let width = (table.height() * 0.5).clamp(150.0, 260.0);
    egui::Rect::from_center_size(
        table.center(),
        egui::vec2(width, width * board::CARD_ASPECT),
    )
}

/// The spells you cast between two views: a new object on the stack (not an ability) whose
/// name a card that left your hand has. A spell on the stack has its own object in XMage, so it
/// pairs with the hand card by name: the stack object, the hand card and the spell's card.
pub(super) fn own_casts(before: &GameView, after: &GameView) -> Vec<(Uuid, Uuid, GameCard)> {
    let mut left_hand: Vec<&GameCard> = before
        .hand
        .iter()
        .filter(|card| !after.hand.iter().any(|now| now.id == card.id))
        .collect();
    let mut found = Vec::new();
    for card in after.stack.iter().filter(|card| !card.ability) {
        if before.stack.iter().any(|old| old.id == card.id) {
            continue;
        }
        if let Some(index) = left_hand.iter().position(|old| old.name == card.name) {
            found.push((card.id, left_hand.remove(index).id, card.clone()));
        }
    }
    found
}

/// The permanents that came down from the stack between two views: each spell that left the
/// stack, paired by name with a permanent new on the battlefield (the permanent and the spell).
pub(super) fn drops(before: &GameView, after: &GameView) -> Vec<(Uuid, Uuid)> {
    let on_before: HashSet<Uuid> = before
        .players
        .iter()
        .flat_map(|seat| seat.permanents().map(|card| card.id))
        .collect();
    let mut new: Vec<&GameCard> = after
        .players
        .iter()
        .flat_map(|seat| &seat.battlefield)
        .filter(|card| !on_before.contains(&card.id))
        .collect();
    let mut found = Vec::new();
    for spell in before.stack.iter().filter(|card| !card.ability) {
        if after.stack.iter().any(|now| now.id == spell.id) {
            continue;
        }
        if let Some(index) = new.iter().position(|card| card.name == spell.name) {
            found.push((new.remove(index).id, spell.id));
        }
    }
    found
}

/// A card leaving for a graveyard or exile.
pub(super) struct Departure {
    pub(super) card: GameCard,
    pub(super) kind: DepartureKind,
    /// When it starts: a card leaving the stack waits for those above it.
    pub(super) start: std::time::Instant,
    /// Where the card was last drawn, read once when the flight begins.
    pub(super) from: Option<egui::Rect>,
    /// Whether it stays where it was until it starts, as a creature that died of damage does,
    /// so its toughness left ("0/-1", in red) shows before it goes.
    pub(super) held: bool,
}

/// How long a creature that died with damage marked stays on the table before it flies.
pub(super) const DAMAGE_HOLD_SECONDS: f32 = 0.8;

pub(super) enum DepartureKind {
    /// To this seat's Graveyard or Exile button.
    Zone(Uuid, &'static str),
}

/// What left between two views: each permanent, spell or card in your hand that went to a
/// graveyard or exile, flying to that seat's zone. What leaves the stack goes one after another,
/// top first. (Resolving spells once sent a bolt of light to each target; the player found them
/// noise and they were removed, 2026-11-28.)
pub(super) fn departures(
    before: &GameView,
    after: &GameView,
    now: std::time::Instant,
) -> Vec<Departure> {
    let mut found = Vec::new();
    let destination = |id: Uuid| {
        after.players.iter().find_map(|seat| {
            if seat.graveyard.iter().any(|card| card.id == id) {
                Some((seat.id, "Graveyard"))
            } else if seat.exile.iter().any(|card| card.id == id) {
                Some((seat.id, "Exile"))
            } else {
                None
            }
        })
    };
    // A spell on the stack has its own object (XMage's `Spell` takes its ability's id), so a
    // spell that resolved is found among the cards new in a graveyard or exile by its name.
    let mut arrivals: Vec<(Uuid, &'static str, &str)> = Vec::new();
    for seat in &after.players {
        let old = before.players.iter().find(|old| old.id == seat.id);
        for (zone, cards, known) in [
            ("Graveyard", &seat.graveyard, old.map(|old| &old.graveyard)),
            ("Exile", &seat.exile, old.map(|old| &old.exile)),
        ] {
            for card in cards {
                if !known.is_some_and(|known| known.iter().any(|was| was.id == card.id)) {
                    arrivals.push((seat.id, zone, card.name.as_str()));
                }
            }
        }
    }
    let still_on_stack = |id: Uuid| after.stack.iter().any(|card| card.id == id);
    let left: Vec<&GameCard> = before
        .stack
        .iter()
        .filter(|card| !still_on_stack(card.id))
        .collect();
    // A name is matched only when one spell of it left and one card of it arrived, so two
    // players' spells of the same name never fly to each other's graveyard.
    let once = |name: &str| {
        left.iter()
            .filter(|card| !card.ability && card.name == name)
            .count()
            == 1
            && arrivals
                .iter()
                .filter(|(_, _, known)| *known == name)
                .count()
                == 1
    };
    for (index, card) in before.stack.iter().enumerate() {
        if still_on_stack(card.id) {
            continue;
        }
        let start = now + std::time::Duration::from_secs_f32(DEPART_STAGGER * index as f32);
        let by_name = || {
            if card.ability || !once(&card.name) {
                return None;
            }
            arrivals
                .iter()
                .find(|(_, _, name)| *name == card.name)
                .map(|(seat, zone, _)| (*seat, *zone))
        };
        if let Some((seat, zone)) = destination(card.id).or_else(by_name) {
            found.push(Departure {
                card: card.clone(),
                kind: DepartureKind::Zone(seat, zone),
                start,
                from: None,
                held: false,
            });
        }
    }
    let elsewhere = before
        .players
        .iter()
        .flat_map(|seat| &seat.battlefield)
        .chain(&before.hand);
    for card in elsewhere {
        if let Some((seat, zone)) = destination(card.id) {
            // XMage sends the view with the damage before it checks what died, so a creature
            // that died of damage was last seen with its toughness at or below zero.
            let held = crate::board::damaged_stats(card)
                .and_then(|(_, toughness, _)| toughness.parse::<i64>().ok())
                .is_some_and(|toughness| toughness <= 0);
            let start = if held {
                now + std::time::Duration::from_secs_f32(crate::effects::seconds_f32(
                    DAMAGE_HOLD_SECONDS,
                ))
            } else {
                now
            };
            found.push(Departure {
                card: card.clone(),
                kind: DepartureKind::Zone(seat, zone),
                start,
                from: None,
                held,
            });
        }
    }
    found
}

/// How long the priority ring takes to fade in on the seat priority passes to.
pub(super) const PRIORITY_MOVE_SECONDS: f32 = 0.45;
/// How long the Victory or Defeat banner holds before it fades over a second.
pub(super) const BANNER_SECONDS: f64 = 4.0;

/// A player's last life total and when it last changed, for the life flash.
#[derive(Clone, Copy)]
pub(super) struct LifeMark {
    pub(super) value: i64,
    pub(super) change: i64,
    pub(super) at: f64,
}

/// What a permanent showed last, to float what changed off it: damage marked, power and
/// toughness, and counters.
#[derive(Clone, PartialEq)]
pub(super) struct CardNumbers {
    pub(super) damage: i64,
    pub(super) stats: String,
    pub(super) counters: Vec<(String, i64)>,
}

/// The changes worth floating off a card between two of its states, in words a player reads
/// at a glance: "-3" for damage (as damage is life lost), "+2/+2" or "-1/-1" for power and
/// toughness, and "+1 +1/+1" for a counter added. Damage that wears off at the end of the turn
/// and counters removed float nothing.
pub(super) fn number_changes(before: &CardNumbers, after: &CardNumbers) -> Vec<(String, bool)> {
    let mut changes = Vec::new();
    if after.damage > before.damage {
        changes.push((format!("-{}", after.damage - before.damage), false));
    }
    let numbers = |stats: &str| {
        let (power, toughness) = stats.split_once('/')?;
        Some((
            power.trim().parse::<i64>().ok()?,
            toughness.trim().parse::<i64>().ok()?,
        ))
    };
    if let (Some(old), Some(new)) = (numbers(&before.stats), numbers(&after.stats))
        && old != new
    {
        let (power, toughness) = (new.0 - old.0, new.1 - old.1);
        changes.push((format!("{power:+}/{toughness:+}"), power + toughness >= 0));
    }
    for (name, count) in &after.counters {
        let old = before
            .counters
            .iter()
            .find(|(known, _)| known == name)
            .map_or(0, |(_, count)| *count);
        if *count > old {
            changes.push((format!("+{} {name}", count - old), true));
        }
    }
    changes
}

/// Whether an object in a command zone is a commander, a card, rather than an emblem, a dungeon,
/// a plane or the like.
pub(super) fn is_commander(object: &GameCard) -> bool {
    object.types.split_whitespace().any(|kind| {
        matches!(
            kind,
            "CREATURE" | "PLANESWALKER" | "INSTANT" | "SORCERY" | "ARTIFACT"
        )
    }) && !object.type_line.to_lowercase().contains("emblem")
}

/// The view with each player's commanders on the battlefield marked, for the battlefield's
/// layout. XMage's permanents carry no such mark, so `known` keeps the names each player's
/// command zone has shown as commanders this game, as a commander leaves it when cast; a
/// permanent of that player's with one of those names, not a token, is their commander.
pub(super) fn mark_commanders(
    view: &Arc<GameView>,
    known: &mut HashMap<Uuid, HashSet<String>>,
) -> Arc<GameView> {
    for seat in &view.players {
        for object in seat.command.iter().filter(|object| is_commander(object)) {
            known
                .entry(seat.id)
                .or_default()
                .insert(object.name.clone());
        }
    }
    let commander = |seat: Uuid, card: &GameCard| {
        !card.token
            && known
                .get(&seat)
                .is_some_and(|names| names.contains(&card.name))
    };
    if !view
        .players
        .iter()
        .any(|seat| seat.battlefield.iter().any(|card| commander(seat.id, card)))
    {
        return Arc::clone(view);
    }
    let mut marked = (**view).clone();
    for seat in &mut marked.players {
        let id = seat.id;
        for card in &mut seat.battlefield {
            card.commander = card.commander || commander(id, card);
        }
    }
    Arc::new(marked)
}

/// The view with the permanents that came onto the battlefield this turn marked, from the
/// battlefield of the view before: a permanent that wasn't there before entered in this view's
/// turn. One that changes sides keeps its object and isn't new; one that leaves and comes back
/// is. The first view marks nothing, so a game joined midway shows no marks for what was
/// already there.
pub(super) fn mark_entered(
    view: &Arc<GameView>,
    seen: &mut Option<HashSet<Uuid>>,
    entered: &mut HashMap<Uuid, i64>,
) -> Arc<GameView> {
    // A permanent phasing in was there all along: phased out ones count as present.
    let now: HashSet<Uuid> = view
        .players
        .iter()
        .flat_map(|player| player.permanents().map(|card| card.id))
        .collect();
    if let Some(before) = seen.as_ref() {
        for id in now.difference(before) {
            entered.insert(*id, view.turn);
        }
    }
    entered.retain(|id, _| now.contains(id));
    *seen = Some(now);
    let new_this_turn = |card: &GameCard| entered.get(&card.id) == Some(&view.turn);
    if !view
        .players
        .iter()
        .flat_map(|player| &player.battlefield)
        .any(new_this_turn)
    {
        return Arc::clone(view);
    }
    let mut marked = (**view).clone();
    for card in marked
        .players
        .iter_mut()
        .flat_map(|player| player.battlefield.iter_mut())
    {
        card.entered = entered.get(&card.id) == Some(&view.turn);
    }
    Arc::new(marked)
}

/// The cards that came into your hand from your library between two views: new in the hand
/// and seen nowhere else before (a card returned from the table or a graveyard keeps its object
/// and isn't one). Only while the game is under way, so the opening hand and mulligans, which
/// show large already, aren't.
pub(super) fn drawn_cards(before: &GameView, after: &GameView) -> Vec<GameCard> {
    if before.step.is_empty() || after.step.is_empty() {
        return Vec::new();
    }
    // As many as your library shrank by: a card returned from the stack (whose spell had its
    // own object) or the command zone came from elsewhere.
    let library = |view: &GameView| {
        view.players
            .iter()
            .find(|player| Some(player.id) == view.player)
            .map(|player| player.library_count)
    };
    let drawn = match (library(before), library(after)) {
        (Some(before), Some(after)) => usize::try_from(before - after).unwrap_or(0),
        _ => return Vec::new(),
    };
    let known: HashSet<Uuid> = before
        .hand
        .iter()
        .chain(&before.stack)
        .chain(before.players.iter().flat_map(|player| {
            player
                .permanents()
                .chain(&player.graveyard)
                .chain(&player.exile)
                .chain(&player.command)
        }))
        .map(|card| card.id)
        .collect();
    // A spell that left the stack and a card of its name in your hand: returned, not drawn.
    let mut returned: Vec<&str> = before
        .stack
        .iter()
        .filter(|card| !card.ability && !after.stack.iter().any(|now| now.id == card.id))
        .map(|card| card.name.as_str())
        .collect();
    let mut cards = Vec::new();
    for card in after
        .hand
        .iter()
        .filter(|card| !known.contains(&card.id) && !card.face_down)
    {
        if let Some(index) = returned.iter().position(|name| *name == card.name) {
            returned.remove(index);
            continue;
        }
        cards.push(card.clone());
    }
    cards.truncate(drawn);
    cards
}

/// For XMage's scry and surveil choices (`PlayerImpl.scry` and `surveil` ask for the cards
/// "to PUT on the BOTTOM of your library (Scry)" or "into your GRAVEYARD (Surveil)"), the names
/// of the two rows: the cards that stay on top, and the ones you choose to move.
pub(super) fn library_split(message: &str) -> Option<(&'static str, &'static str)> {
    if message.contains("(Scry)") {
        Some(("Stay on top", "To the bottom"))
    } else if message.contains("(Surveil)") {
        Some(("Stay on top", "Into your graveyard"))
    } else {
        None
    }
}

type DamageTotals = HashMap<(Uuid, Uuid), (String, i64)>;

/// Totals stay visible when a commander moves into a hidden zone. The owner
/// stays the same even if the card changes controllers.
#[derive(Default)]
pub(super) struct CommanderDamage {
    owners: HashMap<Uuid, String>,
    totals: DamageTotals,
    turn_starts: VecDeque<(i64, DamageTotals)>,
    restarting: Option<i64>,
}

impl CommanderDamage {
    /// GameImpl.rollbackTurnsExecution announces the restore before play resumes.
    /// A second untap step alone can be an extra phase in a perfectly normal turn.
    pub(super) fn note_log(&mut self, line: &ChatEvent) {
        if line.kind == "GAME"
            && let Some(number) = line
                .message
                .trim()
                .strip_prefix("Player request: Rolling back to start of turn ")
            && let Ok(target) = number.parse::<i64>()
        {
            // The final combat view can follow this line. Wait for the restored
            // turn before replacing totals, or that view puts the hit back.
            self.restarting = Some(target);
        }
    }

    pub(super) fn record(&mut self, view: &mut Arc<GameView>) {
        // XMage offers rollback to the start of this turn or one of the prior three.
        // Restore hidden cards too. A commander may have no damage line after rollback.
        let current = self.turn_starts.back().map(|(turn, _)| *turn);
        let restarted = self.restarting == Some(view.turn)
            && matches!(
                view.step.as_str(),
                "UNTAP" | "UPKEEP" | "DRAW" | "PRECOMBAT_MAIN"
            );
        if restarted || current.is_some_and(|turn| view.turn < turn) {
            self.restarting = None;
            self.turn_starts.retain(|(turn, _)| *turn <= view.turn);
            self.totals = self
                .turn_starts
                .back()
                .filter(|(turn, _)| *turn == view.turn)
                .map(|(_, totals)| totals.clone())
                .unwrap_or_default();
        }
        if self
            .turn_starts
            .back()
            .is_none_or(|(turn, _)| *turn != view.turn)
        {
            self.turn_starts.push_back((view.turn, self.totals.clone()));
            if self.turn_starts.len() > 4 {
                self.turn_starts.pop_front();
            }
        }
        for (target, card, label, amount) in commander_damage(view, &mut self.owners) {
            self.totals.insert((target, card), (label, amount));
        }
        if !self.totals.is_empty() || !view.commander_damage.is_empty() {
            let mut rows: Vec<_> = self
                .totals
                .iter()
                .map(|(&(target, _), (label, amount))| (target, label.clone(), *amount))
                .collect();
            rows.sort_by(|a, b| a.1.cmp(&b.1));
            Arc::make_mut(view).commander_damage = rows;
        }
    }
}

/// Combat damage each commander dealt each player in a Commander game, read from the lines
/// XMage's `CommanderInfoWatcher` adds to a commander's rules ("Commander did 7 combat damage
/// to player Bob."), in every zone the view shows but the stack (where a spell has an object of
/// its own): the player, the commander's card, its label, the amount. Two commanders of one name
/// stay apart, by their cards.
pub(super) fn commander_damage(
    view: &GameView,
    owners: &mut HashMap<Uuid, String>,
) -> Vec<(Uuid, Uuid, String, i64)> {
    let mut found: Vec<(Uuid, Uuid, String, i64)> = Vec::new();
    let cards = view
        .players
        .iter()
        .flat_map(|seat| {
            seat.permanents()
                .chain(&seat.command)
                .chain(&seat.graveyard)
                .chain(&seat.exile)
                .map(move |card| (card, seat.name.as_str()))
        })
        .chain(view.hand.iter().map(|card| (card, "")));
    for (card, seat) in cards {
        for line in card.rules.lines() {
            let Some((_, rest)) = line.split_once(" did ") else {
                continue;
            };
            let Some((amount, player)) = rest.split_once(" combat damage to player ") else {
                continue;
            };
            let Ok(amount) = amount.trim().parse::<i64>() else {
                continue;
            };
            let player = player.trim().trim_end_matches('.');
            let Some(target) = view.players.iter().find(|seat| seat.name == player) else {
                continue;
            };
            // A commander shown twice (a card in two views) counts once.
            if !found
                .iter()
                .any(|(id, commander, _, _)| *id == target.id && *commander == card.id)
            {
                // Use the owner when control changes. Do not assign a revealed card
                // to the viewer just because it is in the hand they see.
                let owner = match card.owner.as_str() {
                    "" if !card.controller.is_empty() => &card.controller,
                    "" => seat,
                    "only controlled" => "",
                    name => name,
                };
                if !owner.is_empty() {
                    owners.entry(card.id).or_insert_with(|| owner.to_owned());
                }
                let label = match owners.get(&card.id) {
                    Some(owner) => format!("{owner} · {}", card.name),
                    None => card.name.clone(),
                };
                found.push((target.id, card.id, label, amount));
            }
        }
    }
    found
}

/// A mechanic in play beyond the cards: its name, who has it, and what it does.
#[derive(Debug, PartialEq)]
pub(super) struct Mechanic {
    pub(super) name: String,
    pub(super) holders: Vec<String>,
    pub(super) meaning: String,
}

/// The mechanics in play, from the view: the monarch and the initiative, each designation
/// (such as the city's blessing), counters on players (poison, energy, experience, rad and the
/// like), and what sits in command zones besides commanders (emblems, dungeons, the Ring,
/// planes), each with its holders and its meaning.
pub(super) fn mechanics(view: &GameView) -> Vec<Mechanic> {
    let mut found: Vec<Mechanic> = Vec::new();
    let mut add = |name: String, holder: String, meaning: &str| match found
        .iter_mut()
        .find(|known| known.name == name)
    {
        Some(known) => {
            if !known.holders.contains(&holder) {
                known.holders.push(holder);
            }
        }
        None => found.push(Mechanic {
            name,
            holders: vec![holder],
            meaning: meaning.to_owned(),
        }),
    };
    for seat in &view.players {
        if seat.monarch {
            add(
                "The monarch".into(),
                seat.name.clone(),
                "Draws a card at the end of their turn. A player who deals combat damage to \
                 the monarch becomes the monarch.",
            );
        }
        if seat.initiative {
            add(
                "The initiative".into(),
                seat.name.clone(),
                "Ventures into the Undercity on taking it and at the start of their upkeep. A \
                 player who deals combat damage to them takes it.",
            );
        }
        for designation in &seat.designations {
            let meaning = match designation.to_lowercase().as_str() {
                name if name.contains("blessing") => {
                    "Ascend: kept for the rest of the game once they control ten permanents."
                }
                _ => "",
            };
            add(designation.clone(), seat.name.clone(), meaning);
        }
        for (counter, count) in &seat.counters {
            let meaning = match counter.to_lowercase().as_str() {
                "poison" => "A player with ten or more poison counters loses the game.",
                "energy" => "Paid as {E} by the cards that use it.",
                "experience" => "Counted by the cards that care about experience.",
                "rad" => {
                    "At the start of their precombat main phase they mill that many cards and \
                     lose 1 life and a rad counter for each nonland card milled."
                }
                "ticket" => "Paid by Attractions and other cards that use tickets.",
                _ => "",
            };
            add(
                format!("{} counters", title_word(counter)),
                format!("{} ({count})", seat.name),
                meaning,
            );
        }
        for object in &seat.command {
            if is_commander(object) || object.name.is_empty() {
                continue;
            }
            let first = object.rules.lines().next().unwrap_or_default();
            add(object.name.clone(), seat.name.clone(), first);
        }
    }
    found
}

/// The turn's steps in XMage's order, as the game view names them.
pub(super) const TURN_STEPS: [&str; 13] = [
    "UNTAP",
    "UPKEEP",
    "DRAW",
    "PRECOMBAT_MAIN",
    "BEGIN_COMBAT",
    "DECLARE_ATTACKERS",
    "DECLARE_BLOCKERS",
    "FIRST_COMBAT_DAMAGE",
    "COMBAT_DAMAGE",
    "END_COMBAT",
    "POSTCOMBAT_MAIN",
    "END_TURN",
    "CLEANUP",
];

/// The stock client's sounds for what changed between two views (`BattlefieldPanel`,
/// `CardPanel` and `CombatManager`): one for permanents that entered, an artifact before a
/// creature before anything else; one when a creature left; one for tapping; and one each when
/// attackers or blockers are declared. With the table's cast and draw animations, also the two
/// stock sounds its client keeps unplayed: one when something goes on the stack and one when
/// you draw.
pub(super) fn view_sounds(before: &GameView, after: &GameView) -> Vec<Sound> {
    let permanents = |view: &GameView| -> HashMap<Uuid, (bool, bool, bool)> {
        view.players
            .iter()
            .flat_map(|player| &player.battlefield)
            .map(|card| {
                let types = card.types.to_ascii_lowercase();
                (
                    card.id,
                    (
                        types.contains("artifact"),
                        types.contains("creature"),
                        card.tapped,
                    ),
                )
            })
            .collect()
    };
    let (old, new) = (permanents(before), permanents(after));
    let entered: Vec<_> = new
        .iter()
        .filter(|(id, _)| !old.contains_key(id))
        .map(|(_, kind)| *kind)
        .collect();
    let mut sounds = Vec::new();
    if entered.iter().any(|(artifact, _, _)| *artifact) {
        sounds.push(Sound::AddArtifact);
    } else if entered.iter().any(|(_, creature, _)| *creature) {
        sounds.push(Sound::Summon);
    } else if !entered.is_empty() {
        sounds.push(Sound::AddPermanent);
    }
    if old
        .iter()
        .any(|(id, (_, creature, _))| *creature && !new.contains_key(id))
    {
        sounds.push(Sound::CreatureDied);
    }
    if new
        .iter()
        .any(|(id, (_, _, tapped))| *tapped && old.get(id).is_some_and(|(_, _, was)| !was))
    {
        sounds.push(Sound::TapPermanent);
    }
    let count = |view: &GameView, blockers: bool| -> usize {
        view.combat
            .iter()
            .map(|group| {
                if blockers {
                    group.blockers.len()
                } else {
                    group.attackers.len()
                }
            })
            .sum()
    };
    if count(after, false) > count(before, false) {
        sounds.push(Sound::Attack);
    }
    if count(after, true) > count(before, true) {
        sounds.push(Sound::Block);
    }
    if after
        .stack
        .iter()
        .any(|object| before.stack.iter().all(|known| known.id != object.id))
    {
        sounds.push(Sound::StackNew);
    }
    if !drawn_cards(before, after).is_empty() {
        sounds.push(Sound::Draw);
    }
    sounds
}
