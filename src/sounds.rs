//! Sounds, off unless turned on. The client plays the stock client's own WAV files from its
//! `sounds` folder (`mage-client/sounds` in an XMage installation), for the events the stock
//! `AudioManager` plays them for, in the same four groups its Preferences dialog switches.
//!
//! The system plays the files, so the build needs no audio libraries: `PlaySound` on Windows,
//! `afplay` on macOS, and PipeWire's `pw-play`, PulseAudio's `paplay` or ALSA's `aplay` on
//! Linux, whichever is installed.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The setting key of [`SoundSettings`].
pub const SETTING: &str = "sounds";

/// The sound settings saved on this device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub enabled: bool,
    /// The stock client's `sounds` folder.
    pub folder: Option<PathBuf>,
    pub game: bool,
    pub skip: bool,
    pub draft: bool,
    pub other: bool,
    /// Music while a game is on screen, as stock's "Play music during match".
    pub music: bool,
    /// The folder the music comes from; none for the `music` folder in the data folder.
    pub music_folder: Option<PathBuf>,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            folder: None,
            game: true,
            skip: true,
            draft: true,
            other: true,
            music: false,
            music_folder: None,
        }
    }
}

impl SoundSettings {
    /// The folder match music comes from: the one chosen, else `music` in the data folder, as
    /// stock's is `music` beside the client.
    pub fn music_folder(&self) -> Option<PathBuf> {
        self.music_folder
            .clone()
            .or_else(|| crate::locations::home().map(|home| home.join("music")))
    }

    /// Whether the folder holds the stock sounds, judged by one every version has.
    pub fn folder_ready(&self) -> bool {
        self.folder
            .as_deref()
            .is_some_and(|folder| folder.join(Sound::FeedbackNeeded.file()).is_file())
    }
}

/// The stock client's sound groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Game,
    Skip,
    Draft,
    Other,
}

/// The events the stock client plays a sound for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sound {
    FeedbackNeeded,
    GameStarted,
    TapPermanent,
    AddPermanent,
    AddArtifact,
    Summon,
    CreatureDied,
    Attack,
    Block,
    SkipButton,
    SkipCancelled,
    PlayerWon,
    PlayerLost,
    PlayerJoined,
    PlayerLeft,
    GameCanStart,
    TournamentStarted,
    PlayerWhispered,
    PlayerSubmittedDeck,
    PlayerQuitTournament,
    DraftSelect,
    Countdown,
    /// A spell or ability went on the stack (the stock `OnStackNew.wav`, which its client
    /// keeps without playing).
    StackNew,
    /// You drew a card (the stock `OnDraw.wav`, likewise kept unplayed).
    Draw,
    /// The card viewer turned a page (stock's `playNextPage` and `playPrevPage` both play
    /// `OnPrevPage.wav`).
    PageTurn,
    /// The card viewer opened another set (stock's `playAnotherTab`, `OnNextPage.wav`).
    AnotherTab,
}

impl Sound {
    /// The sound a chat message asks for (`ChatMessage.SoundToPlay`).
    pub fn of_chat(name: &str) -> Option<Self> {
        match name {
            "PlayerLeft" => Some(Self::PlayerLeft),
            "PlayerQuitTournament" => Some(Self::PlayerQuitTournament),
            "PlayerSubmittedDeck" => Some(Self::PlayerSubmittedDeck),
            "PlayerWhispered" => Some(Self::PlayerWhispered),
            _ => None,
        }
    }

    /// The stock waiting room's sound when its count of human players changes: every seat
    /// taken, someone joined, or someone left.
    pub fn of_seats(before: usize, after: usize, seats: usize) -> Option<Self> {
        if before == 0 || before == after {
            None
        } else if after == seats {
            Some(Self::GameCanStart)
        } else if after > before {
            Some(Self::PlayerJoined)
        } else {
            Some(Self::PlayerLeft)
        }
    }

    /// The stock tray message beside a waiting room's sound.
    pub fn seat_message(self) -> Option<&'static str> {
        match self {
            Self::GameCanStart => Some("The game can start."),
            Self::PlayerJoined => Some("New player joined your game."),
            Self::PlayerLeft => Some("A player left your game."),
            _ => None,
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Self::FeedbackNeeded => "FeedbackNeeded.wav",
            Self::GameStarted => "OnGameStart.wav",
            Self::TapPermanent => "OnTapPermanent.wav",
            Self::AddPermanent => "OnAddPermanent.wav",
            Self::AddArtifact => "OnAddArtifact.wav",
            Self::Summon => "OnSummon.wav",
            Self::CreatureDied => "OnSummon-.wav",
            Self::Attack => "OnAttack.wav",
            Self::Block => "OnBlock.wav",
            Self::SkipButton => "OnSkipButton.wav",
            Self::SkipCancelled => "OnSkipButtonCancel.wav",
            Self::PlayerWon => "OnPlayerWon.wav",
            Self::PlayerLost => "OnPlayerLost.wav",
            Self::PlayerJoined => "OnPlayerJoined.wav",
            Self::PlayerLeft => "OnPlayerLeft.wav",
            Self::GameCanStart => "GameCanStart.wav",
            Self::TournamentStarted => "OnTournamentStart.wav",
            Self::PlayerWhispered => "OnPlayerWhispered.wav",
            Self::PlayerSubmittedDeck => "OnPlayerSubmittedDeck.wav",
            Self::PlayerQuitTournament => "OnPlayerQuitTournament.wav",
            Self::DraftSelect => "OnDraftSelect.wav",
            Self::Countdown => "OnCountdown1.wav",
            Self::StackNew => "OnStackNew.wav",
            Self::Draw => "OnDraw.wav",
            Self::PageTurn => "OnPrevPage.wav",
            Self::AnotherTab => "OnNextPage.wav",
        }
    }

    /// The group the stock `AudioManager` puts the sound in.
    pub fn group(self) -> Group {
        match self {
            Self::SkipButton | Self::SkipCancelled => Group::Skip,
            Self::DraftSelect | Self::Countdown => Group::Draft,
            Self::GameStarted
            | Self::PlayerJoined
            | Self::PlayerLeft
            | Self::GameCanStart
            | Self::TournamentStarted
            | Self::PlayerWhispered
            | Self::PlayerSubmittedDeck
            | Self::PlayerQuitTournament
            | Self::PageTurn
            | Self::AnotherTab => Group::Other,
            _ => Group::Game,
        }
    }
}

struct Player {
    settings: SoundSettings,
    last: Vec<(Sound, Instant)>,
}

fn player() -> &'static Mutex<Player> {
    static PLAYER: OnceLock<Mutex<Player>> = OnceLock::new();
    PLAYER.get_or_init(|| {
        Mutex::new(Player {
            settings: SoundSettings::default(),
            last: Vec::new(),
        })
    })
}

/// Uses these settings from now on.
pub fn configure(settings: &SoundSettings) {
    player()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .settings = settings.clone();
}

/// Plays a sound if sounds are on, its group is on and the folder has it. The same sound
/// doesn't repeat within a moment, as when several permanents tap at once.
pub fn play(sound: Sound) {
    let path = {
        let mut player = player().lock().unwrap_or_else(PoisonError::into_inner);
        let settings = &player.settings;
        let group_on = match sound.group() {
            Group::Game => settings.game,
            Group::Skip => settings.skip,
            Group::Draft => settings.draft,
            Group::Other => settings.other,
        };
        let Some(folder) = settings
            .folder
            .clone()
            .filter(|_| settings.enabled && group_on)
        else {
            return;
        };
        let now = Instant::now();
        player
            .last
            .retain(|(_, at)| now.duration_since(*at) < Duration::from_millis(250));
        if player.last.iter().any(|(played, _)| *played == sound) {
            return;
        }
        player.last.push((sound, now));
        folder.join(sound.file())
    };
    // The file is read and played on a thread of its own: on Windows `PlaySound` loads the
    // file and stops the sound before it, which the window should never wait for.
    if let Some(queue) = queue() {
        let _ = queue.send(path);
    }
}

/// The sound thread's queue, started on the first sound; without a thread there is no sound.
fn queue() -> Option<&'static std::sync::mpsc::Sender<PathBuf>> {
    static QUEUE: OnceLock<Option<std::sync::mpsc::Sender<PathBuf>>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::channel::<PathBuf>();
            std::thread::Builder::new()
                .name("sounds".into())
                .spawn(move || {
                    for path in receiver {
                        if path.is_file() {
                            play_file(&path);
                        }
                    }
                })
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

/// Plays a sound whatever the settings say, to try a folder.
pub fn try_folder(folder: &Path) -> bool {
    let path = folder.join(Sound::FeedbackNeeded.file());
    path.is_file() && play_file(&path)
}

#[cfg(windows)]
fn play_file(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path is a NUL-terminated wide string that lives through the call; with
    // SND_ASYNC, PlaySound copies what it needs before returning.
    unsafe {
        PlaySoundW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        ) != 0
    }
}

#[cfg(not(windows))]
fn play_file(path: &Path) -> bool {
    // Tests never play sounds on the desktop running them.
    if cfg!(test) {
        return false;
    }
    let Some(program) = system_player() else {
        return false;
    };
    let child = std::process::Command::new(program)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            // Waiting reaps the player when it ends, so finished sounds leave no processes.
            let _ = std::thread::Builder::new()
                .name("sound".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            true
        }
        Err(_) => false,
    }
}

/// The first sound player installed: `afplay` on macOS; on Linux PipeWire's, PulseAudio's or
/// ALSA's.
#[cfg(not(windows))]
fn system_player() -> Option<&'static Path> {
    static PROGRAM: OnceLock<Option<PathBuf>> = OnceLock::new();
    PROGRAM
        .get_or_init(|| {
            let candidates: &[&str] = if cfg!(target_os = "macos") {
                &["afplay"]
            } else {
                &["pw-play", "paplay", "aplay"]
            };
            let paths = std::env::var_os("PATH")?;
            candidates.iter().find_map(|name| {
                std::env::split_paths(&paths)
                    .map(|dir| dir.join(name))
                    .find(|path| path.is_file())
            })
        })
        .as_deref()
}

/// Whether this system can play the stock sounds.
#[cfg(windows)]
pub fn available() -> bool {
    true
}

/// Whether this system can play the stock sounds.
#[cfg(not(windows))]
pub fn available() -> bool {
    system_player().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_follow_the_stock_files_and_groups() {
        assert_eq!(Sound::CreatureDied.file(), "OnSummon-.wav");
        assert_eq!(Sound::SkipCancelled.group(), Group::Skip);
        assert_eq!(Sound::Countdown.group(), Group::Draft);
        assert_eq!(Sound::StackNew.file(), "OnStackNew.wav");
        assert_eq!(Sound::Draw.group(), Group::Game);
        assert_eq!(Sound::PageTurn.file(), "OnPrevPage.wav");
        assert_eq!(Sound::AnotherTab.group(), Group::Other);
        assert_eq!(Sound::PlayerJoined.group(), Group::Other);
        assert_eq!(Sound::TapPermanent.group(), Group::Game);
        let settings = SoundSettings::default();
        assert!(!settings.enabled, "sounds start off");
        assert!(!settings.folder_ready());
    }

    #[test]
    fn a_folder_counts_once_it_holds_the_stock_sounds() {
        let folder = tempfile::tempdir().unwrap();
        let mut settings = SoundSettings {
            folder: Some(folder.path().to_path_buf()),
            ..SoundSettings::default()
        };
        assert!(!settings.folder_ready());
        std::fs::write(folder.path().join("FeedbackNeeded.wav"), b"RIFF").unwrap();
        assert!(settings.folder_ready());
        settings.folder = None;
        assert!(!settings.folder_ready());
    }
}
