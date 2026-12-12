//! The files the stock client saves by itself, in the logs folder: each game's log as HTML
//! when the game ends, and each Limited deck as it is submitted. Named and written as stock
//! writes them. Stock's third, a JSON log of every game event for its developers, is not
//! offered (the owner, 2026-12-12: only what serves players).
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// The setting key of [`AutoSaves`].
pub const SETTING: &str = "auto-saves";

/// Which files are saved by themselves, as stock's three boxes in Preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSaves {
    /// Each game's log, as HTML, when the game ends (stock's "Save game logs").
    pub game_logs: bool,
    /// Each Limited deck when it is submitted (stock's "Save limited decks on submit").
    pub limited_decks: bool,
}

impl Default for AutoSaves {
    fn default() -> Self {
        // Limited decks on, as stock's box; game logs off, unlike stock's, as a folder of
        // a page a game serves few players (the owner, 2026-12-12). Turned on, they are
        // stock's.
        Self {
            game_logs: false,
            limited_decks: true,
        }
    }
}

struct State {
    saves: AutoSaves,
}

static STATE: Mutex<State> = Mutex::new(State {
    saves: AutoSaves {
        game_logs: false,
        limited_decks: false,
    },
});

/// Uses these settings from now on.
pub fn configure(saves: AutoSaves) {
    STATE.lock().unwrap_or_else(PoisonError::into_inner).saves = saves;
}

/// The logs folder when `wanted` says this kind of file is saved.
fn folder_for(wanted: impl Fn(&AutoSaves) -> bool) -> Option<PathBuf> {
    // Tests never write into the player's folders.
    if cfg!(test) {
        return None;
    }
    let on = wanted(&STATE.lock().unwrap_or_else(PoisonError::into_inner).saves);
    on.then(|| crate::locations::remembered(crate::locations::Place::Logs))
        .flatten()
}

/// A moment as stock stamps its file names, `yyyyMMdd_HHmmss` in local time.
fn stamp(millis: i64) -> String {
    crate::clock::file_stamp(millis).unwrap_or_else(|| millis.to_string())
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// A game log line: its time and turn as stock stamps it, the server's HTML, and the colour
/// XMage asks for its words (`MessageColor`, such as "ORANGE"), if any.
#[derive(Clone, Debug)]
pub struct LogLine {
    pub time: Option<String>,
    pub turn: Option<String>,
    pub html: String,
    pub colour: Option<String>,
}

/// A line's time and turn as stock's chat stamps it: "14:05, T3: ", as `ChatPanelBasic`
/// writes the time and `getTurnInfoPart` the turn.
pub fn line_stamp(time: Option<&str>, turn: Option<&str>) -> String {
    match (time, turn) {
        (Some(time), Some(turn)) => format!("{time}, {turn}: "),
        (Some(time), None) => format!("{time}: "),
        (None, Some(turn)) => format!("{turn}: "),
        (None, None) => String::new(),
    }
}

/// The words' colour as stock's chat gives it: orange or yellow when XMage asks, else white
/// (`ChatPanelBasic.receiveMessage`).
fn words_colour(colour: Option<&str>) -> &'static str {
    match colour {
        Some(colour) if colour.eq_ignore_ascii_case("ORANGE") => "Orange",
        Some(colour) if colour.eq_ignore_ascii_case("YELLOW") => "Yellow",
        _ => "White",
    }
}

/// The game log as stock's file holds it: the log pane's HTML on a black page, each line
/// after a line break and its yellow time stamp.
pub fn log_html(lines: &[LogLine]) -> String {
    let mut html =
        String::from("<html>\n  <head>\n\n  </head>\n  <body style=\"background-color:black\">\n");
    for line in lines {
        let stamp = line_stamp(line.time.as_deref(), line.turn.as_deref());
        html.push_str(&format!(
            "<br><font color=\"#CCCC33\">{}</font><font color=\"{}\">{}</font>\n",
            escape(&stamp),
            words_colour(line.colour.as_deref()),
            line.html
        ));
    }
    html.push_str("  </body>\n</html>\n");
    html
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The log file's name, as stock's: the game's start, the match's game type and how many
/// games the match has had.
pub fn log_file_name(start_millis: i64, game_type: &str, games: usize) -> String {
    format!(
        "{}_{}_{games}.html",
        stamp(start_millis),
        file_safe(game_type)
    )
}

/// A name part with what file systems refuse turned into `_`.
fn file_safe(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() || r#"<>:"/\|?*"#.contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect()
}

/// Saves a finished game's log when game logs are saved; the file written, or why not.
pub fn save_game_log(
    lines: &[LogLine],
    start_millis: i64,
    game_type: &str,
    games: usize,
) -> Option<Result<PathBuf, String>> {
    let folder = folder_for(|saves| saves.game_logs)?;
    let path = folder.join(log_file_name(start_millis, game_type, games));
    let written = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&path, log_html(lines)))
        .map(|()| path)
        .map_err(|error| format!("Error while writing game log to file\n\n{error}"));
    Some(written)
}

/// Saves a submitted Limited deck when decks are saved, as stock's `<now>_limited.dck`
/// without the editor's layout lines.
pub fn save_limited_deck(deck: &crate::deck::Deck) -> Option<Result<PathBuf, String>> {
    let folder = folder_for(|saves| saves.limited_decks)?;
    Some(write_limited_deck(&folder, deck, now_millis()))
}

fn write_limited_deck(
    folder: &Path,
    deck: &crate::deck::Deck,
    now: i64,
) -> Result<PathBuf, String> {
    let mut deck = deck.clone();
    for zone in [crate::deck::Zone::Main, crate::deck::Zone::Sideboard] {
        deck.section_mut(zone).set_layout(None);
    }
    let path = folder.join(format!("{}_limited.dck", stamp(now)));
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&path, deck.dck_text()))
        .map(|()| path)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_log_is_written_as_stocks_page() {
        let html = log_html(&[
            LogLine {
                time: Some("14:05".into()),
                turn: Some("T3".into()),
                html: "<font color='#B0C4DE'>Bear</font> attacks".into(),
                colour: None,
            },
            LogLine {
                time: None,
                turn: None,
                html: "Game started".into(),
                colour: Some("ORANGE".into()),
            },
        ]);
        assert!(html.contains("<body style=\"background-color:black\">"));
        assert!(html.contains(
            "<br><font color=\"#CCCC33\">14:05, T3: </font><font color=\"White\">\
             <font color='#B0C4DE'>Bear</font> attacks</font>"
        ));
        assert!(
            html.contains("<br><font color=\"#CCCC33\"></font><font color=\"Orange\">Game started")
        );
        let name = log_file_name(0, "Two Player Duel", 2);
        assert!(name.ends_with("_Two Player Duel_2.html"), "{name}");
        assert_eq!(
            name.len(),
            "yyyyMMdd_HHmmss".len() + "_Two Player Duel_2.html".len()
        );
        assert_eq!(file_safe("a/b:c"), "a_b_c");
    }

    #[test]
    fn a_submitted_deck_is_saved_without_its_layout() {
        let folder = tempfile::tempdir().unwrap();
        let deck = crate::deck::Deck::parse(
            "NAME:Draft\n2 [M21:1] Bear\nSB: 1 [M21:2] Wolf\nLAYOUT MAIN:(1,1)(NONE,false,50)|([M21:1])\n",
            "Draft",
        )
        .unwrap();
        let path = write_limited_deck(folder.path(), &deck, 0).unwrap();
        assert!(path.to_string_lossy().ends_with("_limited.dck"));
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            text.contains("2 [M21:1] Bear") && text.contains("SB: 1 [M21:2] Wolf"),
            "{text}"
        );
        assert!(!text.contains("LAYOUT"), "{text}");
    }
}
