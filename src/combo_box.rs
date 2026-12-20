//! egui's combo box with a list that fits what it lists.
//!
//! egui lays a combo box's list out inside the size the list had when last shown, and the
//! scroll area in it takes no more than that room, so a list that was shorter then opened cut
//! short behind a scroll bar: a set list after a search in its find field, another card's
//! printings, the download lists of another picture source. This one has the same button and
//! list, and makes room for the rest of a list that outgrew its last size, which then shows
//! whole a frame later.
use crate::theme::ShowScroll;
use std::hash::Hash;

use eframe::egui::{
    self, Align2, InnerResponse, PopupCloseBehavior, Sense, Shape, Stroke, TextStyle, TextWrapMode,
    Ui, UiBuilder, Vec2, WidgetInfo, WidgetText, WidgetType, epaint, vec2,
};

/// The calls are egui's own: `from_id_salt`, `selected_text`, `width`, `height`,
/// `close_behavior`, `truncate`, `show_ui` and `is_open`.
#[must_use = "it shows nothing until `show_ui`"]
pub struct ComboBox {
    id_salt: egui::Id,
    selected_text: WidgetText,
    width: Option<f32>,
    height: Option<f32>,
    wrap_mode: Option<TextWrapMode>,
    close_behavior: Option<PopupCloseBehavior>,
}

impl ComboBox {
    pub fn from_id_salt(id_salt: impl Hash) -> Self {
        Self {
            id_salt: egui::Id::new(id_salt),
            selected_text: WidgetText::default(),
            width: None,
            height: None,
            wrap_mode: None,
            close_behavior: None,
        }
    }

    pub fn selected_text(mut self, text: impl Into<WidgetText>) -> Self {
        self.selected_text = text.into();
        self
    }

    /// The least width of the button, and so of the list.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The most height of the list, which scrolls past it.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Cuts the chosen text short to fit the button.
    pub fn truncate(mut self) -> Self {
        self.wrap_mode = Some(TextWrapMode::Truncate);
        self
    }

    pub fn close_behavior(mut self, close_behavior: PopupCloseBehavior) -> Self {
        self.close_behavior = Some(close_behavior);
        self
    }

    /// Whether the list of the box with this id (the salt made persistent) is open.
    pub fn is_open(context: &egui::Context, id: egui::Id) -> bool {
        egui::Popup::is_id_open(context, popup_id(id))
    }

    /// Shows the button, and the list with `contents` while it is open, which is when the
    /// answer holds what `contents` gave.
    pub fn show_ui<R>(
        self,
        ui: &mut Ui,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let Self {
            id_salt,
            selected_text,
            width,
            height,
            wrap_mode,
            close_behavior,
        } = self;
        let button_id = ui.make_persistent_id(id_salt);
        ui.horizontal(|ui| {
            let popup_id = popup_id(button_id);
            let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
            let wrap_mode = wrap_mode.unwrap_or_else(|| ui.wrap_mode());
            let text = selected_text.text().to_owned();
            let response = button(ui, button_id, open, selected_text, wrap_mode, width);
            response.widget_info(|| {
                let mut info = WidgetInfo::new(WidgetType::ComboBox);
                info.enabled = ui.is_enabled();
                info.current_text_value = Some(text.clone());
                info
            });
            let height = height.unwrap_or_else(|| ui.spacing().combo_height);
            let inner = egui::Popup::menu(&response)
                .id(popup_id)
                .width(response.rect.width())
                .close_behavior(close_behavior.unwrap_or(PopupCloseBehavior::CloseOnClick))
                .style(egui::style::StyleModifier::default())
                .show(|ui| list(ui, height, contents))
                .map(|shown| shown.inner);
            if inner.is_some() {
                crate::theme::above_modal(ui.ctx(), ui.layer_id(), popup_id);
            }
            InnerResponse { inner, response }
        })
        .inner
    }
}

/// egui's id for a combo box's list.
fn popup_id(button_id: egui::Id) -> egui::Id {
    button_id.with("popup")
}

/// The list, scrolling past `height`. The popup gives the list no more room than it had the
/// last time it showed, so when the list needs more, the room it lacks is taken below it: the
/// popup is that much bigger the next frame, and the list fills it.
fn list<R>(ui: &mut Ui, height: f32, contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.set_min_width(ui.available_width());
    // Never taller than the window, whatever the box asks: its foot would be cut off.
    let height = height.min(crate::theme::menu_room(ui));
    let shown = egui::ScrollArea::vertical()
        .max_height(height)
        .show_scroll(ui, |ui| {
            // The button can be narrow; the entries widen the list rather than wrap early.
            ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
            contents(ui)
        });
    let lacking = shown.content_size.y.min(height) - shown.inner_rect.height();
    if lacking > 0.5 {
        ui.allocate_space(vec2(0.0, lacking));
        ui.ctx().request_repaint();
    }
    shown.inner
}

/// egui's combo box button: the chosen text, the downward triangle, the frame.
fn button(
    ui: &mut Ui,
    id: egui::Id,
    open: bool,
    text: WidgetText,
    wrap_mode: TextWrapMode,
    width: Option<f32>,
) -> egui::Response {
    let background = ui.painter().add(Shape::Noop);
    let margin = ui.spacing().button_padding;
    let interact_size = ui.spacing().interact_size;
    let mut outer = ui.available_rect_before_wrap();
    outer.set_height(outer.height().max(interact_size.y));
    let mut content = ui.new_child(UiBuilder::new().max_rect(outer.shrink2(margin)));
    {
        let ui = &mut content;
        let icon_spacing = ui.spacing().icon_spacing;
        let icon_size = Vec2::splat(ui.spacing().icon_width);
        let least_width = width.unwrap_or_else(|| ui.spacing().combo_width) - 2.0 * margin.x;
        let wrap_width = if wrap_mode == TextWrapMode::Extend {
            f32::INFINITY
        } else {
            ui.available_width() - icon_spacing - icon_size.x
        };
        let galley = text.into_galley(ui, Some(wrap_mode), wrap_width, TextStyle::Button);
        let size = vec2(
            (galley.size().x + icon_spacing + icon_size.x).max(least_width),
            galley.size().y.max(icon_size.y),
        );
        let (_, rect) = ui.allocate_space(size);
        let hit = ui.interact(ui.min_rect().expand2(margin), id, Sense::click());
        if ui.is_rect_visible(rect) {
            let visuals = if open {
                &ui.visuals().widgets.open
            } else {
                ui.style().interact(&hit)
            };
            let icon = Align2::RIGHT_CENTER
                .align_size_within_rect(icon_size, rect)
                .expand(visuals.expansion);
            let triangle = egui::Rect::from_center_size(
                icon.center(),
                vec2(icon.width() * 0.7, icon.height() * 0.45),
            );
            ui.painter().add(Shape::convex_polygon(
                vec![
                    triangle.left_top(),
                    triangle.right_top(),
                    triangle.center_bottom(),
                ],
                visuals.fg_stroke.color,
                Stroke::NONE,
            ));
            let at = Align2::LEFT_CENTER.align_size_within_rect(galley.size(), rect);
            ui.painter().galley(at.min, galley, visuals.text_color());
        }
    }
    let mut outer = content.min_rect().expand2(margin);
    outer.set_height(outer.height().max(interact_size.y));
    let response = ui.interact(outer, id, Sense::click());
    if ui.is_rect_visible(outer) {
        let visuals = if open {
            &ui.visuals().widgets.open
        } else {
            ui.style().interact(&response)
        };
        ui.painter().set(
            background,
            epaint::RectShape::new(
                outer.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.weak_bg_fill,
                visuals.bg_stroke,
                epaint::StrokeKind::Inside,
            ),
        );
    }
    ui.advance_cursor_after_rect(outer);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame of a box listing `entries` rows: the button's id, and the height of the list
    /// when it is open.
    fn frame(context: &egui::Context, entries: usize) -> (egui::Id, f32) {
        frame_with(context, entries, Vec::new())
    }

    /// [`frame`] with `events`, the pass started as the client starts its passes.
    fn frame_with(
        context: &egui::Context,
        entries: usize,
        events: Vec<egui::Event>,
    ) -> (egui::Id, f32) {
        let mut shown = (egui::Id::NULL, 0.0);
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = context.run(input, |context| {
            crate::theme::note_pass(context);
            egui::CentralPanel::default().show(context, |ui| {
                let combo = ComboBox::from_id_salt("rows")
                    .height(300.0)
                    .show_ui(ui, |ui| {
                        for row in 0..entries {
                            let _ = ui.selectable_label(false, format!("Row {row}"));
                        }
                        // The scroll area's view.
                        ui.clip_rect().height()
                    });
                shown = (combo.response.id, combo.inner.unwrap_or_default());
            });
        });
        shown
    }

    #[test]
    fn a_list_that_was_shorter_before_shows_whole_again() {
        let context = egui::Context::default();
        let (button, closed) = frame(&context, 20);
        assert_eq!(closed, 0.0);
        egui::Popup::open_id(&context, popup_id(button));
        let heights =
            |entries| -> Vec<f32> { (0..4).map(|_| frame(&context, entries).1).collect() };
        let long = heights(20);
        let short = heights(2);
        let again = heights(20);
        assert!(short[3] < long[3] - 50.0, "{short:?} {long:?}");
        assert!((again[3] - long[3]).abs() < 1.0, "{again:?} {long:?}");
    }

    /// A press and release at `at`.
    fn click_at(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ]
    }

    #[test]
    fn reopening_a_list_with_a_quick_click_keeps_it_above_the_dialog() {
        let context = egui::Context::default();
        let dialog = egui::Id::new("create tournament");
        let frame = |visible: bool, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut button = (egui::Id::NULL, egui::Pos2::ZERO);
            let _ = context.run(input, |context| {
                crate::theme::note_pass(context);
                if visible {
                    crate::theme::modal(context, dialog, |ui| {
                        ui.set_min_size(egui::vec2(400., 400.));
                        let combo = ComboBox::from_id_salt("modes").show_ui(ui, |ui| {
                            let _ = ui.selectable_label(false, "Sealed");
                        });
                        button = (combo.response.id, combo.response.rect.center());
                    });
                }
            });
            button
        };
        for _ in 0..2 {
            for _ in 0..4 {
                frame(true, vec![]);
            }
            let (button, at) = frame(true, vec![]);
            frame(true, vec![egui::Event::PointerMoved(at)]);
            frame(true, click_at(at).into_iter().flatten().collect());
            for _ in 0..4 {
                frame(true, vec![]);
            }
            let id = popup_id(button);
            assert!(egui::Popup::is_id_open(&context, id));
            let rect = context.memory(|memory| memory.area_rect(id)).unwrap();
            assert_eq!(context.layer_id_at(rect.center()).unwrap().id, id);
            egui::Popup::close_id(&context, id);
            frame(true, vec![]);
            frame(false, vec![]);
        }
    }

    #[test]
    fn a_click_on_a_lists_scroll_bar_scrolls_it_and_keeps_it_open() {
        // Found in the review of 0.2.0-rc.17: egui closes a list on any click, its scroll
        // bar's too, with nothing picked.
        let context = egui::Context::default();
        let (button, _) = frame(&context, 40);
        let popup = popup_id(button);
        egui::Popup::open_id(&context, popup);
        for _ in 0..4 {
            frame(&context, 40);
        }
        let (rect, _, _, _) = *crate::theme::hidden_by_scrolling(&context)
            .iter()
            .find(|(_, side, _, _)| *side == crate::theme::Side::Bottom)
            .expect("the long list has more below");
        let list = context
            .memory(|memory| memory.area_rect(popup))
            .expect("the list shows");
        let bar = egui::pos2(
            (rect.right().min(list.right()) + list.right()) / 2.0 - 4.0,
            rect.bottom() - 6.0,
        );
        for events in click_at(bar) {
            frame_with(&context, 40, events);
        }
        for _ in 0..3 {
            frame(&context, 40);
        }
        assert!(
            egui::Popup::is_id_open(&context, popup),
            "the list stays open"
        );
        assert!(
            crate::theme::hidden_by_scrolling(&context)
                .iter()
                .any(|(_, side, _, _)| *side == crate::theme::Side::Top),
            "scrolled, so its top is hidden now"
        );
        // A row picked still closes it.
        for events in click_at(rect.center()) {
            frame_with(&context, 40, events);
        }
        frame(&context, 40);
        assert!(
            !egui::Popup::is_id_open(&context, popup),
            "a pick closes it"
        );
    }
}
