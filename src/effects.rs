//! How much the table moves, set under Preferences → Appearance, as XMage Nexus offers effects
//! on or off, reduced motion and a speed: every animation asks here. **Full** moves cards and
//! plays every effect; **Fades only** keeps fades (cards appear and go, banners, announcements
//! and floating numbers come and go in place) but nothing glides, slides, turns, lifts, rises or
//! bursts; **Off** draws every change at once and leaves out what is only an effect. The speed scales every duration,
//! from half speed to one and a half times.
use std::sync::atomic::{AtomicU8, AtomicU16, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effects {
    #[default]
    Full,
    FadesOnly,
    Off,
}

impl Effects {
    pub const ALL: [Self; 3] = [Self::Full, Self::FadesOnly, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::FadesOnly => "Fades only",
            Self::Off => "Off",
        }
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(0);
/// The speed in percent, 50 to 150.
static SPEED: AtomicU16 = AtomicU16::new(100);

/// Sets the level and speed (in percent) every animation follows from now on.
pub fn set(level: Effects, speed: u16) {
    LEVEL.store(level as u8, Ordering::Relaxed);
    SPEED.store(speed.clamp(50, 150), Ordering::Relaxed);
}

pub fn level() -> Effects {
    match LEVEL.load(Ordering::Relaxed) {
        1 => Effects::FadesOnly,
        2 => Effects::Off,
        _ => Effects::Full,
    }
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
            ["Full", "Fades only", "Off"]
        );
    }
}
