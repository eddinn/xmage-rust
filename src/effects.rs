//! How much the table moves, set under Preferences → Main, as XMage Nexus offers effects
//! on or off, reduced motion and a speed: every animation asks here. **Full** moves cards and
//! plays every effect; **Fades only** keeps fades (cards appear and go, banners, announcements
//! and floating numbers come and go in place) but nothing glides, slides, turns, lifts, rises
//! or bursts; **Off** draws every change at once and leaves out what is only an effect.
//! **Follow the system**, the default, is Full, or Fades only when the operating system is set
//! to reduce motion. The speed scales every duration, from half speed to one and a half times.
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effects {
    /// Full, or Fades only while the system asks for reduced motion.
    #[default]
    System,
    Full,
    FadesOnly,
    Off,
}

impl Effects {
    pub const ALL: [Self; 4] = [Self::System, Self::Full, Self::FadesOnly, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Follow the system",
            Self::Full => "Full",
            Self::FadesOnly => "Fades only",
            Self::Off => "Off",
        }
    }

    /// The level animations follow: for Follow the system, the system's choice as last read.
    pub fn resolved(self) -> Self {
        match self {
            Self::System if SYSTEM_REDUCES.load(Ordering::Relaxed) => Self::FadesOnly,
            Self::System => Self::Full,
            level => level,
        }
    }
}

/// The level in force: 0 Full, 1 Fades only, 2 Off.
static LEVEL: AtomicU8 = AtomicU8::new(0);
/// Whether Follow the system is chosen.
static FOLLOWS_SYSTEM: AtomicBool = AtomicBool::new(false);
/// Whether the system asked for reduced motion when last read.
static SYSTEM_REDUCES: AtomicBool = AtomicBool::new(false);
/// The speed in percent, 50 to 150.
static SPEED: AtomicU16 = AtomicU16::new(100);

/// Held while the chosen level and the level in force change together, so a late reading of
/// the system can't overwrite a level just chosen.
static CHOOSING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sets the level and speed (in percent) every animation follows from now on.
pub fn set(level: Effects, speed: u16) {
    let _choosing = CHOOSING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    FOLLOWS_SYSTEM.store(level == Effects::System, Ordering::Relaxed);
    if level == Effects::System {
        SYSTEM_REDUCES.store(system_reduces_motion(), Ordering::Relaxed);
    }
    store_level(level);
    SPEED.store(speed.clamp(50, 150), Ordering::Relaxed);
}

fn store_level(level: Effects) {
    let code = match level.resolved() {
        Effects::FadesOnly => 1,
        Effects::Off => 2,
        Effects::Full | Effects::System => 0,
    };
    LEVEL.store(code, Ordering::Relaxed);
}

/// Reads the system's motion setting again, so a change made there while the client runs is
/// followed and Preferences tells it truly. The reading runs on a thread of its own: on Linux
/// and macOS it asks a program, which mustn't hold up a frame.
pub fn follow_system() {
    let _ = std::thread::Builder::new()
        .name("reduced-motion".into())
        .spawn(|| {
            let reduces = system_reduces_motion();
            let _choosing = CHOOSING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            SYSTEM_REDUCES.store(reduces, Ordering::Relaxed);
            if FOLLOWS_SYSTEM.load(Ordering::Relaxed) {
                store_level(Effects::System);
            }
        });
}

pub fn level() -> Effects {
    match LEVEL.load(Ordering::Relaxed) {
        1 => Effects::FadesOnly,
        2 => Effects::Off,
        _ => Effects::Full,
    }
}

/// Whether the operating system is set to reduce motion: on Windows "Show animations in
/// Windows" turned off; on macOS Reduce motion under Accessibility → Display; on Linux GNOME's
/// animations turned off or KDE's animation speed set to instant. False when it can't be read,
/// and in tests, which then animate alike on every machine (the level is global: CI's Windows
/// and macOS machines ask for reduced motion, which stopped the glides other tests check).
fn system_reduces_motion() -> bool {
    if cfg!(test) {
        return false;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut animations: i32 = 1;
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer, which points at a
        // live i32 for the whole call.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut animations).cast(),
                0,
            )
        };
        read != 0 && animations == 0
    }
    #[cfg(target_os = "macos")]
    {
        command_says(
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
            "1",
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        kde_instant_animations()
            || command_says(
                "gsettings",
                &["get", "org.gnome.desktop.interface", "enable-animations"],
                "false",
            )
    }
}

/// Whether a command's output, trimmed, is `answer`; false when it can't run.
#[cfg(unix)]
fn command_says(program: &str, arguments: &[&str], answer: &str) -> bool {
    std::process::Command::new(program)
        .args(arguments)
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == answer
        })
}

/// Whether KDE's animation speed is set to instant: `AnimationDurationFactor=0` in the `[KDE]`
/// group of kdeglobals.
#[cfg(all(unix, not(target_os = "macos")))]
fn kde_instant_animations() -> bool {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".config"))
        });
    folder
        .and_then(|folder| std::fs::read_to_string(folder.join("kdeglobals")).ok())
        .is_some_and(|text| kde_factor_is_zero(&text))
}

/// Whether kdeglobals text sets the animation duration factor to zero.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn kde_factor_is_zero(text: &str) -> bool {
    let mut in_kde = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_kde = line == "[KDE]";
        } else if in_kde && let Some(value) = line.strip_prefix("AnimationDurationFactor=") {
            return value
                .trim()
                .parse::<f64>()
                .is_ok_and(|factor| factor == 0.0);
        }
    }
    false
}

/// Whether things glide, slide, rise and flash.
pub fn moves() -> bool {
    level() == Effects::Full
}

/// Whether things fade in and out, and effects show at all.
pub fn fades() -> bool {
    level() != Effects::Off
}

/// A duration at the chosen speed: shorter when faster.
pub fn seconds(base: f64) -> f64 {
    at_speed(base, SPEED.load(Ordering::Relaxed))
}

/// A duration at a speed in percent, kept between half speed and one and a half times.
fn at_speed(base: f64, speed: u16) -> f64 {
    base * 100.0 / f64::from(speed.clamp(50, 150))
}

/// [`seconds`] for the `f32` durations.
pub fn seconds_f32(base: f32) -> f32 {
    seconds(f64::from(base)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    // The level and speed are global, read by every animation; the tests leave them at Full
    // and 100 %, as other tests run alongside.
    #[test]
    fn the_speed_scales_durations_within_bounds() {
        assert!((at_speed(1.5, 150) - 1.0).abs() < 1e-9);
        assert!((at_speed(1.0, 50) - 2.0).abs() < 1e-9);
        assert!(
            (at_speed(1.0, 400) - at_speed(1.0, 150)).abs() < 1e-9,
            "at most 150 %"
        );
        assert!((at_speed(1.0, 10) - 2.0).abs() < 1e-9, "at least 50 %");
        assert_eq!(
            Effects::ALL.map(Effects::label),
            ["Follow the system", "Full", "Fades only", "Off"]
        );
        assert_eq!(Effects::Off.resolved(), Effects::Off);
        assert!(matches!(
            Effects::System.resolved(),
            Effects::Full | Effects::FadesOnly
        ));
    }

    #[test]
    fn kde_instant_animations_are_read_from_its_group() {
        assert!(kde_factor_is_zero(
            "[General]\nfoo=1\n\n[KDE]\nAnimationDurationFactor=0\n"
        ));
        assert!(!kde_factor_is_zero("[KDE]\nAnimationDurationFactor=0.5\n"));
        assert!(!kde_factor_is_zero(
            "[Other]\nAnimationDurationFactor=0\n[KDE]\nSingleClick=false\n"
        ));
        assert!(!kde_factor_is_zero(""));
    }
}
