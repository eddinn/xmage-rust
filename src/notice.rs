//! The notice strip: the one line where a screen says what just happened, such as "Deck
//! saved locally." or why something failed. Every screen keeps the strip's space whether or
//! not it holds a notice, so nothing under it moves when one comes or goes. Information goes
//! by itself after ten seconds; an error stays until it is closed with its × (the owner's
//! choice, 2026-12-08).
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::{self, Color32, RichText};

/// How long information shows, in seconds, the last of them fading it out.
pub const SHOWN_FOR: f64 = 10.0;
const FADE: f64 = 1.0;

/// A notice as a screen keeps it, numbered each time it is given, so the same words given
/// again start their ten seconds afresh rather than go with the first ones.
#[derive(Clone, Debug)]
pub struct Held<T> {
    value: Option<T>,
    given: u64,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self {
            value: None,
            given: 0,
        }
    }
}

impl<T> Held<T> {
    /// Gives a notice, new even when its words are the last one's.
    pub fn set(&mut self, value: T) {
        static GIVEN: AtomicU64 = AtomicU64::new(1);
        self.value = Some(value);
        self.given = GIVEN.fetch_add(1, Ordering::Relaxed);
    }

    /// Gives a notice when there is one, else clears it.
    pub fn put(&mut self, value: Option<T>) {
        match value {
            Some(value) => self.set(value),
            None => self.clear(),
        }
    }

    pub fn clear(&mut self) {
        self.value = None;
    }

    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }

    /// Which time the notice was given, for the strip to tell it from an earlier one.
    pub fn given(&self) -> u64 {
        self.given
    }

    /// The notice, leaving none.
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

impl Held<(String, bool)> {
    /// The notice to show, an error in `error_colour` and information in `colour`.
    pub fn shown(&self, error_colour: Color32, colour: Color32) -> Option<Shown<'_>> {
        self.get().map(|(text, error)| {
            Shown::new(text, if *error { error_colour } else { colour }, *error).given(self.given)
        })
    }
}

/// A notice to show: its words, their colour, whether it is an error, which stays, and which
/// time it was given.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub text: &'a str,
    pub colour: Color32,
    pub error: bool,
    pub given: u64,
}

impl<'a> Shown<'a> {
    pub fn new(text: &'a str, colour: Color32, error: bool) -> Self {
        Self {
            text,
            colour,
            error,
            given: 0,
        }
    }

    /// The notice as given that time: given again, its time starts afresh.
    pub fn given(self, given: u64) -> Self {
        Self { given, ..self }
    }
}

/// What became of the strip this frame.
pub struct Strip {
    /// The notice is over: information shown its ten seconds, or an error closed. The caller
    /// clears it.
    pub over: bool,
    /// The notice's words, for more on hover.
    pub label: Option<egui::Response>,
}

/// The height of the strip: one line, tall enough for the close button.
pub fn height(ui: &egui::Ui) -> f32 {
    ui.spacing()
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Body))
}

/// Shows `notice` in a strip of its own, one line high across the room, or keeps the strip's
/// space empty when there is none. `salt` names the strip, so its notice's time is its own.
/// Long words are cut, the whole notice showing on hover.
pub fn strip(ui: &mut egui::Ui, salt: impl Hash, notice: Option<Shown<'_>>) -> Strip {
    let id = egui::Id::new(("notice-strip", salt));
    let size = egui::vec2(ui.available_width(), height(ui));
    // The strip's place and its own Ui, made the same way with a notice or without: a child
    // Ui takes one of the parent's automatic ids, so the controls under the strip keep theirs
    // (and a text field its focus) as a notice comes and goes.
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut strip = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let Some(notice) = notice else {
        ui.ctx().data_mut(|data| data.remove::<(u64, f64)>(id));
        return Strip {
            over: false,
            label: None,
        };
    };
    let now = ui.input(|input| input.time);
    let key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (notice.text, notice.error, notice.given).hash(&mut hasher);
        hasher.finish()
    };
    // When this notice first showed: a new notice starts its time again.
    let since = ui.ctx().data_mut(|data| {
        let entry = data.get_temp_mut_or_insert_with(id, || (key, now));
        if entry.0 != key {
            *entry = (key, now);
        }
        entry.1
    });
    let age = now - since;
    let mut over = !notice.error && age >= SHOWN_FOR;
    let fade = if notice.error {
        1.0
    } else {
        ((SHOWN_FOR - age) / FADE).clamp(0.0, 1.0) as f32
    };
    if !notice.error && !over {
        let left = (SHOWN_FOR - age).max(0.0);
        // Redrawn through the fade, then once more when it is over.
        let next = if left > FADE { left - FADE } else { 1.0 / 30.0 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(next.min(left).max(0.0)));
    }
    let mut label = None;
    if notice.error
        && strip
            .add(egui::Button::new(RichText::new("×").strong()).frame(false))
            .on_hover_text("Close this message")
            .clicked()
    {
        over = true;
    }
    strip.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        label = Some(
            ui.add(
                egui::Label::new(
                    RichText::new(notice.text).color(notice.colour.gamma_multiply(fade)),
                )
                .truncate(),
            ),
        );
    });
    if over {
        ui.ctx().data_mut(|data| data.remove::<(u64, f64)>(id));
    }
    Strip { over, label }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text field under the strip: where it is and its id, which keeps its focus.
    #[derive(Debug, PartialEq)]
    struct Below {
        rect: egui::Rect,
        id: egui::Id,
    }

    fn frame(
        context: &egui::Context,
        time: f64,
        notice: &mut Option<(String, bool)>,
        events: Vec<egui::Event>,
    ) -> Below {
        let mut place = Below {
            rect: egui::Rect::NOTHING,
            id: egui::Id::NULL,
        };
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    let shown = strip(
                        ui,
                        "test",
                        notice
                            .as_ref()
                            .map(|(text, error)| Shown::new(text, Color32::WHITE, *error)),
                    );
                    if shown.over {
                        *notice = None;
                    }
                    let mut text = String::new();
                    let field = ui.text_edit_singleline(&mut text);
                    place = Below {
                        rect: field.rect,
                        id: field.id,
                    };
                });
            },
        );
        place
    }

    #[test]
    fn information_goes_after_ten_seconds_and_nothing_below_moves() {
        let context = egui::Context::default();
        let mut notice = None;
        let empty = frame(&context, 0.0, &mut notice, Vec::new());
        notice = Some(("Deck saved locally.".to_owned(), false));
        let shown = frame(&context, 1.0, &mut notice, Vec::new());
        assert_eq!(
            empty, shown,
            "the strip keeps its space, and the controls below keep their ids (and focus)"
        );
        frame(&context, 10.5, &mut notice, Vec::new());
        assert!(notice.is_some(), "still showing at 9.5 seconds");
        frame(&context, 11.1, &mut notice, Vec::new());
        assert!(notice.is_none(), "gone after ten seconds");
        // The same words again start their time afresh.
        notice = Some(("Deck saved locally.".to_owned(), false));
        frame(&context, 12.0, &mut notice, Vec::new());
        frame(&context, 20.0, &mut notice, Vec::new());
        assert!(notice.is_some());
    }

    #[test]
    fn an_error_stays_until_closed() {
        let context = egui::Context::default();
        let mut notice = Some(("Couldn't save the deck.".to_owned(), true));
        frame(&context, 0.0, &mut notice, Vec::new());
        frame(&context, 600.0, &mut notice, Vec::new());
        assert!(notice.is_some(), "an error stays");
        // The × sits at the strip's right end.
        let below = frame(&context, 601.0, &mut notice, Vec::new());
        let close = egui::pos2(below.rect.min.x + 400.0 - 20.0, below.rect.min.y - 10.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: close,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &context,
            601.1,
            &mut notice,
            vec![egui::Event::PointerMoved(close), press(true)],
        );
        frame(&context, 601.15, &mut notice, vec![press(false)]);
        assert!(notice.is_none(), "closed with its ×");
    }
}
