//! Viewing a game saved by XMage. These callbacks belong to a replay cursor, even when
//! the original game's result is still open. They never enter a live game's event queue.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::game::GameView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Open,
    Start,
    Next,
    Previous,
    Skip,
    Stop,
}

/// ReplaySession.next(moves) discards this many states and then reads one more.
pub const SKIP_MOVES: i32 = 9;

impl Command {
    pub fn method(self) -> &'static str {
        match self {
            Self::Open => "replayInit",
            Self::Start => "replayStart",
            Self::Next => "replayNext",
            Self::Previous => "replayPrevious",
            Self::Skip => "replaySkipForward",
            Self::Stop => "replayStop",
        }
    }
}

#[derive(Debug)]
pub enum Response {
    Ready,
    Initial(Arc<GameView>),
    Update(Arc<GameView>),
    Done(String),
    Failed(String),
}

#[derive(Default)]
pub struct Sessions(HashMap<Uuid, Cursor>);

struct Cursor {
    // At most one outstanding request per server game, including during autoplay.
    pending: Option<(Command, Instant)>,
}

impl Sessions {
    pub fn request(&mut self, game: Uuid, command: Command) -> bool {
        if command == Command::Stop {
            return self.0.remove(&game).is_some();
        }
        let pending = Some((command, Instant::now() + Duration::from_secs(15)));
        if command == Command::Open {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.0.entry(game) {
                slot.insert(Cursor { pending });
                return true;
            }
        } else if let Some(cursor) = self.0.get_mut(&game) {
            let previous = cursor.pending.map(|(command, _)| command);
            if (command == Command::Start && previous == Some(Command::Open))
                || (command != Command::Start && previous.is_none())
            {
                cursor.pending = pending;
                return true;
            }
        }
        false
    }

    pub fn frame(&mut self, game: Uuid, initial: bool) -> bool {
        let Some(cursor) = self.0.get_mut(&game) else {
            return false;
        };
        if let Some((command, _)) = cursor.pending
            && command != Command::Open
            && (command == Command::Start) == initial
        {
            cursor.pending = None;
            return true;
        }
        false
    }

    pub fn expired(&self, now: Instant) -> Vec<Uuid> {
        self.0
            .iter()
            .filter_map(|(&game, cursor)| {
                cursor
                    .pending
                    .filter(|(_, deadline)| now >= *deadline)
                    .map(|_| game)
            })
            .collect()
    }

    pub fn games(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.0.keys().copied()
    }
}

#[test]
fn replay_callbacks_only_advance_the_requested_cursor() {
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let mut sessions = Sessions::default();
    assert!(!sessions.request(a, Command::Start));
    assert!(sessions.request(a, Command::Open));
    assert!(!sessions.request(a, Command::Open));
    assert!(!sessions.frame(a, true));
    assert!(sessions.request(a, Command::Start));
    assert!(sessions.request(b, Command::Open));
    assert!(!sessions.frame(a, false));
    assert!(sessions.frame(a, true));
    assert_eq!(
        sessions.expired(Instant::now() + Duration::from_secs(16)),
        [b]
    );
    for cmd in [Command::Next, Command::Previous, Command::Skip] {
        assert!(sessions.request(a, cmd));
        assert!(!sessions.request(a, cmd));
        assert!(sessions.frame(a, false));
    }
    assert!(sessions.request(a, Command::Stop));
    assert!(!sessions.frame(a, false));
    assert!(!sessions.request(a, Command::Next));
    assert!(sessions.request(b, Command::Start));
}

/// Controls for one tab. A delayed response cannot enqueue multiple Next calls.
pub struct Playback {
    pub game: Uuid,
    pub done: Option<String>,
    pub waiting: bool,
    next: Option<Instant>,
    position: usize,
    backwards: bool,
    follow_up: Option<Command>,
}

impl Playback {
    pub fn new(game: Uuid) -> Self {
        Self {
            game,
            done: None,
            waiting: true,
            next: None,
            position: 0,
            backwards: false,
            follow_up: None,
        }
    }

    // GameReplay.next reads then increments, previous decrements then reads. A direction
    // change therefore replays the current frame. Wait for that callback before the real
    // step, keeping only one request outstanding, even for autoplay or a skip.
    fn seek(&mut self, command: Command) -> Option<Command> {
        match command {
            Command::Next => self.position += 1,
            Command::Skip => self.position += 10,
            Command::Previous => self.position = self.position.checked_sub(1)?,
            _ => return None,
        }
        let backwards = command == Command::Previous;
        if self.backwards != backwards {
            self.backwards = backwards;
            self.follow_up = Some(command);
            return Some(if backwards {
                Command::Previous
            } else {
                Command::Next
            });
        }
        Some(command)
    }

    pub fn show(&mut self, ui: &mut eframe::egui::Ui) -> Option<Command> {
        if let Some(message) = &self.done {
            ui.label(message);
            return None;
        }
        let follow = if self.waiting {
            None
        } else {
            self.follow_up.take()
        };
        self.waiting |= follow.is_some();
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.next.is_some() { "Pause" } else { "Play" })
                .clicked()
            {
                self.next = self.next.is_none().then(Instant::now);
            }
            ui.add_enabled_ui(!self.waiting, |ui| {
                for (label, cmd) in [
                    ("Previous", Command::Previous),
                    ("Next", Command::Next),
                    ("Skip forward 10", Command::Skip),
                ] {
                    let enabled = cmd != Command::Previous || self.position > 0;
                    if ui
                        .add_enabled(enabled, eframe::egui::Button::new(label))
                        .clicked()
                    {
                        self.next = None;
                        command = Some(cmd);
                    }
                }
            });
            if self.waiting {
                ui.spinner();
            }
        });
        if !self.waiting
            && let Some(next) = &mut self.next
        {
            let now = Instant::now();
            if now >= *next {
                command = Some(Command::Next);
                *next = now + Duration::from_secs(1);
            }
            ui.ctx()
                .request_repaint_after(next.saturating_duration_since(now));
        }
        let command = follow.or_else(|| command.and_then(|cmd| self.seek(cmd)));
        self.waiting |= command.is_some();
        command
    }
}

#[test]
fn reverse_then_resume_does_not_repeat_a_frame() {
    use Command::*;
    let mut tab = Playback::new(Uuid::nil());
    assert_eq!(tab.seek(Previous), None);
    let mut cursor = 1; // REPLAY_INIT has consumed frame zero.
    for (command, frame) in [
        (Next, 1),
        (Previous, 0),
        (Skip, 10),
        (Previous, 9),
        (Previous, 8),
        (Next, 9),
    ] {
        let first = tab.seek(command).unwrap();
        let mut shown = 0;
        for step in [Some(first), tab.follow_up.take()].into_iter().flatten() {
            if step == Previous {
                cursor -= 1;
                shown = cursor;
            } else {
                if step == Skip {
                    cursor += SKIP_MOVES;
                }
                shown = cursor;
                cursor += 1;
            }
        }
        assert_eq!(shown, frame);
        assert_eq!(tab.position, frame as usize);
    }
}
