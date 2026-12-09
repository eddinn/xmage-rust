//! Replays the client records itself, as XMage Nexus does, so any game can be looked back on
//! and kept, whether or not the server saves games (XMage's own replays need a server with
//! `saveGameActivated`, which is off by default). Each step of a game keeps the last view of
//! it, with the game log up to then; a match can be rewound while it is played, saved as a
//! file, and opened later without a server. A replay file holds what you saw, your own hand
//! included, as gzipped JSON.
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::game::GameView;
use crate::wire::ChatEvent;

/// What a replay file says it is.
const FORMAT: &str = "xmage-rust-replay";
const VERSION: u32 = 1;
/// The most steps a game keeps; a long game keeps its first ones and its last.
const MAX_STEPS: usize = 600;
/// The most game log lines kept.
const MAX_LOG: usize = 4_000;
/// A replay file larger than this, unpacked, is refused.
const MAX_FILE_BYTES: u64 = 400 * 1024 * 1024;
/// The extension replay files are saved with.
pub const EXTENSION: &str = "xreplay";

/// One step of the game: its last view, and how many log lines had come by then.
#[derive(Clone)]
pub struct Step {
    pub view: Arc<GameView>,
    pub log: usize,
}

/// A game as the client saw it.
#[derive(Clone, Default)]
pub struct Recording {
    pub title: String,
    /// When the game began, as seconds since 1970.
    pub started: u64,
    pub steps: Vec<Step>,
    pub log: Vec<ChatEvent>,
}

impl Recording {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            started: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            ..Self::default()
        }
    }

    /// Keeps a view: in place of the last when it is of the same step, as a new step
    /// otherwise. Past the most steps, the middle of the game makes room.
    pub fn record_view(&mut self, view: &Arc<GameView>) {
        let step = Step {
            view: Arc::clone(view),
            log: self.log.len(),
        };
        match self.steps.last_mut() {
            Some(last) if same_step(&last.view, view) => *last = step,
            _ => {
                if self.steps.len() >= MAX_STEPS {
                    self.steps.remove(MAX_STEPS / 3);
                }
                self.steps.push(step);
            }
        }
    }

    pub fn record_log(&mut self, line: &ChatEvent) {
        if self.log.len() < MAX_LOG {
            self.log.push(line.clone());
            if let Some(last) = self.steps.last_mut() {
                last.log = self.log.len();
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let mut writer = GzEncoder::new(BufWriter::new(file), Compression::default());
        let out = FileOut {
            format: FORMAT,
            version: VERSION,
            title: &self.title,
            started: self.started,
            steps: self
                .steps
                .iter()
                .map(|step| StepOut {
                    view: &step.view,
                    log: step.log,
                })
                .collect(),
            log: &self.log,
        };
        serde_json::to_writer(&mut writer, &out).context("writing the replay")?;
        writer.finish()?.flush()?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut text = Vec::new();
        GzDecoder::new(BufReader::new(file))
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut text)
            .context("this isn't a replay file")?;
        ensure!(
            text.len() as u64 <= MAX_FILE_BYTES,
            "the replay file is too large"
        );
        let file: FileIn = serde_json::from_slice(&text).context("reading the replay")?;
        ensure!(file.format == FORMAT, "this isn't a replay file");
        ensure!(
            file.version <= VERSION,
            "the replay was saved by a newer client"
        );
        ensure!(!file.steps.is_empty(), "the replay has no steps");
        let log_len = file.log.len();
        Ok(Self {
            title: file.title,
            started: file.started,
            steps: file
                .steps
                .into_iter()
                .map(|step| Step {
                    view: Arc::new(step.view),
                    log: step.log.min(log_len),
                })
                .collect(),
            log: file.log,
        })
    }
}

/// Whether two views are of the same step of the same turn.
fn same_step(first: &GameView, second: &GameView) -> bool {
    first.turn == second.turn
        && first.step == second.step
        && first.active_player == second.active_player
}

/// A step as the rewind bar names it: "Turn 3 · Declare attackers · Alice".
pub fn step_label(view: &GameView) -> String {
    let step = view.step.replace('_', " ").to_lowercase();
    let mut step: Vec<char> = step.trim().chars().collect();
    if let Some(first) = step.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    let step: String = step.into_iter().collect();
    if view.turn == 0 {
        return "Before the game".to_owned();
    }
    let mut parts = vec![format!("Turn {}", view.turn)];
    parts.extend(
        [step, view.active_player.clone()]
            .into_iter()
            .filter(|part| !part.is_empty()),
    );
    parts.join(" · ")
}

/// A name for a replay file of the game: its title and when it began.
pub fn file_name(recording: &Recording) -> String {
    let title: String = recording
        .title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let title = if title.is_empty() {
        "game".into()
    } else {
        title
    };
    format!("{title}-{}.{EXTENSION}", recording.started)
}

#[derive(Serialize)]
struct FileOut<'a> {
    format: &'a str,
    version: u32,
    title: &'a str,
    started: u64,
    steps: Vec<StepOut<'a>>,
    log: &'a [ChatEvent],
}

#[derive(Serialize)]
struct StepOut<'a> {
    view: &'a GameView,
    log: usize,
}

#[derive(Deserialize)]
struct FileIn {
    format: String,
    version: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    started: u64,
    steps: Vec<StepIn>,
    #[serde(default)]
    log: Vec<ChatEvent>,
}

#[derive(Deserialize)]
struct StepIn {
    view: GameView,
    #[serde(default)]
    log: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(turn: i64, step: &str, life: i64) -> Arc<GameView> {
        let mut view = GameView {
            turn,
            step: step.into(),
            active_player: "Alice".into(),
            ..GameView::default()
        };
        view.players.push(crate::game::GamePlayer {
            name: "Alice".into(),
            life,
            ..Default::default()
        });
        Arc::new(view)
    }

    fn line(message: &str) -> ChatEvent {
        ChatEvent {
            room: uuid::Uuid::nil(),
            message_id: 1,
            kind: "GAME".into(),
            sender: String::new(),
            message: message.into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        }
    }

    #[test]
    fn steps_keep_their_last_view_and_files_come_back() -> Result<()> {
        let mut recording = Recording::new("Rust vs Computer 1");
        recording.record_view(&view(1, "UPKEEP", 20));
        recording.record_log(&line("Alice draws a card"));
        recording.record_view(&view(1, "PRECOMBAT_MAIN", 20));
        recording.record_view(&view(1, "PRECOMBAT_MAIN", 18));
        recording.record_log(&line("Bolt deals 2 damage"));
        assert_eq!(recording.steps.len(), 2, "one step for the main phase");
        assert_eq!(recording.steps[1].view.players[0].life, 18, "its last view");
        assert_eq!((recording.steps[0].log, recording.steps[1].log), (1, 2));
        assert_eq!(
            step_label(&recording.steps[1].view),
            "Turn 1 · Precombat main · Alice"
        );
        assert_eq!(
            step_label(&view(2, "", 20)),
            "Turn 2 · Alice",
            "no step yet"
        );
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(file_name(&recording));
        assert!(path.to_string_lossy().contains("Rust-vs-Computer-1-"));
        recording.save(&path)?;
        let opened = Recording::open(&path)?;
        assert_eq!(opened.title, "Rust vs Computer 1");
        assert_eq!(opened.steps.len(), 2);
        assert_eq!(opened.steps[1].view.players[0].life, 18);
        assert_eq!(opened.log[1].message, "Bolt deals 2 damage");
        std::fs::write(directory.path().join("not.xreplay"), b"plain text")?;
        assert!(Recording::open(&directory.path().join("not.xreplay")).is_err());
        Ok(())
    }

    #[test]
    fn long_games_keep_their_start_and_end() {
        let mut recording = Recording::new("long");
        for turn in 1..=(MAX_STEPS as i64 + 50) {
            recording.record_view(&view(turn, "UPKEEP", 20));
        }
        assert_eq!(recording.steps.len(), MAX_STEPS);
        assert_eq!(recording.steps[0].view.turn, 1);
        assert_eq!(
            recording.steps.last().map(|step| step.view.turn),
            Some(MAX_STEPS as i64 + 50)
        );
    }
}
