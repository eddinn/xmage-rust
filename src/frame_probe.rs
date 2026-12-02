//! Slow frames under tracing (`XMAGE_RUST_TRACE=1`): how long each part of a frame took, and
//! the gap since the previous frame, printed when a frame runs long.

use std::sync::Mutex;
use std::time::Instant;

struct Frame {
    started: Instant,
    marks: Vec<(&'static str, Instant)>,
    previous_end: Option<Instant>,
}

static FRAME: Mutex<Option<Frame>> = Mutex::new(None);

pub fn start() {
    if !crate::wire::trace() {
        return;
    }
    if let Ok(mut frame) = FRAME.lock() {
        let previous_end = frame
            .as_ref()
            .and_then(|frame| frame.marks.last().map(|m| m.1));
        *frame = Some(Frame {
            started: Instant::now(),
            marks: Vec::new(),
            previous_end,
        });
    }
}

pub fn mark(name: &'static str) {
    if !crate::wire::trace() {
        return;
    }
    if let Ok(mut frame) = FRAME.lock()
        && let Some(frame) = frame.as_mut()
    {
        frame.marks.push((name, Instant::now()));
    }
}

/// `whole` is eframe's time for the previous frame, painting included.
pub fn end(animating: bool, whole: Option<f32>) {
    if !crate::wire::trace() {
        return;
    }
    mark("end");
    let Ok(guard) = FRAME.lock() else {
        return;
    };
    let Some(frame) = guard.as_ref() else {
        return;
    };
    let total = frame.marks.last().map_or(0.0, |m| ms(frame.started, m.1));
    let gap = frame.previous_end.map_or(0.0, |end| ms(end, frame.started));
    let whole = whole.map_or(0.0, |seconds| f64::from(seconds) * 1000.0);
    if total < 12.0 && whole < 25.0 && !(animating && gap > 40.0 && gap < 500.0) {
        return;
    }
    let mut at = frame.started;
    let parts: Vec<String> = frame
        .marks
        .iter()
        .map(|(name, when)| {
            let part = format!("{name} {:.1}", ms(at, *when));
            at = *when;
            part
        })
        .collect();
    eprintln!(
        "[frame] {total:.1} ms (gap before {gap:.1}, previous whole {whole:.1}{}): {}",
        if animating { ", animating" } else { "" },
        parts.join(", ")
    );
}

fn ms(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}
