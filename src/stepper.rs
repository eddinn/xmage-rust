//! Number fields with arrows: every slider and number box in the client is one pill holding
//! its value and, at its right end, a small pair of arrows, ▲ over ▼. A click moves the value
//! one step; holding an arrow down, after a moment, moves it five steps at a time until it is
//! let go or reaches the end.
use std::ops::RangeInclusive;
use std::time::Duration;

use eframe::egui::{
    self, Color32, CornerRadius, DragValue, Id, Rect, Response, Sense, Slider, Stroke, StrokeKind,
    Ui, emath, epaint::RectShape, pos2, vec2,
};

/// How long an arrow is held before it starts jumping.
const HOLD: f64 = 0.4;
/// The time between two jumps while it is held.
const REPEAT: f64 = 0.14;
/// Steps a held arrow jumps at a time.
const JUMP: f64 = 5.0;
/// The width of the arrows' end of the pill.
const WIDTH: f32 = 20.0;

/// A number box with arrows, stepping by 1. `style` sets the rest of the box, such as its
/// suffix: `|value| value.suffix(" %")`, or `|value| value` for none.
pub fn number<N: emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    style: impl for<'v> FnOnce(DragValue<'v>) -> DragValue<'v>,
) -> Response {
    let bounds = range.clone();
    pill(ui, value, range, 1.0, |ui, value| {
        ui.add(style(DragValue::new(value).range(bounds)))
    })
}

/// A slider, then its value in a box with arrows, stepping by `step`.
pub fn slider<N: emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    step: f64,
    suffix: &str,
) -> Response {
    ui.horizontal(|ui| {
        let rail = ui.add(
            Slider::new(value, range.clone())
                .step_by(step)
                .show_value(false),
        );
        let bounds = range.clone();
        let number = pill(ui, value, range, step, |ui, value| {
            ui.add(
                DragValue::new(value)
                    .range(bounds)
                    .speed(step / 4.0)
                    .fixed_decimals(decimals(step))
                    .suffix(suffix),
            )
        });
        rail | number
    })
    .inner
}

/// Decimals that show a value on a grid of `step`: none for whole steps, one for tenths.
fn decimals(step: f64) -> usize {
    if step >= 1.0 {
        0
    } else {
        // At most a few: steps are tenths or hundredths.
        (-step.log10()).ceil().clamp(0.0, 6.0) as usize
    }
}

/// The field, drawn without a frame of its own, and the arrows, in one pill: the field's
/// response, marked changed when an arrow changed the value.
fn pill<N: emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    step: f64,
    field: impl FnOnce(&mut Ui, &mut N) -> Response,
) -> Response {
    ui.horizontal(|ui| {
        // The pill is painted behind what goes in it, once their size is known.
        let background = ui.painter().add(egui::Shape::Noop);
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut response = ui
            .scope(|ui| {
                let visuals = ui.visuals_mut();
                for state in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                ] {
                    state.weak_bg_fill = Color32::TRANSPARENT;
                    state.bg_fill = Color32::TRANSPARENT;
                    state.bg_stroke = Stroke::NONE;
                }
                visuals.text_edit_bg_color = Some(Color32::TRANSPARENT);
                visuals.extreme_bg_color = Color32::TRANSPARENT;
                visuals.selection.stroke = Stroke::NONE;
                field(ui, value)
            })
            .inner;
        let (ends, changed) = arrows(ui, value, &range, step, response.id, response.rect);
        if changed {
            response.mark_changed();
        }
        let whole = response.rect.union(ends);
        let visuals = ui.visuals();
        let widgets = &visuals.widgets;
        let stroke = if !ui.is_enabled() {
            widgets.noninteractive.bg_stroke
        } else if response.has_focus() {
            visuals.selection.stroke
        } else if ui.rect_contains_pointer(whole) {
            widgets.hovered.bg_stroke
        } else {
            widgets.inactive.bg_stroke
        };
        ui.painter().set(
            background,
            RectShape::new(
                whole,
                widgets.inactive.corner_radius,
                visuals.text_edit_bg_color(),
                stroke,
                StrokeKind::Inside,
            ),
        );
        response
    })
    .inner
}

/// ▲ over ▼ at the pill's right end, as tall as the field: their rect, and whether the value
/// changed.
fn arrows<N: emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: &RangeInclusive<N>,
    step: f64,
    field: Id,
    field_rect: Rect,
) -> (Rect, bool) {
    let height = field_rect.height().max(ui.spacing().interact_size.y);
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
    let enabled = ui.is_enabled();
    let (low, high) = (range.start().to_f64(), range.end().to_f64());
    let (now, press, pressed_now, down) = ui.input(|input| {
        (
            input.time,
            input.pointer.press_start_time(),
            input.pointer.any_pressed(),
            input.pointer.any_down(),
        )
    });
    let visuals = ui.visuals().clone();
    let radius = visuals.widgets.inactive.corner_radius;
    let painter = ui.painter_at(rect.expand(1.0));
    let middle = rect.center().y;
    let mut changed = false;
    for up in [true, false] {
        let half = if up {
            Rect::from_min_max(rect.min, pos2(rect.max.x, middle))
        } else {
            Rect::from_min_max(pos2(rect.min.x, middle), rect.max)
        };
        let current = value.to_f64();
        let at_end = if up { current >= high } else { current <= low };
        let live = enabled && !at_end;
        let id = field.with(("stepper", up));
        let sense = if live { Sense::click() } else { Sense::hover() };
        let mut response = ui.interact(half, id, sense);
        if live {
            response = response.on_hover_text(if up {
                "Up one step; hold for five steps at a time"
            } else {
                "Down one step; hold for five steps at a time"
            });
        }
        // The press last answered, by when it began, and the jumps made since: one record for
        // every arrow, as the pointer presses one at a time, and a press known by its time,
        // so a frame laid out twice, or a field whose id moves, answers it once.
        let held = ui.data(|data| data.get_temp::<Press>(press_key()));
        let pressing = live && response.is_pointer_button_down_on();
        let steps = if pressing {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
            let began = press.unwrap_or(now);
            match held {
                // Jumps go by the clock, not by frames, so a slow frame catches up.
                Some((answered, made)) if answered == began => {
                    let due = jumps_due(now - began);
                    (due > made).then(|| {
                        ui.data_mut(|data| data.insert_temp::<Press>(press_key(), (began, due)));
                        f64::from(due - made) * JUMP
                    })
                }
                _ => {
                    ui.data_mut(|data| data.insert_temp::<Press>(press_key(), (began, 0_u32)));
                    Some(1.0)
                }
            }
        } else if live && response.clicked() && pressed_now && held.is_none_or(|(at, _)| at != now)
        {
            // Pressed and let go within one frame: a click the press didn't see.
            ui.data_mut(|data| data.insert_temp::<Press>(press_key(), (now, 0_u32)));
            Some(1.0)
        } else {
            None
        };
        if let Some(steps) = steps {
            let direction = if up { 1.0 } else { -1.0 };
            let next = nudged(current, direction * steps * step, step, low, high);
            if next != current {
                *value = N::from_f64(next);
                changed = true;
            }
        }

        let hovered = live && response.hovered();
        if pressing || hovered {
            // Each arrow lights up its quarter of the pill's rounded end.
            let corners = if up {
                CornerRadius {
                    ne: radius.ne,
                    ..CornerRadius::ZERO
                }
            } else {
                CornerRadius {
                    se: radius.se,
                    ..CornerRadius::ZERO
                }
            };
            let fill = if pressing {
                visuals.widgets.active.weak_bg_fill
            } else {
                visuals.widgets.hovered.weak_bg_fill
            };
            painter.rect_filled(half.shrink(1.0), corners, fill);
        }
        let colour = if !live {
            visuals.weak_text_color().gamma_multiply(0.45)
        } else if pressing {
            visuals.widgets.active.fg_stroke.color
        } else if hovered {
            crate::theme::palette().accent
        } else {
            visuals.weak_text_color()
        };
        chevron(&painter, half, up, colour);
    }
    // A hairline between the value and its arrows.
    painter.line_segment(
        [
            pos2(rect.min.x, rect.min.y + 6.0),
            pos2(rect.min.x, rect.max.y - 6.0),
        ],
        Stroke::new(1.0_f32, visuals.widgets.inactive.bg_stroke.color),
    );
    if !down && !pressed_now {
        ui.data_mut(|data| data.remove::<Press>(press_key()));
    }
    if changed {
        ui.ctx().request_repaint();
    }
    (rect, changed)
}

/// The press last answered: when it began, and the jumps made since.
type Press = (f64, u32);

fn press_key() -> Id {
    Id::new("stepper-press")
}

/// A small chevron pointing up or down, a little toward the middle of the pill.
fn chevron(painter: &egui::Painter, half: Rect, up: bool, colour: Color32) {
    let centre = half.center() + vec2(-1.0, if up { 1.5 } else { -1.5 });
    let (wide, tall) = (3.5, 1.8);
    let tip = if up { -tall } else { tall };
    painter.line(
        vec![
            pos2(centre.x - wide, centre.y - tip),
            pos2(centre.x, centre.y + tip),
            pos2(centre.x + wide, centre.y - tip),
        ],
        Stroke::new(1.6_f32, colour),
    );
}

/// How many jumps an arrow held for `held` seconds has made: the first at HOLD, then one
/// every REPEAT.
fn jumps_due(held: f64) -> u32 {
    if held < HOLD {
        0
    } else {
        // At most a few hundred: the value reaches its end long before.
        ((held - HOLD) / REPEAT).floor().min(10_000.0) as u32 + 1
    }
}

/// `value` moved by `delta`, on the grid of `step` and within `low`–`high`.
fn nudged(value: f64, delta: f64, step: f64, low: f64, high: f64) -> f64 {
    let moved = ((value + delta) / step).round() * step;
    // Keep a tenth a tenth (0.1 * 3 is 0.30000000000000004).
    let moved = (moved * 1e6).round() / 1e6;
    moved.clamp(low, high)
}

#[cfg(test)]
mod tests {
    use super::{decimals, jumps_due, nudged};

    #[test]
    fn values_show_the_decimals_of_their_step() {
        assert_eq!(decimals(1.0), 0);
        assert_eq!(decimals(0.1), 1);
        assert_eq!(decimals(0.05), 2);
    }

    #[test]
    fn a_held_arrow_jumps_by_the_clock() {
        assert_eq!(jumps_due(0.2), 0);
        assert_eq!(jumps_due(0.4), 1);
        assert_eq!(jumps_due(0.5), 1);
        assert_eq!(jumps_due(0.55), 2);
        // A second and a half: the first jump at 0.4 s, then eight more.
        assert_eq!(jumps_due(1.5), 8);
    }

    #[test]
    fn arrows_step_on_the_grid_and_stop_at_the_ends() {
        assert_eq!(nudged(100.0, 1.0, 1.0, 50.0, 150.0), 101.0);
        assert_eq!(nudged(100.0, -5.0, 1.0, 50.0, 150.0), 95.0);
        assert_eq!(nudged(148.0, 5.0, 1.0, 50.0, 150.0), 150.0);
        assert_eq!(nudged(52.0, -5.0, 1.0, 50.0, 150.0), 50.0);
        // Seconds in tenths stay tenths.
        assert_eq!(nudged(0.2, 0.1, 0.1, 0.0, 2.0), 0.3);
        assert_eq!(nudged(0.7, 0.5, 0.1, 0.0, 2.0), 1.2);
        assert_eq!(nudged(1.8, 0.5, 0.1, 0.0, 2.0), 2.0);
        // A value off the grid lands on it.
        assert_eq!(nudged(0.73, 0.1, 0.1, 0.0, 2.0), 0.8);
    }
}
