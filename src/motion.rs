//! Movement on the board. Each card glides from where it was last drawn to its new place and
//! fades in when it first appears. Arrows remember when they appeared so they can draw in.
use std::collections::HashMap;

use eframe::egui::{Rect, emath::easing};
use uuid::Uuid;

pub const MOVE_SECONDS: f64 = 0.28;
pub const APPEAR_SECONDS: f64 = 0.24;
/// A card that leaves the screen is remembered this long, so it can glide in from where it
/// was when it reappears elsewhere, such as from the hand to the stack.
const FORGET_SECONDS: f64 = 1.5;

#[derive(Clone, Copy, Debug)]
struct Track {
    from: Rect,
    to: Rect,
    start: f64,
    appeared: f64,
    seen: f64,
    /// The frame it was last drawn in.
    seen_frame: u64,
    /// Whether the card lay tapped where it was last placed; unknown for one seeded to glide in.
    tapped: Option<bool>,
}

/// A card's footprint turned the other way about the bottom-left corner it keeps, as a card
/// tapping or untapping turns: the same card, landscape for portrait or the other way round.
fn turned(rect: Rect) -> Rect {
    Rect::from_min_size(
        eframe::egui::pos2(rect.left(), rect.bottom() - rect.width()),
        eframe::egui::vec2(rect.height(), rect.width()),
    )
}

/// How long a glide takes at the chosen speed; none while animations don't move.
fn move_seconds() -> f64 {
    if crate::effects::moves() {
        crate::effects::seconds(MOVE_SECONDS)
    } else {
        0.0
    }
}

/// How long a card takes to fade in; none while animations are off.
fn appear_seconds() -> f64 {
    if crate::effects::fades() {
        crate::effects::seconds(APPEAR_SECONDS)
    } else {
        0.0
    }
}

/// How far along a change of `length` seconds is, 1 when it takes no time.
fn progress(elapsed: f64, length: f64) -> f32 {
    if length <= 0.0 {
        1.0
    } else {
        easing::cubic_out((elapsed / length).clamp(0.0, 1.0) as f32)
    }
}

impl Track {
    fn current(&self, now: f64) -> Rect {
        let t = progress(now - self.start, move_seconds());
        Rect::from_min_max(
            self.from.min.lerp(self.to.min, t),
            self.from.max.lerp(self.to.max, t),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub rect: Rect,
    pub opacity: f32,
}

#[derive(Default)]
pub struct Motion {
    cards: HashMap<Uuid, Track>,
    arrows: HashMap<(Uuid, Uuid), (f64, f64, u64)>,
    now: f64,
    moving: bool,
    /// Frames drawn so far, so a card is forgotten after frames without it, not after a pause
    /// in which nothing was drawn at all.
    frame: u64,
}

impl Motion {
    pub fn begin(&mut self, now: f64) {
        self.now = now;
        self.moving = false;
        self.frame += 1;
        let frame = self.frame;
        // A card is forgotten once it has been off the screen for a while and for a few frames:
        // a pause in which nothing is drawn (the client waiting for you) forgets nothing.
        self.cards
            .retain(|_, track| now - track.seen < FORGET_SECONDS || frame - track.seen_frame < 3);
        // Arrows that weren't drawn for half a second draw in again when they come back. The
        // gap allows for slow frames under software rendering.
        self.arrows
            .retain(|_, (_, seen, seen_frame)| now - *seen < 0.5 || frame - *seen_frame < 3);
    }

    /// Where to draw a card whose layout puts it at `target` this frame, tapped or not.
    ///
    /// A card that taps or untaps changes its footprint's shape. Its glide is turned with it, so
    /// it moves as the same card while it turns: gliding from the old shape to the new one would
    /// squash it into the new shape at once, the card turning inside that (tapping lands from a
    /// pile into the tapped pile did, 2026-11-30).
    pub fn place(&mut self, id: Uuid, target: Rect, tapped: bool) -> Placed {
        let now = self.now;
        let fresh = !self.cards.contains_key(&id);
        let track = self.cards.entry(id).or_insert(Track {
            from: target,
            to: target,
            start: now - MOVE_SECONDS,
            appeared: now,
            seen: now - 1.0,
            seen_frame: self.frame,
            tapped: Some(tapped),
        });
        if track.tapped.is_some_and(|was| was != tapped) {
            let current = turned(track.current(now));
            *track = Track {
                from: current,
                to: turned(track.to),
                start: now,
                ..*track
            };
        }
        track.tapped = Some(tapped);
        let opacity = progress(now - track.appeared, appear_seconds());
        // The same card can show in two places at once, such as a player's exile and a revealed
        // zone. Only its first place this frame glides; others are drawn where they belong, so
        // the two places never restart each other's movement.
        if !fresh && track.seen == now {
            return Placed {
                rect: target,
                opacity,
            };
        }
        if (track.to.min - target.min).length() > 0.5 || (track.to.max - target.max).length() > 0.5
        {
            *track = Track {
                from: track.current(now),
                to: target,
                start: now,
                ..*track
            };
        }
        track.seen = now;
        track.seen_frame = self.frame;
        let rect = track.current(now);
        self.moving |= now - track.start < move_seconds() || opacity < 1.0;
        Placed { rect, opacity }
    }

    /// Puts a card at `to` at once, without gliding there, as hand cards follow a scroll.
    pub fn snap(&mut self, id: Uuid, to: Rect) {
        if let Some(track) = self.cards.get_mut(&id) {
            track.from = to;
            track.to = to;
            track.start = self.now - 10.0;
        }
    }

    /// Makes a card's next placement glide in from `from`, as a card drawn from the library or
    /// a permanent coming down from the stack does.
    pub fn seed(&mut self, id: Uuid, from: Rect) {
        let long_ago = self.now - 10.0;
        self.cards.insert(
            id,
            Track {
                from,
                to: from,
                start: long_ago,
                appeared: long_ago,
                seen: self.now - 1.0,
                seen_frame: self.frame,
                tapped: None,
            },
        );
    }

    /// Where a card was last drawn, while it is remembered after leaving the screen.
    pub fn last_rect(&self, id: Uuid) -> Option<Rect> {
        self.cards.get(&id).map(|track| track.to)
    }

    /// Seconds since an arrow between these two objects first appeared.
    pub fn arrow_age(&mut self, from: Uuid, to: Uuid) -> f64 {
        let now = self.now;
        let frame = self.frame;
        let (born, seen, seen_frame) = self.arrows.entry((from, to)).or_insert((now, now, frame));
        *seen = now;
        *seen_frame = frame;
        now - *born
    }

    /// Whether anything is still moving, so the screen must keep repainting.
    pub fn animating(&self) -> bool {
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Vec2};

    fn at(x: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, 0.0), Vec2::new(100.0, 139.0))
    }

    #[test]
    fn a_pause_without_frames_forgets_nothing() {
        let mut motion = Motion::default();
        let id = Uuid::from_u128(5);
        motion.begin(10.0);
        motion.place(id, at(0.0), false);
        motion.begin(10.0 + APPEAR_SECONDS);
        motion.place(id, at(0.0), false);
        // Twenty seconds without a frame, as while the client waits for you.
        motion.begin(30.0);
        assert!(motion.last_rect(id).is_some(), "still remembered");
        assert_eq!(
            motion.place(id, at(0.0), false).opacity,
            1.0,
            "no fade-in again"
        );
        // Gone from the screen for a few frames and a while: forgotten.
        for step in 1..=4 {
            motion.begin(30.0 + f64::from(step));
        }
        assert!(motion.last_rect(id).is_none());
    }

    #[test]
    fn a_seeded_card_glides_in_from_where_it_was_seeded() {
        let mut motion = Motion::default();
        motion.begin(10.0);
        let id = Uuid::from_u128(7);
        motion.seed(id, at(0.0));
        let first = motion.place(id, at(100.0), false);
        assert_eq!(first.rect, at(0.0), "it starts at the seed");
        assert_eq!(first.opacity, 1.0, "no fade-in");
        motion.begin(10.0 + MOVE_SECONDS);
        assert_eq!(motion.place(id, at(100.0), false).rect, at(100.0));
    }

    #[test]
    fn cards_fade_in_then_glide_to_new_places() {
        let id = Uuid::from_u64_pair(1, 1);
        let mut motion = Motion::default();
        motion.begin(10.0);
        let first = motion.place(id, at(0.0), false);
        assert_eq!((first.rect, first.opacity), (at(0.0), 0.0));
        assert!(motion.animating());

        motion.begin(10.0 + APPEAR_SECONDS);
        assert_eq!(motion.place(id, at(0.0), false).opacity, 1.0);
        motion.begin(11.0);
        let steady = motion.place(id, at(0.0), false);
        assert_eq!(steady.rect, at(0.0));
        assert!(!motion.animating());

        // A new place in the next frame starts a glide from the old one that ends exactly on
        // the target.
        motion.begin(11.1);
        let start = motion.place(id, at(300.0), false);
        assert_eq!(start.rect, at(0.0));
        motion.begin(11.1 + MOVE_SECONDS / 2.0);
        let middle = motion.place(id, at(300.0), false).rect.min.x;
        assert!(middle > 150.0 && middle < 300.0, "{middle}");
        motion.begin(11.1 + MOVE_SECONDS);
        assert_eq!(motion.place(id, at(300.0), false).rect, at(300.0));
    }

    #[test]
    fn a_card_drawn_twice_in_one_frame_settles() {
        let id = Uuid::from_u64_pair(1, 3);
        let mut motion = Motion::default();
        motion.begin(1.0);
        motion.place(id, at(0.0), false);
        assert_eq!(motion.place(id, at(400.0), false).rect, at(400.0));
        for frame in 1..=10 {
            motion.begin(2.0 + f64::from(frame) * 0.016);
            assert_eq!(motion.place(id, at(0.0), false).rect, at(0.0));
            assert_eq!(motion.place(id, at(400.0), false).rect, at(400.0));
        }
        assert!(!motion.animating());
    }

    #[test]
    fn cards_forget_their_place_after_leaving_the_screen() {
        let id = Uuid::from_u64_pair(1, 2);
        let mut motion = Motion::default();
        motion.begin(1.0);
        motion.place(id, at(0.0), false);
        // Frames without it, for longer than it is remembered.
        for frame in 1..=3 {
            motion.begin(1.0 + f64::from(frame) * 0.1);
        }
        motion.begin(1.0 + FORGET_SECONDS + 0.1);
        let back = motion.place(id, at(500.0), false);
        assert_eq!((back.rect, back.opacity), (at(500.0), 0.0));
    }

    #[test]
    fn arrows_age_while_drawn_and_restart_after_a_gap() {
        let (a, b) = (Uuid::from_u64_pair(2, 1), Uuid::from_u64_pair(2, 2));
        let mut motion = Motion::default();
        motion.begin(5.0);
        assert_eq!(motion.arrow_age(a, b), 0.0);
        motion.begin(5.05);
        assert!((motion.arrow_age(a, b) - 0.05).abs() < 1e-9);
        // Frames without it for over half a second: it draws in again.
        for frame in 1..=3 {
            motion.begin(5.05 + f64::from(frame) * 0.2);
        }
        motion.begin(6.0);
        assert_eq!(motion.arrow_age(a, b), 0.0);
    }

    #[test]
    fn a_card_that_taps_turns_its_glide_with_it() {
        let mut motion = Motion::default();
        let id = Uuid::from_u128(9);
        motion.begin(10.0);
        motion.place(id, at(0.0), false);
        motion.begin(11.0);
        motion.place(id, at(0.0), false);
        // Tapped, and moved to the tapped pile 200 points on: its footprint turns landscape.
        let tapped = Rect::from_min_size(Pos2::new(200.0, 39.0), Vec2::new(139.0, 100.0));
        motion.begin(12.0);
        let start = motion.place(id, tapped, true).rect;
        // It starts where it was, already the tapped card's shape, rather than squashed there.
        assert_eq!(start, turned(at(0.0)));
        assert_eq!(start.size(), tapped.size());
        motion.begin(13.0);
        assert_eq!(motion.place(id, tapped, true).rect, tapped);
    }
}
