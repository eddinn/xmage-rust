//! Match music, as the stock client's `MusicPlayer`: while a game is on screen, a random MP3
//! or WAV from the chosen folder, then another, until the game is left. Off unless turned on,
//! as the client's sounds are.
//!
//! The system plays the files, as it does the sounds: Windows' MCI, `afplay` on macOS, and on
//! Linux PipeWire's `pw-play` or PulseAudio's `paplay` (both read MP3 with libsndfile 1.1 and
//! later), `ffplay` or `mpg123` for an MP3 they can't read, and ALSA's `aplay` for a WAV.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// The tracks in a music folder: its own MP3 and WAV files, not those of folders inside it,
/// as stock lists them.
pub fn tracks(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut tracks: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        extension.eq_ignore_ascii_case("mp3")
                            || extension.eq_ignore_ascii_case("wav")
                    })
        })
        .collect();
    tracks.sort();
    tracks
}

/// What the music thread is asked to do.
enum Order {
    /// Play from this folder, or keep playing from it.
    Play(PathBuf),
    Stop,
}

struct State {
    sender: Option<Sender<Order>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The folder playing from, so the same wish each frame sends nothing.
    playing: Option<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(State {
            sender: None,
            thread: None,
            playing: None,
        })
    })
}

/// Plays from `folder` while it is `Some`, and stops otherwise; called every frame with
/// whether a game is on screen and music is on. Only a change reaches the music thread.
pub fn follow(folder: Option<&Path>) {
    // Tests never play music on the desktop running them.
    if cfg!(test) {
        return;
    }
    let mut state = state().lock().unwrap_or_else(PoisonError::into_inner);
    if state.playing.as_deref() == folder {
        return;
    }
    state.playing = folder.map(Path::to_path_buf);
    if state.sender.is_none() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let Ok(thread) = std::thread::Builder::new()
            .name("music".into())
            .spawn(move || run(receiver))
        else {
            return;
        };
        state.sender = Some(sender);
        state.thread = Some(thread);
    }
    let order = folder.map_or(Order::Stop, |folder| Order::Play(folder.to_path_buf()));
    if let Some(sender) = &state.sender {
        let _ = sender.send(order);
    }
}

/// Stops the music and waits for its player to end, as the client closes, so no track plays
/// on without it. Later wishes to play start the thread again.
pub fn shut_down() {
    let thread = {
        let mut state = state().lock().unwrap_or_else(PoisonError::into_inner);
        state.playing = None;
        // Dropping the sender ends the thread, which stops its track.
        state.sender = None;
        state.thread.take()
    };
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

/// How a track ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// It played.
    Played,
    /// It ended at once without an error, as an empty file does: not played again.
    TooQuick,
    /// Its player failed at once, as one that can't read the file: another player may.
    /// Windows has one player, MCI, whose failures show when the track starts.
    #[cfg_attr(windows, allow(dead_code))]
    Failed,
}

/// The music thread: a random track while asked to play, another when it ends.
fn run(receiver: Receiver<Order>) {
    let mut folder: Option<PathBuf> = None;
    let mut track: Option<Track> = None;
    // Tracks that ended at once, as one the system can't play: skipped until the folder
    // changes, and music stops when none is left.
    let mut failed: Vec<PathBuf> = Vec::new();
    let mut random = crate::deck_generator::Random::from_clock();
    loop {
        let order = match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok(order) => Some(order),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match order {
            Some(Order::Play(chosen)) => {
                if folder.as_ref() != Some(&chosen) {
                    failed.clear();
                }
                folder = Some(chosen);
                // A new wish to play, as on coming back to the game: a new random track, as
                // stock's playBGM starts one.
                if let Some(mut playing) = track.take() {
                    playing.stop();
                }
            }
            Some(Order::Stop) => {
                folder = None;
                if let Some(mut playing) = track.take() {
                    playing.stop();
                }
            }
            None => {}
        }
        let Some(from) = &folder else {
            continue;
        };
        if let Some(playing) = &mut track {
            match playing.ended() {
                None => continue,
                Some(Ending::Played) => track = None,
                Some(Ending::TooQuick) => {
                    failed.push(playing.path.clone());
                    track = None;
                }
                // The next player for the same track, as `pw-play` without MP3 support
                // leaves it to `ffplay` or `mpg123`.
                Some(Ending::Failed) => {
                    let path = playing.path.clone();
                    let next = playing.player + 1;
                    track = Track::start(&path, next);
                    if track.is_none() {
                        failed.push(path);
                    }
                    continue;
                }
            }
        }
        let choices: Vec<PathBuf> = tracks(from)
            .into_iter()
            .filter(|path| !failed.contains(path))
            .collect();
        if choices.is_empty() {
            folder = None;
            continue;
        }
        // Any track, as stock picks one at random each time, repeats allowed.
        let pick = &choices[random.below(choices.len())];
        track = Track::start(pick, 0);
        if track.is_none() {
            failed.push(pick.clone());
        }
    }
    if let Some(mut playing) = track {
        playing.stop();
    }
}

/// A track playing.
struct Track {
    path: PathBuf,
    started: std::time::Instant,
    /// Which of the players to try it is playing with.
    player: usize,
    #[cfg(not(windows))]
    child: std::process::Child,
}

/// A track that ends within this time didn't play.
const TOO_QUICK: Duration = Duration::from_secs(2);

#[cfg(not(windows))]
impl Track {
    /// The track played by the first of the players, from `from` on, that starts.
    fn start(path: &Path, from: usize) -> Option<Self> {
        let mp3 = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mp3"));
        for (player, (program, arguments)) in players(mp3).into_iter().enumerate().skip(from) {
            let mut command = std::process::Command::new(program);
            command
                .args(arguments)
                .arg(path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            end_with_the_client(&mut command);
            if let Ok(child) = command.spawn() {
                return Some(Self {
                    path: path.to_path_buf(),
                    started: std::time::Instant::now(),
                    player,
                    child,
                });
            }
        }
        None
    }

    /// `None` while playing; once ended, how.
    fn ended(&mut self) -> Option<Ending> {
        let quickly = self.started.elapsed() < TOO_QUICK;
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) if quickly && !status.success() => Some(Ending::Failed),
            Ok(Some(_)) if quickly => Some(Ending::TooQuick),
            Ok(Some(_)) => Some(Ending::Played),
            Err(_) => Some(Ending::Failed),
        }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// On Linux, the player is killed when the music thread that started it ends, even when the
/// client is killed or crashes, so no track plays on without it. Elsewhere `shut_down` stops
/// it as the client closes.
#[cfg(not(windows))]
fn end_with_the_client(command: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let client = rustix::process::getpid();
        // SAFETY: between fork and exec the closure makes only the `prctl` and `getppid`
        // system calls, which are async-signal-safe, and allocates nothing.
        unsafe {
            command.pre_exec(move || {
                rustix::process::set_parent_process_death_signal(Some(
                    rustix::process::Signal::KILL,
                ))?;
                // The client may have ended before the call, the player then belonging to
                // another process: end at once.
                if rustix::process::getppid() != Some(client) {
                    return Err(std::io::Error::from(std::io::ErrorKind::Other));
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

/// The players to try for a track, installed ones only, in order.
#[cfg(not(windows))]
fn players(mp3: bool) -> Vec<(PathBuf, &'static [&'static str])> {
    let candidates: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("afplay", &[])]
    } else if mp3 {
        &[
            ("pw-play", &[]),
            ("paplay", &[]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpg123", &["-q"]),
        ]
    } else {
        &[("pw-play", &[]), ("paplay", &[]), ("aplay", &["-q"])]
    };
    let Some(paths) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    candidates
        .iter()
        .filter_map(|(name, arguments)| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(name))
                .find(|path| path.is_file())
                .map(|path| (path, *arguments))
        })
        .collect()
}

#[cfg(windows)]
impl Track {
    /// The track played by Windows' MCI, the one player there.
    fn start(path: &Path, from: usize) -> Option<Self> {
        if from > 0 {
            return None;
        }
        mci(&format!(
            "open \"{}\" type mpegvideo alias xmage_music",
            path.display()
        ))?;
        if mci("play xmage_music").is_none() {
            mci("close xmage_music");
            return None;
        }
        Some(Self {
            path: path.to_path_buf(),
            started: std::time::Instant::now(),
            player: 0,
        })
    }

    fn ended(&mut self) -> Option<Ending> {
        match mci("status xmage_music mode").as_deref() {
            Some("playing") => None,
            _ => {
                mci("close xmage_music");
                Some(if self.started.elapsed() < TOO_QUICK {
                    Ending::TooQuick
                } else {
                    Ending::Played
                })
            }
        }
    }

    fn stop(&mut self) {
        mci("stop xmage_music");
        mci("close xmage_music");
    }
}

/// Sends an MCI command; its answer, or `None` when it failed.
#[cfg(windows)]
fn mci(command: &str) -> Option<String> {
    use windows_sys::Win32::Media::Multimedia::mciSendStringW;
    let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
    let mut answer = [0u16; 128];
    // SAFETY: the command is a NUL-terminated wide string and the answer buffer holds the
    // length given; both live through the call.
    let error = unsafe {
        mciSendStringW(
            wide.as_ptr(),
            answer.as_mut_ptr(),
            answer.len() as u32,
            std::ptr::null_mut(),
        )
    };
    if error != 0 {
        return None;
    }
    let end = answer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(answer.len());
    Some(String::from_utf16_lossy(&answer[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_plays_its_own_mp3_and_wav_files() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["b.MP3", "a.wav", "notes.txt", "c.ogg"] {
            std::fs::write(folder.path().join(name), b"").unwrap();
        }
        std::fs::create_dir(folder.path().join("inner")).unwrap();
        std::fs::write(folder.path().join("inner").join("d.mp3"), b"").unwrap();
        let names: Vec<String> = tracks(folder.path())
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.wav", "b.MP3"]);
        assert!(tracks(&folder.path().join("missing")).is_empty());
    }
}
