//! The desktop client's look: layered dark and light themes with an emerald accent, a type
//! scale, the interface size, and small building blocks shared by every screen (pills, raised
//! cards, the battlefield felt).
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use eframe::egui::{
    self, Color32, CornerRadius, Margin, Mesh, RichText, Shadow, Stroke, Vec2, pos2,
    style::WidgetVisuals,
};
use serde::{Deserialize, Serialize};

pub const BACKGROUND: Color32 = Color32::from_rgb(10, 14, 19);
pub const SURFACE: Color32 = Color32::from_rgb(17, 23, 31);
pub const RAISED: Color32 = Color32::from_rgb(24, 31, 41);
pub const HOVER: Color32 = Color32::from_rgb(32, 42, 55);
pub const INPUT: Color32 = Color32::from_rgb(13, 18, 25);
pub const BORDER: Color32 = Color32::from_rgb(40, 50, 64);
pub const TEXT: Color32 = Color32::from_rgb(230, 236, 242);
pub const MUTED: Color32 = Color32::from_rgb(140, 153, 170);
pub const ACCENT: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(14, 110, 80);
pub const INFO: Color32 = Color32::from_rgb(96, 165, 250);
pub const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);

/// The table's colour, as MTG Arena offers battlefields and the stock client backgrounds:
/// each a felt that glows in the middle and darkens toward the edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableColour {
    #[default]
    Emerald,
    Sapphire,
    Crimson,
    Violet,
    Slate,
}

impl TableColour {
    pub const ALL: [Self; 5] = [
        Self::Emerald,
        Self::Sapphire,
        Self::Crimson,
        Self::Violet,
        Self::Slate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Emerald => "Emerald",
            Self::Sapphire => "Sapphire",
            Self::Crimson => "Crimson",
            Self::Violet => "Violet",
            Self::Slate => "Slate",
        }
    }

    /// The felt's colour in the middle and at the edges.
    pub fn felt(self) -> (Color32, Color32) {
        match self {
            Self::Emerald => (Color32::from_rgb(19, 42, 37), Color32::from_rgb(8, 14, 15)),
            Self::Sapphire => (Color32::from_rgb(20, 34, 58), Color32::from_rgb(7, 11, 20)),
            Self::Crimson => (Color32::from_rgb(52, 22, 26), Color32::from_rgb(16, 8, 10)),
            Self::Violet => (Color32::from_rgb(40, 26, 56), Color32::from_rgb(13, 9, 19)),
            Self::Slate => (Color32::from_rgb(36, 39, 44), Color32::from_rgb(11, 12, 14)),
        }
    }

    fn index(self) -> u8 {
        Self::ALL
            .iter()
            .position(|colour| *colour == self)
            .unwrap_or(0) as u8
    }
}

/// The table colour in use, set with the appearance.
static TABLE_COLOUR: AtomicU8 = AtomicU8::new(0);

/// The colours of one theme. The game table keeps the dark colours in either theme, as a
/// felt does, so the constants above stay for it; every other screen asks [`palette`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub input: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_deep: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    pub selection: Color32,
    pub faint: Color32,
    pub info: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub shadow: u8,
}

pub const DARK: Palette = Palette {
    dark: true,
    background: BACKGROUND,
    surface: SURFACE,
    raised: RAISED,
    hover: HOVER,
    input: INPUT,
    border: BORDER,
    text: TEXT,
    muted: MUTED,
    accent: ACCENT,
    accent_deep: ACCENT_DEEP,
    on_accent: BACKGROUND,
    selection: ACCENT_DEEP,
    faint: Color32::from_rgb(14, 19, 26),
    info: INFO,
    warning: WARNING,
    danger: DANGER,
    shadow: 150,
};

/// Light surfaces with the same emerald, deepened so text and marks keep their contrast.
pub const LIGHT: Palette = Palette {
    dark: false,
    background: Color32::from_rgb(241, 244, 248),
    surface: Color32::from_rgb(255, 255, 255),
    raised: Color32::from_rgb(233, 237, 242),
    hover: Color32::from_rgb(222, 228, 236),
    input: Color32::from_rgb(255, 255, 255),
    border: Color32::from_rgb(203, 211, 222),
    text: Color32::from_rgb(17, 24, 39),
    muted: Color32::from_rgb(88, 99, 116),
    accent: Color32::from_rgb(5, 150, 105),
    accent_deep: Color32::from_rgb(4, 120, 87),
    on_accent: Color32::WHITE,
    selection: Color32::from_rgb(167, 243, 208),
    faint: Color32::from_rgb(236, 240, 245),
    info: Color32::from_rgb(37, 99, 235),
    warning: Color32::from_rgb(180, 83, 9),
    danger: Color32::from_rgb(220, 38, 38),
    shadow: 45,
};

static LIGHT_IN_USE: AtomicBool = AtomicBool::new(false);

/// The palette of the theme on screen.
pub fn palette() -> Palette {
    if LIGHT_IN_USE.load(Ordering::Relaxed) {
        LIGHT
    } else {
        DARK
    }
}

/// Which theme to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    /// Follow the system's light or dark setting.
    System,
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "Match the system",
        }
    }
}

/// How pictures are filtered: smoothly, and through mipmaps, the picture kept ready at
/// half, quarter and smaller sizes, so a card drawn small (a small window, a small interface
/// size, the stack's name strips) stays smooth and doesn't shimmer as it moves.
pub const SMOOTH: egui::TextureOptions =
    egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

/// How lists and forms scroll: with the wheel or trackpad and the scroll bar, not by dragging
/// their contents. egui's drag to scroll is meant for touch screens; with a mouse it takes the
/// press on a button or menu inside the list (they sense clicks only) and applies any pointer
/// move that arrived in the same frame, so a quick move and click jumped the list away from
/// what was clicked (a menu at the foot of Create match opened over the top of the form).
pub const SCROLL: egui::scroll_area::ScrollSource = egui::scroll_area::ScrollSource {
    drag: false,
    ..egui::scroll_area::ScrollSource::ALL
};

/// How far content fades out at a side where more of it is hidden, under that side's arrow.
const CUE_FADE: f32 = 30.0;
/// The size of a scroll arrow's round button.
const CUE_ARROW: f32 = 22.0;
/// How far a scroll arrow sits in from its side.
const CUE_INSET: f32 = 4.0;
/// How much must lie beyond a side for it to be cued: less is spacing or a frame's edge, not
/// content (the owner, 2026-12-13: arrows over a page's empty foot and over cards cut by a
/// point or two, "they are not needed there"). Text cut by less still fails the layout sweep.
pub const CUE_LEAST: f32 = 3.0;

/// Shows a scroll area with its cues, as [`scroll_cues`] draws them.
pub trait ShowCued {
    /// [`egui::ScrollArea::show`], then the cues over the panel or dialog behind it.
    fn show_cued<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R>;
    /// The same over a frame of its own fill, which the content fades into.
    fn show_cued_on<R>(
        self,
        ui: &mut egui::Ui,
        fill: Color32,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R>;
}

impl ShowCued for egui::ScrollArea {
    fn show_cued<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let axes = scroll_axes(&self);
        let key = ui.next_auto_id().with("scroll-rounding");
        let output = rounding_bar(self, ui, key).show(ui, add_contents);
        note_rounding(ui, key, &output, axes);
        scroll_cues(ui, &output, axes, None);
        output
    }

    fn show_cued_on<R>(
        self,
        ui: &mut egui::Ui,
        fill: Color32,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let axes = scroll_axes(&self);
        let key = ui.next_auto_id().with("scroll-rounding");
        let output = rounding_bar(self, ui, key).show(ui, add_contents);
        note_rounding(ui, key, &output, axes);
        scroll_cues(ui, &output, axes, Some(fill));
        output
    }
}

/// Content over its area by no more than [`CUE_LEAST`], on every way the area scrolls, is
/// rounding at a zoom between steps or the spacing after the last line, not content: egui
/// showed its bar for it, taking the bar's width from the content, with nothing to scroll and
/// no arrow (the layout sweep, 2026-12-13: pages over by 0.03 to 3 points on the draft, Decks,
/// Preferences and sideboarding screens, after the owner's "they are not needed there"). Such
/// an area hides its bar, judged by its last pass; the sweep fails on a widget or text in the
/// part it hides.
fn rounding_bar(area: egui::ScrollArea, ui: &egui::Ui, key: egui::Id) -> egui::ScrollArea {
    if ui.ctx().data(|data| data.get_temp::<bool>(key)) == Some(true) {
        area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
    } else {
        area
    }
}

/// Notes for the next pass whether `output` was over its area by rounding only.
fn note_rounding<R>(
    ui: &egui::Ui,
    key: egui::Id,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    axes: egui::Vec2b,
) {
    let over = output.content_size - output.inner_rect.size();
    let within = |on: bool, over: f32| !on || over <= CUE_LEAST;
    let slight = |on: bool, over: f32| on && over > 0.0;
    let before = ui.ctx().data(|data| data.get_temp::<bool>(key));
    // Once hidden, the bar stays hidden while the content is at most that much over: given
    // the bar's room back, wrapped content may fit and would bring the bar back, which takes
    // the room again, every frame (review, 2026-12-13).
    let rounding = within(axes.x, over.x)
        && within(axes.y, over.y)
        && (before == Some(true) || slight(axes.x, over.x) || slight(axes.y, over.y));
    if before.unwrap_or(false) != rounding {
        ui.ctx().data_mut(|data| data.insert_temp(key, rounding));
        ui.ctx().request_repaint();
    }
}

/// The ways a scroll area scrolls, across and down. egui keeps this to itself but names it in
/// the area's debug text; `the_ways_an_area_scrolls_are_read` fails should an egui update
/// change that text, and until then every way counts, as before this was read.
fn scroll_axes(area: &egui::ScrollArea) -> egui::Vec2b {
    let text = format!("{area:?}");
    let read = |way: &str| -> Option<bool> {
        let start = text.find("direction_enabled: Vec2b {")?;
        let rest = &text[start..];
        let value = &rest[rest.find(&format!("{way}: "))? + way.len() + 2..];
        if value.starts_with("true") {
            Some(true)
        } else if value.starts_with("false") {
            Some(false)
        } else {
            None
        }
    };
    egui::Vec2b::new(read("x").unwrap_or(true), read("y").unwrap_or(true))
}

/// A side of a scroll area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// The sides of a scroll area with more content beyond them, on the ways it scrolls (`axes`).
/// On a way it doesn't scroll egui widens the area to its content, but reports the area's
/// size from before: content wider than that by a point or so, as at the small zoom of a game
/// in a small window, hides nothing there and has no cue (seen on Windows, 2026-12-12: a
/// dead arrow on each seat's side and on the bottom field at 760 × 570).
pub fn hidden_sides<R>(
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    axes: egui::Vec2b,
) -> Vec<Side> {
    let rect = output.inner_rect;
    let offset = output.state.offset;
    let content = output.content_size;
    let mut sides = Vec::new();
    if axes.y && content.y > rect.height() + CUE_LEAST {
        if offset.y > CUE_LEAST {
            sides.push(Side::Top);
        }
        if offset.y + rect.height() < content.y - CUE_LEAST {
            sides.push(Side::Bottom);
        }
    }
    if axes.x && content.x > rect.width() + CUE_LEAST {
        if offset.x > CUE_LEAST {
            sides.push(Side::Left);
        }
        if offset.x + rect.width() < content.x - CUE_LEAST {
            sides.push(Side::Right);
        }
    }
    sides
}

/// The scroll areas of this pass with a side cued, for the layout sweep: an area cut at a side
/// without its cue is hidden overflow.
#[cfg(test)]
fn record_cues(context: &egui::Context, rect: egui::Rect, ui: &egui::Ui, sides: &[Side]) {
    let (clip, layer) = (ui.clip_rect(), ui.layer_id());
    let pass = context.cumulative_pass_nr();
    context.data_mut(|data| {
        let shown = data
            .get_temp_mut_or_default::<(u64, Vec<ShownCue>)>(egui::Id::new("scroll-cues-shown"));
        if shown.0 != pass {
            *shown = (pass, Vec::new());
        }
        shown
            .1
            .extend(sides.iter().map(|side| (rect, *side, clip, layer)));
    });
}

/// The cued sides of the last pass's scroll areas, as [`record_cues`] kept them.
#[cfg(test)]
pub(crate) fn shown_cues(context: &egui::Context) -> Vec<(egui::Rect, Side)> {
    shown_cues_clipped(context)
        .into_iter()
        .map(|(rect, side, _, _)| (rect, side))
        .collect()
}

/// A cued side as the layout sweep sees it: the area, the side, the part of the window the
/// area could show in (the clip of the panel, page or dialog around it) and its layer.
#[cfg(test)]
pub(crate) type ShownCue = (egui::Rect, Side, egui::Rect, egui::LayerId);

/// The same, each with its clip and layer.
#[cfg(test)]
pub(crate) fn shown_cues_clipped(context: &egui::Context) -> Vec<ShownCue> {
    let pass = context.cumulative_pass_nr();
    context.data(|data| {
        data.get_temp::<(u64, Vec<ShownCue>)>(egui::Id::new("scroll-cues-shown"))
            .filter(|(at, _)| at + 1 >= pass)
            .map(|(_, cues)| cues)
            .unwrap_or_default()
    })
}

/// A scroll area as the layout sweep sees a hidden bar: the area, its clip, how much its
/// content is bigger than it on each axis that scrolls, its layer.
#[cfg(test)]
pub(crate) type Slack = (egui::Rect, egui::Rect, Vec2, egui::LayerId);

/// The scroll areas of this pass whose content is bigger than them by no more than
/// [`CUE_LEAST`]: their bar is hidden ([`note_rounding`]) and they have no arrow, so nothing
/// may be in the part they hide.
#[cfg(test)]
fn record_slack<R>(
    ui: &egui::Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    axes: egui::Vec2b,
) {
    let rect = output.inner_rect;
    let over = output.content_size - rect.size();
    let slight = |on: bool, over: f32| on && over > 0.01 && over <= CUE_LEAST;
    if !slight(axes.x, over.x) && !slight(axes.y, over.y) {
        return;
    }
    let over = egui::vec2(
        if axes.x { over.x.max(0.0) } else { 0.0 },
        if axes.y { over.y.max(0.0) } else { 0.0 },
    );
    let clip = ui.clip_rect();
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|data| {
        let shown =
            data.get_temp_mut_or_default::<(u64, Vec<Slack>)>(egui::Id::new("scroll-slack"));
        if shown.0 != pass {
            *shown = (pass, Vec::new());
        }
        shown.1.push((rect, clip, over, ui.layer_id()));
    });
}

/// The slack areas of the last pass, as [`record_slack`] kept them.
#[cfg(test)]
pub(crate) fn slack_areas(context: &egui::Context) -> Vec<Slack> {
    let pass = context.cumulative_pass_nr();
    context.data(|data| {
        data.get_temp::<(u64, Vec<Slack>)>(egui::Id::new("scroll-slack"))
            .filter(|(at, _)| at + 1 >= pass)
            .map(|(_, areas)| areas)
            .unwrap_or_default()
    })
}

/// The way into a scroll area from its side.
fn side_inward(side: Side) -> Vec2 {
    match side {
        Side::Top => egui::vec2(0.0, 1.0),
        Side::Bottom => egui::vec2(0.0, -1.0),
        Side::Left => egui::vec2(1.0, 0.0),
        Side::Right => egui::vec2(-1.0, 0.0),
    }
}

/// Where a scroll area showing in `rect` has its arrow for `side`: in from the middle of it.
pub fn cue_arrow(rect: egui::Rect, side: Side) -> egui::Rect {
    let edge = match side {
        Side::Top => rect.center_top(),
        Side::Bottom => rect.center_bottom(),
        Side::Left => rect.left_center(),
        Side::Right => rect.right_center(),
    };
    let centre = edge + side_inward(side) * (CUE_INSET + CUE_ARROW / 2.0);
    egui::Rect::from_center_size(centre, Vec2::splat(CUE_ARROW))
}

/// The owner's design (2026-12-12): on each side of a scroll area where more is hidden, the
/// content fades out toward that side and a round arrow sits over the fade; a click on it
/// scrolls most of a view that way. A side with nothing beyond it shows neither. The fade goes
/// to `fill`, the colour behind the area: the panel's, or a dialog's or pop-up's surface when
/// none is given. Only the ways the area scrolls (`axes`) are cued.
pub fn scroll_cues<R>(
    ui: &egui::Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    axes: egui::Vec2b,
    fill: Option<Color32>,
) {
    let sides = hidden_sides(output, axes);
    #[cfg(test)]
    record_cues(ui.ctx(), output.inner_rect, ui, &sides);
    #[cfg(test)]
    record_slack(ui, output, axes);
    if sides.is_empty() {
        return;
    }
    let rect = output.inner_rect;
    let fill = fill.unwrap_or_else(|| match ui.layer_id().order {
        egui::Order::Background | egui::Order::Middle => ui.visuals().panel_fill,
        _ => ui.visuals().window_fill,
    });
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let palette = palette();
    let mut state = output.state;
    let mut moved = false;
    for side in sides {
        let inward = side_inward(side);
        let across = if inward.x == 0.0 {
            rect.width()
        } else {
            rect.height()
        };
        let depth = if inward.x == 0.0 {
            rect.height()
        } else {
            rect.width()
        };
        // The fade: the fill at the side, clear a little way in.
        let fade = CUE_FADE.min(depth / 3.0);
        let strip = match side {
            Side::Top => egui::Rect::from_min_size(rect.min, egui::vec2(across, fade)),
            Side::Bottom => egui::Rect::from_min_max(pos2(rect.min.x, rect.max.y - fade), rect.max),
            Side::Left => egui::Rect::from_min_size(rect.min, egui::vec2(fade, across)),
            Side::Right => egui::Rect::from_min_max(pos2(rect.max.x - fade, rect.min.y), rect.max),
        };
        let solid = fill.gamma_multiply(0.95);
        let clear = Color32::TRANSPARENT;
        let (a, b, c, d) = match side {
            // Corners in order: left top, right top, right bottom, left bottom.
            Side::Top => (solid, solid, clear, clear),
            Side::Bottom => (clear, clear, solid, solid),
            Side::Left => (solid, clear, clear, solid),
            Side::Right => (clear, solid, solid, clear),
        };
        let mut mesh = Mesh::default();
        mesh.colored_vertex(strip.left_top(), a);
        mesh.colored_vertex(strip.right_top(), b);
        mesh.colored_vertex(strip.right_bottom(), c);
        mesh.colored_vertex(strip.left_bottom(), d);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
        // The arrow, when the side is long enough to hold it and it shows whole: an area mostly
        // scrolled out of the page around it would show half an arrow at the page's edge.
        if across < CUE_ARROW + 2.0 * CUE_INSET || depth < CUE_ARROW + 2.0 * CUE_INSET {
            continue;
        }
        let button = cue_arrow(rect, side);
        if !rect.intersect(ui.clip_rect()).contains_rect(button) {
            continue;
        }
        let centre = button.center();
        let response = ui
            .interact(
                button,
                output.id.with(("scroll-cue", side as u8)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hovered = response.hovered();
        painter.circle(
            centre,
            CUE_ARROW / 2.0,
            if hovered {
                palette.hover
            } else {
                palette.raised
            },
            // An accent ring, so the arrow stands out on a dark page (seen on archvillain,
            // 2026-12-12: a border-coloured ring was dim).
            Stroke::new(1.5_f32, palette.accent.gamma_multiply(0.8)),
        );
        // A triangle pointing out of the area, toward what is hidden.
        let out = -inward;
        let side_way = egui::vec2(-out.y, out.x);
        let tip = centre + out * 4.5;
        let base = centre - out * 3.0;
        painter.add(egui::Shape::convex_polygon(
            vec![tip, base + side_way * 5.0, base - side_way * 5.0],
            if hovered {
                palette.accent
            } else {
                palette.text
            },
            Stroke::NONE,
        ));
        if response.clicked() {
            let page = (depth * 0.85).max(20.0);
            let content = output.content_size;
            match side {
                Side::Top => state.offset.y = (state.offset.y - page).max(0.0),
                Side::Bottom => {
                    state.offset.y = (state.offset.y + page).min(content.y - rect.height());
                }
                Side::Left => state.offset.x = (state.offset.x - page).max(0.0),
                Side::Right => {
                    state.offset.x = (state.offset.x + page).min(content.x - rect.width());
                }
            }
            moved = true;
            keep_open_after_click(ui);
        }
    }
    if moved {
        state.store(ui.ctx(), output.id);
        ui.ctx().request_repaint();
    }
}

/// An arrow in a dropdown list or a menu is a click inside it, and egui closes such a list
/// on any click once the pass is over (owner 2026-12-13: the arrow of the Lobby's deck list
/// closed the list, nothing picked). The list is the popup of the arrow's layer; it opens
/// again at the start of the next pass ([`note_pass`]), where it was.
fn keep_open_after_click(ui: &egui::Ui) {
    let popup = ui.layer_id().id;
    let context = ui.ctx();
    if egui::Popup::is_id_open(context, popup) {
        let at = egui::Popup::position_of_id(context, popup);
        context.data_mut(|data| data.insert_temp(egui::Id::new(CUE_KEEP_OPEN), (popup, at)));
    }
}

/// The popup a scroll arrow was clicked in, and where it was, for [`note_pass`] to open again.
const CUE_KEEP_OPEN: &str = "scroll-cue-keep-open";

/// The setting key of [`Appearance`].
pub const APPEARANCE_SETTING: &str = "appearance";

/// How the client looks, saved on this device.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    /// The interface size, 1.0 for 100 %.
    pub scale: f32,
    /// Seconds the pointer rests before a card's text or another tooltip shows.
    pub tooltip_delay: f32,
    pub table: TableColour,
    /// Whether card pictures are downloaded from the picture source; off, only pictures
    /// already cached or saved show, and the rest keep their text tiles.
    pub download_pictures: bool,
    /// Whether a card's text says when its picture is missing, and which printing it is, as
    /// the stock client's "Display image path for missing images" (off by default there).
    pub show_missing_pictures: bool,
    /// How much the table moves, and how fast.
    pub effects: crate::effects::Effects,
    /// Animation speed in percent, 50 to 150.
    pub effects_speed: u16,
    /// Battlefield cards as their art with the name, for crowded boards.
    pub compact_cards: bool,
    /// The size the window opens at, as last chosen in Preferences.
    pub window: WindowSize,
    /// Lay the client out as in a Full HD window and scale that to the window, so a smaller
    /// window shows the same, smaller and still sharp, down to the size the standard window
    /// shows it at; the interface size applies on top.
    pub fit_window: bool,
    /// The stock client's size sliders, each area's own.
    pub sizes: crate::sizes::Sizes,
    /// Non-land permanents in the creatures' row, as stock's "Put non-land permanents in same
    /// row as creatures"; off, they take a row of their own.
    pub nonland_same_row: bool,
    /// Players' names always beside their avatars; off, only while the pointer is on the
    /// avatar, as stock's "Show player names on avatar permanently".
    pub player_names_always: bool,
    /// The life total drawn over each avatar too, as stock's "Display life on avatar image".
    pub life_on_avatar: bool,
    /// Whether a card delay of 0 means off, as since 0.2.0-rc.12; before, 0 meant at once.
    /// Missing from older saves, which read it as false.
    #[serde(default)]
    pub zero_delay_is_off: bool,
}

/// Window sizes offered in Preferences: the client's own size, half again as big, and the
/// two common screen sizes above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowSize {
    #[default]
    Standard,
    Larger,
    FullHd,
    Qhd,
}

/// Puts the window at `size`: maximized when that size fills the screen (a window as big as
/// the screen doesn't fit beside its title bar and the taskbar), else restored to it.
pub fn resize_window(context: &egui::Context, size: WindowSize) {
    let (pixels_per_point, screen) = screen(context);
    let wanted = size.logical(pixels_per_point);
    if screen.is_some_and(|screen| wanted.x >= screen.x - 1.0 || wanted.y >= screen.y - 1.0) {
        context.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
    } else {
        // A maximized window keeps its size until it is restored.
        context.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
        let zoom = context.zoom_factor();
        context.send_viewport_cmd(egui::ViewportCommand::InnerSize(inner_size_points(
            wanted, zoom,
        )));
        // The system grows a window from its top left corner, so the client's Full HD opened at
        // (338, 338) on a 2560 × 1440 screen ran past its bottom: it keeps its centre instead.
        let frame = context.input(|input| {
            let viewport = input.viewport();
            viewport.outer_rect.zip(viewport.inner_rect)
        });
        if settled(context)
            && let Some((outer, inner)) = frame
        {
            let outer = egui::Rect::from_min_size(
                (outer.min.to_vec2() * zoom).to_pos2(),
                outer.size() * zoom,
            );
            let size = wanted + (outer.size() - inner.size() * zoom);
            let at = placed(outer, size, screen);
            context.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                (at.to_vec2() / zoom.max(0.1)).to_pos2(),
            ));
        }
    }
}

/// Whether the screen is known and the window's place and the screen's size, which egui reads
/// in the zoom of an earlier pass, are in this pass's points. Not on the first passes: before
/// the window is measured egui stands in a 10,000-pixel screen, Fit to window zooms 4 times for
/// it, and the window's place is still in the points of zoom 1 (seen on Windows: Full HD then
/// went to (1488, 1188), off a 2560 × 1440 screen). Where the system gives the window's place
/// (Windows, X11), its size must match the screen this pass lays out; where it doesn't
/// (Wayland), the zoom must not have changed since the last pass. Needs [`note_pass`] at the
/// start of each pass.
pub fn settled(context: &egui::Context) -> bool {
    let steady = context.data(|data| data.get_temp::<bool>(egui::Id::new(ZOOM_STEADY)));
    context.input(|input| {
        let viewport = input.viewport();
        let content = input.content_rect().size();
        let measured = content.max_elem() * input.pixels_per_point() < 9_000.0;
        let same_points = match viewport.inner_rect {
            Some(inner) => (inner.size() - content).length() < 1.0,
            None => steady == Some(true),
        };
        viewport.native_pixels_per_point.is_some()
            && viewport.monitor_size.is_some()
            && measured
            && same_points
    })
}

/// Where a window now at `outer` goes when it becomes `size` (frame included), all in logical
/// pixels: centred where it was, and on a window on the main screen, which starts at the
/// desktop's corner on Windows and X11 and is `screen` big, kept whole on it. Off the main
/// screen, where the screen's corner isn't known, it only keeps its centre.
fn placed(outer: egui::Rect, size: egui::Vec2, screen: Option<egui::Vec2>) -> egui::Pos2 {
    let centred = outer.center() - size / 2.0;
    match screen {
        Some(screen)
            if outer.min.x >= 0.0
                && outer.min.y >= 0.0
                && outer.min.x < screen.x
                && outer.min.y < screen.y =>
        {
            let room = (screen - size).max(egui::Vec2::ZERO);
            egui::pos2(centred.x.clamp(0.0, room.x), centred.y.clamp(0.0, room.y))
        }
        _ => centred,
    }
}

/// A window size in the system's logical pixels as the points egui's InnerSize takes: egui
/// multiplies them by the zoom (the interface size times Fit to window), so they are divided by
/// it here. Sent as logical pixels, a zoom below 1 shrank the window, Fit to window then shrank
/// the zoom with it, and every change of size shrank the window again.
fn inner_size_points(logical: egui::Vec2, zoom: f32) -> egui::Vec2 {
    logical / zoom.max(0.1)
}

/// The screen's pixels to a logical pixel, and its size in logical pixels when known.
pub fn screen(context: &egui::Context) -> (f32, Option<egui::Vec2>) {
    let zoom = context.zoom_factor();
    context.input(|input| {
        let viewport = input.viewport();
        (
            viewport.native_pixels_per_point.unwrap_or(1.0),
            // egui gives it in its own points, which the interface size scales.
            viewport.monitor_size.map(|size| size * zoom),
        )
    })
}

impl WindowSize {
    /// Whether the window can take this size on a screen of `screen` logical pixels.
    pub fn fits(self, pixels_per_point: f32, screen: Option<egui::Vec2>) -> bool {
        let wanted = self.logical(pixels_per_point);
        screen.is_none_or(|screen| wanted.x <= screen.x + 1.0 && wanted.y <= screen.y + 1.0)
    }

    pub const ALL: [Self; 4] = [Self::Standard, Self::Larger, Self::FullHd, Self::Qhd];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Larger => "1.5 ×",
            Self::FullHd => "Full HD",
            Self::Qhd => "QHD",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Standard => "1120 × 760, the size the client first opens at",
            Self::Larger => "1680 × 1140, half again as big",
            Self::FullHd => "1920 × 1080 screen pixels",
            Self::Qhd => "2560 × 1440 screen pixels",
        }
    }

    /// The window's inner size in the system's logical pixels, on a screen that shows
    /// `pixels_per_point` pixels to one: Standard and 1.5 × grow with the system's scaling as the
    /// rest of the client does, Full HD and QHD are screen pixels.
    pub fn logical(self, pixels_per_point: f32) -> egui::Vec2 {
        let pixels_per_point = pixels_per_point.max(0.5);
        match self {
            Self::Standard => egui::vec2(1120.0, 760.0),
            Self::Larger => egui::vec2(1680.0, 1140.0),
            Self::FullHd => egui::vec2(1920.0, 1080.0) / pixels_per_point,
            Self::Qhd => egui::vec2(2560.0, 1440.0) / pixels_per_point,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            scale: 1.0,
            tooltip_delay: DEFAULT_CARD_DELAY,
            table: TableColour::Emerald,
            download_pictures: true,
            show_missing_pictures: false,
            effects: crate::effects::Effects::System,
            effects_speed: 100,
            compact_cards: false,
            window: WindowSize::Standard,
            fit_window: false,
            sizes: crate::sizes::Sizes::default(),
            nonland_same_row: true,
            player_names_always: true,
            life_on_avatar: true,
            zero_delay_is_off: true,
        }
    }
}

/// The shortest card delay above 0, which a 0 saved before 0 meant off becomes.
pub const SHORTEST_CARD_DELAY: f32 = 0.01;

impl Appearance {
    /// A saved appearance as this version reads it: a card delay of 0 saved when 0 meant "at
    /// once" stays at once rather than turning the card pop-ups off.
    pub fn upgraded(mut self) -> Self {
        if !self.zero_delay_is_off {
            if self.tooltip_delay <= 0.0 {
                self.tooltip_delay = SHORTEST_CARD_DELAY;
            }
            self.zero_delay_is_off = true;
        }
        self
    }
}

/// The card pop-up delay new players start with, as stock's 300 ms.
pub const DEFAULT_CARD_DELAY: f32 = 0.3;

/// The longest card pop-up delay, as stock's 5,000 ms.
pub const LONGEST_CARD_DELAY: f32 = 5.0;

/// The card pop-up delay in use, in milliseconds; 0 when card pop-ups are off.
static CARD_DELAY_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(300);

/// A card's pop-up on a response, after the card delay, and none while card pop-ups are off.
pub trait CardPopup {
    fn card_popup(self, add_contents: impl FnOnce(&mut egui::Ui)) -> Self;
    fn card_popup_at_pointer(self, add_contents: impl FnOnce(&mut egui::Ui)) -> Self;
}

impl CardPopup for egui::Response {
    fn card_popup(self, add_contents: impl FnOnce(&mut egui::Ui)) -> Self {
        if card_delay().is_some() {
            self.on_hover_ui(add_contents)
        } else {
            self
        }
    }

    fn card_popup_at_pointer(self, add_contents: impl FnOnce(&mut egui::Ui)) -> Self {
        if card_delay().is_some() {
            self.on_hover_ui_at_pointer(add_contents)
        } else {
            self
        }
    }
}

/// How long the pointer rests on a card before its pop-up shows, or `None` when pop-ups are
/// off: a delay of 0, as in stock, where 0 turns card tooltips off.
pub fn card_delay() -> Option<f32> {
    match CARD_DELAY_MS.load(Ordering::Relaxed) {
        0 => None,
        millis => Some(millis as f32 / 1000.0),
    }
}

impl Appearance {
    pub const SCALES: std::ops::RangeInclusive<f32> = 0.7..=2.0;
}

fn widget(fill: Color32, stroke: Stroke, text: Color32, expansion: f32) -> WidgetVisuals {
    WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: stroke,
        corner_radius: CornerRadius::same(8),
        fg_stroke: Stroke::new(1.0_f32, text),
        expansion,
    }
}

/// The widgets' colours for a palette.
pub fn visuals(palette: &Palette) -> egui::Visuals {
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = palette.background;
    visuals.window_fill = palette.surface;
    visuals.extreme_bg_color = palette.input;
    visuals.faint_bg_color = palette.faint;
    visuals.code_bg_color = palette.raised;
    visuals.weak_text_color = Some(palette.muted);
    visuals.window_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_shadow = Shadow {
        offset: [0, 14],
        blur: 40,
        spread: 0,
        color: Color32::from_black_alpha(palette.shadow),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 26,
        spread: 0,
        color: Color32::from_black_alpha(palette.shadow.saturating_sub(20)),
    };
    visuals.selection.bg_fill = palette.selection;
    visuals.selection.stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.hyperlink_color = palette.accent;
    visuals.error_fg_color = palette.danger;
    visuals.warn_fg_color = palette.warning;
    let strong = if palette.dark {
        Color32::WHITE
    } else {
        palette.text
    };
    visuals.widgets.noninteractive = widget(
        palette.surface,
        Stroke::new(1.0_f32, palette.border),
        palette.text,
        0.0,
    );
    visuals.widgets.inactive = widget(
        palette.raised,
        Stroke::new(1.0_f32, palette.border),
        palette.text,
        0.0,
    );
    visuals.widgets.hovered = widget(
        palette.hover,
        Stroke::new(1.0_f32, palette.accent.gamma_multiply(0.55)),
        strong,
        1.0,
    );
    // egui draws headings and strong text in the pressed widget's text colour, so the light
    // theme presses into a pale accent with dark text.
    visuals.widgets.active = if palette.dark {
        widget(
            palette.accent_deep,
            Stroke::new(1.0_f32, palette.accent),
            Color32::WHITE,
            1.0,
        )
    } else {
        widget(
            palette.selection,
            Stroke::new(1.0_f32, palette.accent),
            palette.text,
            1.0,
        )
    };
    visuals.widgets.open = widget(
        palette.hover,
        Stroke::new(1.0_f32, palette.border),
        palette.text,
        0.0,
    );
    visuals
}

fn style(palette: &Palette, appearance: &Appearance) -> egui::Style {
    let mut style = egui::Style {
        visuals: visuals(palette),
        ..egui::Style::default()
    };
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.window_margin = Margin::same(18);
    // Thin bars with room kept for them, so content stops a little short of the bar instead
    // of running under it to the last letter. They show whenever there is more to scroll,
    // without the pointer over them: a list that scrolls must look it (the owner, 2026-12-12).
    style.spacing.scroll = egui::style::ScrollStyle {
        floating_allocated_width: 14.0,
        dormant_handle_opacity: 0.6,
        dormant_background_opacity: 0.25,
        ..egui::style::ScrollStyle::floating()
    };
    style.animation_time = 0.18;
    // Tooltips show after the card delay, so they don't flicker over the board; with card
    // pop-ups off, the other tooltips keep the delay new players start with.
    let delay = appearance.tooltip_delay.clamp(0.0, LONGEST_CARD_DELAY);
    style.interaction.tooltip_delay = if delay > 0.0 {
        delay
    } else {
        DEFAULT_CARD_DELAY
    };
    style.text_styles = crate::sizes::text_styles(crate::sizes::factor(crate::sizes::Area::Text));
    style
}

/// Installs both themes, the chosen one, the interface size and the tooltip delay.
pub fn apply(context: &egui::Context, appearance: &Appearance) {
    TABLE_COLOUR.store(appearance.table.index(), Ordering::Relaxed);
    crate::effects::set(appearance.effects, appearance.effects_speed);
    crate::board::set_compact(appearance.compact_cards);
    crate::board::set_seat_look(crate::board::SeatLook {
        nonland_same_row: appearance.nonland_same_row,
        names_always: appearance.player_names_always,
        life_on_avatar: appearance.life_on_avatar,
    });
    crate::sizes::set(&appearance.sizes);
    let delay = appearance.tooltip_delay.clamp(0.0, LONGEST_CARD_DELAY);
    CARD_DELAY_MS.store((delay * 1000.0).round() as u32, Ordering::Relaxed);
    context.set_style_of(egui::Theme::Dark, style(&DARK, appearance));
    context.set_style_of(egui::Theme::Light, style(&LIGHT, appearance));
    context.set_theme(match appearance.theme {
        ThemeChoice::Dark => egui::ThemePreference::Dark,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::System => egui::ThemePreference::System,
    });
    let game = context
        .data(|data| data.get_temp(egui::Id::new(GAME_SHOWN)))
        .unwrap_or(false);
    set_zoom(context, appearance, game);
    follow(context);
}

/// The window size Fit to window lays the client out for, in logical pixels.
const FIT_SIZE: egui::Vec2 = egui::vec2(1920.0, 1080.0);
/// The least room a game gets, in points: both seats with their whole sidebars, your dock and
/// the right column, as a 1120 × 760 window shows them at 100 %. A smaller window, or an
/// interface size that leaves less, shows a game smaller to fit.
pub const GAME_ROOM: egui::Vec2 = egui::vec2(1120.0, 760.0);
/// The least room any screen gets, in points: the window's least size at 100 %, which the
/// screens rearrange to. A larger interface size in a window too small for it shows only as
/// large as leaves this room (the owner's choice, 2026-12-07: at 200 % in a 760 × 560 window
/// the tabs had run off the bar and the deck editor out of the window).
pub const SCREEN_ROOM: egui::Vec2 = egui::vec2(760.0, 560.0);
/// Where the zoom last set by the client is kept, so a change by Ctrl and + or − shows.
const APPLIED_ZOOM: &str = "applied-zoom";
/// Whether the last frame showed a game, so the theme applied between frames keeps its zoom.
const GAME_SHOWN: &str = "zoom-for-a-game";

/// The window in logical pixels, from this frame's own points and pixels, so a zoom just set
/// doesn't skew it.
fn window_pixels(context: &egui::Context) -> egui::Vec2 {
    context.input(|input| {
        let native = input.viewport().native_pixels_per_point.unwrap_or(1.0);
        input.content_rect().size() * input.pixels_per_point() / native
    })
}

/// How much Fit to window scales the client in the window now (see [`fit_in`]); 1 when it is
/// off.
pub fn fit_factor(context: &egui::Context, appearance: &Appearance) -> f32 {
    if !appearance.fit_window {
        return 1.0;
    }
    fit_in(window_pixels(context))
}

/// How much Fit to window scales the client in a window of `window` logical pixels: the window
/// over Full HD in the tighter direction, but never less than in the client's standard window,
/// 1120 × 760. A smaller window keeps that size and its screens rearrange to it, as without
/// Fit to window, rather than show the Full HD screen too small to read (the owner's choice,
/// 2026-12-07: at 760 × 560 it had shown at 40 %).
fn fit_in(window: egui::Vec2) -> f32 {
    let tighter = |size: egui::Vec2| (size.x / FIT_SIZE.x).min(size.y / FIT_SIZE.y);
    let least = tighter(WindowSize::Standard.logical(1.0));
    tighter(window).clamp(least, 4.0)
}

/// The zoom the client is shown at: the interface size, scaled by Fit to window, and never so
/// large that the window holds less than [`SCREEN_ROOM`], or for a game [`GAME_ROOM`].
pub fn zoom(context: &egui::Context, appearance: &Appearance, game: bool) -> f32 {
    let scale = appearance
        .scale
        .clamp(*Appearance::SCALES.start(), *Appearance::SCALES.end());
    zoom_in(
        window_pixels(context),
        scale * fit_factor(context, appearance),
        game,
    )
}

/// [`zoom`] for a window of `window` logical pixels and a wished-for zoom.
fn zoom_in(window: egui::Vec2, wished: f32, game: bool) -> f32 {
    let least = if game { GAME_ROOM } else { SCREEN_ROOM };
    let room = (window.x / least.x).min(window.y / least.y);
    wished.min(room).clamp(0.3, 5.0)
}

/// Sets the zoom from the interface size, Fit to window and whether a game shows; called
/// every frame, as the window may have been resized. A frame drawn at a zoom about to change
/// is redone at the new one rather than shown.
pub fn set_zoom(context: &egui::Context, appearance: &Appearance, game: bool) {
    let zoom = zoom(context, appearance, game);
    if (context.zoom_factor() - zoom).abs() > 0.001 {
        context.set_zoom_factor(zoom);
        context.request_discard("the zoom changed");
    }
    context.data_mut(|data| {
        data.insert_temp(egui::Id::new(APPLIED_ZOOM), zoom);
        data.insert_temp(egui::Id::new(GAME_SHOWN), game);
    });
}

/// The interface size after Ctrl and + or − changed the zoom since the client last set it,
/// none when they didn't. Ctrl and 0 returns to 100 %. Called at the start of every frame.
pub fn keyboard_scale(context: &egui::Context, appearance: &Appearance) -> Option<f32> {
    // egui takes the keys at the end of the frame they come in, so their zoom shows in the
    // next. Which key it was is noted here for that frame: a step of + or − can land on 100 %
    // too (Codex, 2026-12-07: + from 87.5 % in a small window had been taken for Ctrl and 0).
    let id = egui::Id::new(RESET_KEYED);
    let reset = context
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false);
    let reset_now = context.input(|input| {
        let shortcut = egui::gui_zoom::kb_shortcuts::ZOOM_RESET;
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key { key, modifiers, pressed: true, .. }
                    if *key == shortcut.logical_key && modifiers.matches_logically(shortcut.modifiers)
            )
        })
    });
    context.data_mut(|data| data.insert_temp(id, reset_now));
    if reset_now {
        // Where the zoom already is 100 %, egui doesn't draw again for the key: the next frame
        // must come now, not at the next input.
        context.request_repaint();
    }
    let applied: f32 = context.data(|data| data.get_temp(egui::Id::new(APPLIED_ZOOM)))?;
    keyed_scale(
        appearance.scale,
        applied,
        context.zoom_factor(),
        fit_factor(context, appearance),
        reset,
    )
}

/// Whether Ctrl and 0 came in the last frame.
const RESET_KEYED: &str = "zoom-reset-keyed";

/// [`keyboard_scale`] from the interface size, the zoom the client set, the zoom after the
/// keys, Fit to window's factor and whether the keys were Ctrl and 0 (100 %, even where the
/// zoom already was 100 %). A game shown smaller than the size to have its room shrinks from
/// the size it shows at, and a step up doesn't lower the size.
fn keyed_scale(scale: f32, applied: f32, zoom: f32, fit: f32, reset: bool) -> Option<f32> {
    if reset {
        return Some(1.0);
    }
    if (zoom - applied).abs() <= 0.001 {
        return None;
    }
    // The interface size the new zoom stands for.
    let keyed = zoom / fit;
    let scale = if zoom > applied {
        scale.max(keyed)
    } else {
        scale.min(keyed)
    };
    Some(
        ((scale * 100.0).round() / 100.0)
            .clamp(*Appearance::SCALES.start(), *Appearance::SCALES.end()),
    )
}

/// Points [`palette`] at the theme egui shows this frame, which can follow the system.
pub fn follow(context: &egui::Context) {
    LIGHT_IN_USE.store(context.theme() == egui::Theme::Light, Ordering::Relaxed);
}

/// Notes this pass's zoom, at the start of each: egui reads the window's place and the screen's
/// size before a pass, in the zoom it had, so they are in this pass's points only when the zoom
/// hasn't just changed ([`settled`]).
pub fn note_pass(context: &egui::Context) {
    let key = egui::Id::new(CUE_KEEP_OPEN);
    let reopen = context.data_mut(|data| {
        let kept = data.get_temp::<(egui::Id, Option<egui::Pos2>)>(key);
        data.remove::<(egui::Id, Option<egui::Pos2>)>(key);
        kept
    });
    if let Some((popup, at)) = reopen
        && !egui::Popup::is_any_open(context)
    {
        // egui's own way to open a popup where it was: a right-click menu keeps its place.
        #[expect(
            deprecated,
            reason = "egui 0.33 has no other call that keeps the place"
        )]
        context.memory_mut(|memory| memory.open_popup_at(popup, at));
    }
    let zoom = context.zoom_factor();
    let id = egui::Id::new(ZOOM_LAST_PASS);
    let steady = context.data_mut(|data| {
        let before = data.get_temp::<f32>(id);
        data.insert_temp(id, zoom);
        before == Some(zoom)
    });
    context.data_mut(|data| data.insert_temp(egui::Id::new(ZOOM_STEADY), steady));
}

/// Whether [`set_zoom`] has just set a zoom that takes effect on the next pass.
pub fn zoom_changing(context: &egui::Context) -> bool {
    context
        .data(|data| data.get_temp::<f32>(egui::Id::new(APPLIED_ZOOM)))
        .is_some_and(|applied| (context.zoom_factor() - applied).abs() > 0.001)
}

/// The zoom of the last pass, and whether this pass has the same.
const ZOOM_LAST_PASS: &str = "zoom-last-pass";
const ZOOM_STEADY: &str = "zoom-steady";

/// Gives a part of the screen the dark theme, as the game table has in either theme.
pub fn use_dark(ui: &mut egui::Ui) {
    if !ui.visuals().dark_mode || ui.visuals().panel_fill != DARK.background {
        *ui.visuals_mut() = visuals(&DARK);
    }
}

/// The fewest tiles a row holds: below it, tiles shrink rather than wrap (the owner's rule,
/// 2026-12-07: "it tiles up and wraps when needed to min of 4 per row").
pub const LEAST_ACROSS: usize = 4;

/// Tiles of one size in rows, as the Card catalogue lays out its cards: as many to a row as
/// fit at `width`, `gap` apart, each row under the last; where fewer than `least` would fit,
/// `least` to a row, narrower. `add` draws tile `index` in a column of the width it is given.
/// (`horizontal_wrapped` can't do this with columns: egui wraps a row only for space asked for
/// up front, so a column, whose size it learns after placing it, never wraps.)
pub fn tile_grid(
    ui: &mut egui::Ui,
    width: f32,
    gap: f32,
    least: usize,
    count: usize,
    add: impl FnMut(&mut egui::Ui, usize, f32),
) {
    // egui gives the contents of an area that scrolls sideways its visible width too.
    let (across, width) = tile_layout(ui.available_width(), width, gap, least);
    tile_grid_across(ui, across, width, gap, count, add);
}

/// Tiles `across` to a row, each `width` wide and `gap` apart.
pub fn tile_grid_across(
    ui: &mut egui::Ui,
    across: usize,
    width: f32,
    gap: f32,
    count: usize,
    mut add: impl FnMut(&mut egui::Ui, usize, f32),
) {
    let across = across.max(1);
    // The gap between tiles only; inside a tile, the spacing it was given.
    let inside = ui.spacing().item_spacing;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        for start in (0..count).step_by(across) {
            ui.horizontal_top(|ui| {
                for index in start..(start + across).min(count) {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = inside;
                        ui.set_width(width);
                        add(ui, index, width);
                    });
                }
            });
        }
    });
}

/// A count and its noun, singular for one: "1 card", "2 cards".
pub fn counted(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", noun(count, one, many))
}

/// The noun for a count: singular for one. For counts written some other way, as with
/// thousands grouped.
pub fn noun<'a>(count: u64, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 { one } else { many }
}

/// How many tiles go to a row of `room`, and how wide each is: as many as fit at `width`,
/// `gap` apart, and never fewer than `least`, narrowed to fit.
pub fn tile_layout(room: f32, width: f32, gap: f32, least: usize) -> (usize, f32) {
    let least = least.max(1);
    let width = width.max(1.0);
    // A point kept back: egui rounds each tile's width, and at a zoom such as Fit to window's
    // the rounded tiles of a row summed to a point more than the room (seen at 70 %, 2026-12-13).
    let room = if room.is_finite() {
        (room - 1.0).max(0.0)
    } else {
        0.0
    };
    let fit = ((room + gap) / (width + gap)).floor().max(0.0) as usize;
    if fit >= least {
        (fit, width)
    } else {
        let narrowed = (room - gap * (least - 1) as f32) / least as f32;
        (least, narrowed.clamp(1.0, width))
    }
}

/// In a row that wraps, starts the next row unless a button reading `text` still fits in this
/// one. egui wraps a row only for a widget it can measure first; a button inside a nested
/// area (one that enables or disables it, a menu's) squeezes into what is left of the row
/// instead, a letter a line.
pub fn wrap_before_button(ui: &mut egui::Ui, text: &str) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let width = galley.size().x + 2.0 * ui.spacing().button_padding.x;
    let row_started = ui.cursor().left() > ui.max_rect().left() + 0.5;
    if row_started && ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
}

/// In a row that wraps, keeps what `add` draws (a label and its field, say) on one row: the
/// whole moves to the next row when it doesn't fit, as one button would. egui wraps a row only
/// for one widget it can measure first, so a label and the field after it otherwise part, the
/// label ending one row and its field starting the next. The width is measured with the whole
/// row's room the first time (that frame is drawn again before it shows), then given with a
/// point to spare: a whole that fills it may have been squeezed (a text field takes only the
/// room there is), so it is measured again. A whole wider than a row gets the row. For rows
/// of a finite width: in a sideways-scrolling area the first measure would ask for all of it.
pub fn together<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = ui.next_auto_id().with("together-width");
    let row = ui.max_rect().width();
    let known: Option<f32> = ui.ctx().data(|data| data.get_temp(id));
    let width = known.map_or(row, |width| width + 1.0).min(row);
    let height = ui.spacing().interact_size.y;
    let shown = ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        add,
    );
    let measured = shown.response.rect.width();
    let squeezed = width < row && measured >= width - 0.5;
    if known.is_none() || squeezed {
        ui.ctx().request_discard("a row's parts are measured");
        // egui refuses a discard on a frame already drawn again; the next frame then shows the
        // measured row rather than waiting for input.
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|data| {
        if squeezed {
            data.remove::<f32>(id);
        } else {
            data.insert_temp(id, measured);
        }
    });
    shown.inner
}

/// Text in several styles as one label, wrapping to the room as any label does. Labels side
/// by side in a wrapping row can't: one starting part way along a row reaches back past the
/// row's start as it wraps.
pub fn joined_label(
    ui: &mut egui::Ui,
    parts: impl IntoIterator<Item = RichText>,
) -> egui::Response {
    let mut job = egui::text::LayoutJob::default();
    for part in parts {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    ui.add(egui::Label::new(job).wrap())
}

/// A small rounded label, such as a status or a count.
pub fn pill(ui: &mut egui::Ui, text: impl Into<String>, color: Color32) -> egui::Response {
    // One widget of its own size, so a wrapping row moves the whole pill to the next line
    // instead of squeezing its text.
    let galley = egui::WidgetText::from(RichText::new(text).small().color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let margin = egui::vec2(9.0, 2.0);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + 2.0 * margin, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            rect.height() / 2.0,
            color.gamma_multiply(0.16),
            Stroke::new(1.0_f32, color.gamma_multiply(0.5)),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + margin, galley, color);
    }
    response
}

/// The width [`pill`] takes for `text`.
pub fn pill_width(ui: &egui::Ui, text: &str) -> f32 {
    let galley = egui::WidgetText::from(RichText::new(text).small()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    galley.size().x + 18.0
}

/// `text` cut with "…" to the longest start whose [`pill`] fits `width`; the whole text when
/// it fits.
pub fn pill_fitting(ui: &egui::Ui, text: &str, width: f32) -> String {
    if pill_width(ui, text) <= width {
        return text.to_owned();
    }
    let characters: Vec<char> = text.chars().collect();
    // The longest start that fits, found by halving.
    let (mut low, mut high) = (0, characters.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        let cut: String = characters[..middle].iter().collect();
        if pill_width(ui, &format!("{}…", cut.trim_end())) <= width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let cut: String = characters[..low].iter().collect();
    format!("{}…", cut.trim_end())
}

/// The emphasised button for the main action on a row or form.
pub fn primary(text: &str) -> egui::Button<'_> {
    let palette = palette();
    egui::Button::new(RichText::new(text).strong().color(palette.on_accent)).fill(palette.accent)
}

pub fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel =
        |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color32::from_rgba_unmultiplied(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
        channel(from.a(), to.a()),
    )
}

/// The table surface: a soft radial glow that darkens toward the edges, like baize under light.
pub fn paint_felt(painter: &egui::Painter, rect: egui::Rect) {
    const COLUMNS: usize = 16;
    let colour = TableColour::ALL
        .get(usize::from(TABLE_COLOUR.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default();
    let (center, edge) = colour.felt();
    const ROWS: usize = 10;
    let mut mesh = Mesh::default();
    for row in 0..=ROWS {
        for column in 0..=COLUMNS {
            let (u, v) = (column as f32 / COLUMNS as f32, row as f32 / ROWS as f32);
            let distance = ((u - 0.5) * 2.0).hypot((v - 0.42) * 2.2).min(1.0);
            let shade = distance * distance * (3.0 - 2.0 * distance);
            mesh.colored_vertex(
                pos2(
                    rect.left() + u * rect.width(),
                    rect.top() + v * rect.height(),
                ),
                mix(center, edge, shade),
            );
        }
    }
    let width = (COLUMNS + 1) as u32;
    for row in 0..ROWS as u32 {
        for column in 0..COLUMNS as u32 {
            let corner = row * width + column;
            mesh.add_triangle(corner, corner + 1, corner + width);
            mesh.add_triangle(corner + 1, corner + width + 1, corner + width);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Opacity for something that started appearing `elapsed` seconds ago.
pub fn ease_in(elapsed: f64, seconds: f64) -> f32 {
    egui::emath::easing::cubic_out((elapsed / seconds).clamp(0.0, 1.0) as f32)
}

/// The app icon, drawn by `packaging/icons/make_icons.py`: two emerald cards crossed into an
/// X on the dark tile. The packages carry the same picture as .ico and .icns files.
const ICON: &[u8] = include_bytes!("../packaging/icons/xmage-rust-256.png");
const BRAND_MARK: &[u8] = include_bytes!("../packaging/icons/xmage-rust-64.png");

fn bundled_picture(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("the bundled icon is a PNG")
        .into_rgba8()
}

/// The window and taskbar icon.
pub fn app_icon() -> egui::IconData {
    let picture = bundled_picture(ICON);
    egui::IconData {
        width: picture.width(),
        height: picture.height(),
        rgba: picture.into_raw(),
    }
}

/// The icon as a texture for the header's brand mark.
pub fn brand_mark(context: &egui::Context) -> egui::TextureHandle {
    let picture = bundled_picture(BRAND_MARK);
    let size = [picture.width() as usize, picture.height() as usize];
    context.load_texture(
        "brand-mark",
        egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw()),
        SMOOTH,
    )
}

/// A modal dialog with an X in its top-right corner. As far as its caller goes it closes
/// (`should_close`) on the X, on a click beside it (on the dimmed backdrop), or on Escape.
pub struct Dialog<R> {
    pub inner: R,
    closing: bool,
}

impl<R> Dialog<R> {
    pub fn should_close(&self) -> bool {
        self.closing
    }
}

/// Shows a modal dialog with its X; see [`Dialog`].
pub fn modal<R>(
    context: &egui::Context,
    id: egui::Id,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Dialog<R> {
    // A dialog taller than the window scrolls, so its heading and buttons stay in reach. Only
    // such a dialog is put in a scroll area: in one, a dialog sized by its text was held to the
    // width of its first frame, and at a small size rounding wrapped its last word (seen on the
    // Concede dialog at 41 %). Whether it scrolls is kept until its content fits again, which
    // in the scroll area it can't do by being narrower, so it doesn't switch back and forth.
    let room = (context.content_rect().height() - DIALOG_ROOM_TALL).max(0.0);
    let scrolls_id = id.with("scrolls");
    let scrolls = context
        .data(|data| data.get_temp::<bool>(scrolls_id))
        .unwrap_or(false);
    // A dialog scrolls from its top when it starts scrolling, not from where the last one of its
    // id was left: its scroll area wasn't shown in the last pass.
    let pass = context.cumulative_pass_nr();
    let scrolled_id = id.with("scrolled-pass");
    let opening = context
        .data(|data| data.get_temp::<u64>(scrolled_id))
        .is_none_or(|last| last + 1 < pass);
    // A dialog opening is measured afresh, as the first time its id shows: egui otherwise offers
    // its content the size it last had, so a longer message after a short one wrapped to the
    // short one's width (Fable, 2026-12-07).
    let shown_id = id.with("shown-pass");
    let fresh = context
        .data(|data| data.get_temp::<u64>(shown_id))
        .is_none_or(|last| last + 1 < pass);
    context.data_mut(|data| data.insert_temp(shown_id, pass));
    // The contents have the same id in or out of the scroll area, so a list inside keeps its
    // place when the window's size makes the dialog start or stop scrolling (Codex, 2026-12-07).
    let contents = egui::UiBuilder::new().id(id.with("contents"));
    let shown = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).sizing_pass(fresh))
        .show(context, |ui| {
            if scrolls {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(scrolled_id, pass));
                // The scroll bar starts below the X, so a click on its top end doesn't close the
                // dialog.
                let top = ui.available_rect_before_wrap().top();
                let below_x =
                    CLOSE_INSET + CLOSE_SIZE + 2.0 - f32::from(ui.style().spacing.menu_margin.top);
                let bar = egui::Rect::from_x_y_ranges(
                    ui.available_rect_before_wrap().x_range(),
                    (top + below_x)..=(top + room),
                );
                let mut area = egui::ScrollArea::vertical()
                    .scroll_source(SCROLL)
                    .id_salt("dialog")
                    .max_height(room)
                    // An area offers its content only last frame's height: without this the
                    // dialog stayed as short as it first was.
                    .min_scrolled_height(room)
                    .auto_shrink([true, true])
                    .scroll_bar_rect(bar);
                if opening {
                    area = area.vertical_scroll_offset(0.0);
                }
                let output =
                    area.show_cued(ui, |ui| ui.scope_builder(contents, add_contents).inner);
                (output.inner, output.content_size.y)
            } else {
                let inner = ui.scope_builder(contents, add_contents).inner;
                (inner, ui.min_rect().height())
            }
        });
    // Only the topmost dialog has its X: one beneath another would show over the other's
    // backdrop and close from underneath (Fable, 2026-12-07). In the pass a dialog opens over
    // another, egui still counts the lower one as topmost, as it does for the lower one's own
    // buttons; the new one is invisible in that pass, so a click or Escape then is for the
    // dialog on screen.
    let x = shown.is_top_modal && close_x(context, id, shown.response.rect);
    // Asked once: it takes Escape only when this dialog is the topmost.
    let closing = shown.should_close() || x;
    let (inner, height) = shown.inner;
    // Up to CUE_LEAST over, it grows into the room it leaves free instead: scrolling it showed
    // a bar and cut its foot with no arrow, too little to scroll (the layout sweep, the game
    // result with a long message at 1920 × 1440, 2026-12-13).
    let tall = height > room + CUE_LEAST;
    if tall != scrolls {
        context.data_mut(|data| data.insert_temp(scrolls_id, tall));
        context.request_discard("a dialog's height passed the window's");
    }
    Dialog { inner, closing }
}

/// A list's scroll area inside a dialog, `salt` telling it from the dialog's other lists: it
/// starts at its top each time it shows, not where it was left the last time (Codex and Fable,
/// 2026-12-07: the card details opened scrolled down, and so did the Lands set list opened
/// again inside its dialog). It goes below the dialog's heading, clear of the X.
pub fn dialog_scroll_area(ui: &egui::Ui, salt: impl std::hash::Hash) -> egui::ScrollArea {
    let salt = egui::Id::new(salt);
    let shown_id = ui.make_persistent_id(salt).with("shown-pass");
    let pass = ui.ctx().cumulative_pass_nr();
    let fresh = ui.ctx().data_mut(|data| {
        let last = data.get_temp::<u64>(shown_id);
        data.insert_temp(shown_id, pass);
        last.is_none_or(|last| last + 1 < pass)
    });
    let area = egui::ScrollArea::vertical()
        .scroll_source(SCROLL)
        .id_salt(salt);
    if fresh {
        area.vertical_scroll_offset(0.0)
    } else {
        area
    }
}

/// The size of a dialog's close X.
pub(crate) const CLOSE_SIZE: f32 = 22.0;
/// How far the close X sits in from the dialog's top right corner.
const CLOSE_INSET: f32 = 6.0;
/// How much of the window's height a dialog leaves free; a taller one scrolls.
const DIALOG_ROOM_TALL: f32 = 32.0;

/// A dialog's width: `wanted`, or less where the window has less room (a small window at a large
/// interface size), so the dialog stays in the window and its close X in its corner, where the X
/// would otherwise be kept in the window over the dialog's heading.
pub fn dialog_width(ui: &egui::Ui, wanted: f32) -> f32 {
    wanted.min((ui.ctx().content_rect().width() - 64.0).max(0.0))
}

/// A dialog's heading, clear of the close X in its corner: a long one wraps short of it, and
/// room as wide as the X stays at the heading's end, so a dialog its heading sizes is wider
/// than the heading by that much and the X sits in the room.
pub fn dialog_heading(ui: &mut egui::Ui, text: impl Into<egui::RichText>) -> egui::Response {
    ui.horizontal_top(|ui| {
        let room = CLOSE_SIZE + ui.spacing().item_spacing.x;
        let width = (ui.available_width() - room).max(0.0);
        let heading = ui
            .allocate_ui(egui::vec2(width, 0.0), |ui| {
                ui.add(egui::Label::new(text.into().heading()).wrap())
            })
            .inner;
        ui.allocate_exact_size(egui::vec2(CLOSE_SIZE, 0.0), egui::Sense::hover());
        heading
    })
    .inner
}

/// An X in the top-right corner of a dialog or window `frame`; true when clicked.
pub fn close_x(context: &egui::Context, id: egui::Id, frame: egui::Rect) -> bool {
    const SIZE: f32 = CLOSE_SIZE;
    egui::Area::new(id.with("close-x"))
        .order(egui::Order::Tooltip)
        .fixed_pos(frame.right_top() + egui::vec2(-SIZE - CLOSE_INSET, CLOSE_INSET))
        .show(context, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(SIZE, SIZE), egui::Sense::click());
            let hovered = response.hovered();
            if hovered {
                ui.painter()
                    .rect_filled(rect, 5.0_f32, palette().border.gamma_multiply(0.8));
            }
            let colour = if hovered {
                palette().text
            } else {
                palette().muted
            };
            let arm = rect.shrink(6.5);
            let stroke = egui::Stroke::new(1.6_f32, colour);
            ui.painter()
                .line_segment([arm.left_top(), arm.right_bottom()], stroke);
            ui.painter()
                .line_segment([arm.right_top(), arm.left_bottom()], stroke);
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Close (Esc)")
                .clicked()
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ways_an_area_scrolls_are_read() {
        use egui::{ScrollArea, Vec2b};
        for (area, ways) in [
            (ScrollArea::vertical(), Vec2b::new(false, true)),
            (ScrollArea::horizontal(), Vec2b::new(true, false)),
            (ScrollArea::both(), Vec2b::new(true, true)),
            (ScrollArea::neither(), Vec2b::new(false, false)),
            (ScrollArea::vertical().hscroll(true), Vec2b::new(true, true)),
            (ScrollArea::both().vscroll(false), Vec2b::new(true, false)),
        ] {
            assert_eq!(scroll_axes(&area), ways, "{area:?}");
        }
    }

    #[test]
    fn one_of_a_thing_is_singular() {
        // Seen on 2026-12-09 on Windows: "Main deck 1 cards", "1 spells".
        assert_eq!(counted(1, "card", "cards"), "1 card");
        assert_eq!(counted(0, "card", "cards"), "0 cards");
        assert_eq!(counted(60, "card", "cards"), "60 cards");
        // The review of 2026-12-10: the counts written with thousands grouped too.
        assert_eq!(noun(1, "picture", "pictures"), "picture");
        assert_eq!(noun(1_000, "picture", "pictures"), "pictures");
    }

    #[test]
    fn a_card_delay_of_0_saved_before_it_meant_off_stays_at_once() {
        let old: Appearance = serde_json::from_str(r#"{"tooltip_delay":0.0}"#).unwrap();
        assert!(!old.zero_delay_is_off);
        let upgraded = old.upgraded();
        assert_eq!(upgraded.tooltip_delay, SHORTEST_CARD_DELAY);
        assert!(upgraded.zero_delay_is_off);
        // A delay chosen since, 0 included, stays as it is.
        let off = Appearance {
            tooltip_delay: 0.0,
            ..Appearance::default()
        };
        let saved: Appearance =
            serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert_eq!(saved.upgraded().tooltip_delay, 0.0);
        let old: Appearance = serde_json::from_str(r#"{"tooltip_delay":0.7}"#).unwrap();
        assert_eq!(old.upgraded().tooltip_delay, 0.7);
    }

    #[test]
    fn tiles_fill_a_row_and_shrink_rather_than_fall_below_four() {
        // The owner's rule, 2026-12-07: tiles fill each row at their size, and where fewer
        // than four would fit, four narrower ones.
        assert_eq!(tile_layout(1000.0, 150.0, 10.0, LEAST_ACROSS), (6, 150.0));
        assert_eq!(tile_layout(640.0, 150.0, 10.0, LEAST_ACROSS), (4, 150.0));
        let (across, width) = tile_layout(500.0, 150.0, 10.0, LEAST_ACROSS);
        assert_eq!(across, 4);
        // Narrowed to the room less the point kept back for egui's rounding.
        assert!((width * 4.0 + 30.0 - 499.0).abs() < 0.01, "{width}");
        // Never wider than asked, never nothing.
        assert_eq!(tile_layout(0.0, 150.0, 10.0, LEAST_ACROSS).1, 1.0);
        assert_eq!(tile_layout(100.0, 150.0, 10.0, 1), (1, 99.0));
        assert_eq!(tile_layout(f32::NAN, 150.0, 10.0, LEAST_ACROSS), (4, 1.0));
        assert_eq!(
            tile_layout(f32::INFINITY, 150.0, 10.0, LEAST_ACROSS),
            (4, 1.0)
        );
        assert_eq!(tile_layout(100.0, 0.0, 10.0, LEAST_ACROSS), (9, 1.0));
    }

    /// The rectangles of `count` tiles drawn by [`tile_grid`] in a window `window` points wide,
    /// inside an area that scrolls sideways when `sideways`.
    fn grid_in(window: f32, count: usize, sideways: bool) -> (egui::Rect, Vec<egui::Rect>) {
        let context = egui::Context::default();
        let mut tiles = Vec::new();
        let mut panel = egui::Rect::NOTHING;
        for _ in 0..2 {
            tiles.clear();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(window, 900.0),
                )),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel = ui.max_rect();
                    let mut draw = |ui: &mut egui::Ui| {
                        tile_grid(ui, 150.0, 10.0, LEAST_ACROSS, count, |ui, _, width| {
                            let size = egui::vec2(width, width * 1.4);
                            tiles.push(ui.allocate_exact_size(size, egui::Sense::hover()).0);
                        });
                    };
                    if sideways {
                        egui::ScrollArea::both().show(ui, |ui| draw(ui));
                    } else {
                        draw(ui);
                    }
                });
            });
        }
        (panel, tiles)
    }

    /// The rectangle of the text "Import" on a 300-point row that a wide button has mostly
    /// filled, the menu in an area that may disable it, as the deck editor's toolbar has it;
    /// `wrap` puts [`wrap_before_button`] before it.
    fn import_after_a_wide_button(wrap: bool) -> egui::Rect {
        let context = egui::Context::default();
        let mut found = egui::Rect::NOTHING;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(316.0, 300.0),
                )),
                ..Default::default()
            };
            let output = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_sized([260.0, 20.0], egui::Button::new("Saved decks"));
                        if wrap {
                            wrap_before_button(ui, "Import");
                        }
                        ui.add_enabled_ui(true, |ui| {
                            ui.menu_button("Import", |_| {});
                        });
                    });
                });
            });
            for clipped in &output.shapes {
                if let egui::Shape::Text(text) = &clipped.shape
                    && text.galley.text().starts_with('I')
                {
                    found = text.galley.rect.translate(text.pos.to_vec2());
                }
            }
        }
        found
    }

    /// The rectangles of the label "Author" and its 130-point field after a button `button`
    /// points wide, as the deck editor's name row has them, on rows of each width in turn
    /// (three frames each); `keep` draws the two through [`together`].
    fn author_after_a_button(button: f32, widths: &[f32], keep: bool) -> (egui::Rect, egui::Rect) {
        let context = egui::Context::default();
        let mut author = String::new();
        let mut found = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        for &width in widths {
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width + 16.0, 300.0),
                    )),
                    ..Default::default()
                };
                let _ = context.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_sized([button, 20.0], egui::Button::new("Saved decks"));
                            let mut pair = |ui: &mut egui::Ui| {
                                let label = ui.label("Author").rect;
                                let field = ui
                                    .add(
                                        egui::TextEdit::singleline(&mut author)
                                            .desired_width(130.0),
                                    )
                                    .rect;
                                (label, field)
                            };
                            found = if keep { together(ui, pair) } else { pair(ui) };
                        });
                    });
                });
            }
        }
        found
    }

    #[test]
    fn a_label_and_its_field_wrap_as_one() {
        // Seen on 2026-12-08 on a Mac at the smallest window: "Author" ended the deck name's
        // row and its field began the next.
        let (label, field) = author_after_a_button(200.0, &[300.0], false);
        assert!(
            field.top() > label.bottom(),
            "the fault it guards against: {label:?} {field:?}"
        );
        // Alone on its row the field has its own width: 130 points and its margins.
        let whole = field.width();
        let same_row = |(label, field): (egui::Rect, egui::Rect)| {
            (label.center().y - field.center().y).abs() < 4.0 && field.left() > label.right()
        };
        let (label, field) = author_after_a_button(200.0, &[300.0], true);
        assert!(same_row((label, field)), "{label:?} {field:?}");
        assert!(label.left() < 40.0, "on the next row: {label:?}");
        assert!((field.width() - whole).abs() < 0.5, "whole: {field:?}");
        // Room enough again: back beside the button, the field whole.
        let (label, field) = author_after_a_button(200.0, &[300.0, 600.0], true);
        assert!(same_row((label, field)), "{label:?} {field:?}");
        assert!(label.left() > 200.0, "beside the button: {label:?}");
        assert!((field.width() - whole).abs() < 0.5, "whole: {field:?}");
        // A row narrower than the two (a 50-point button, then 150 points) squeezes the field;
        // a wider window gives it back.
        let (_, field) = author_after_a_button(50.0, &[150.0], true);
        assert!(
            field.width() < whole - 5.0,
            "squeezed in the narrow row: {field:?}"
        );
        let (label, field) = author_after_a_button(50.0, &[150.0, 600.0], true);
        assert!(same_row((label, field)), "{label:?} {field:?}");
        assert!(
            (field.width() - whole).abs() < 0.5,
            "whole again: {field:?}"
        );
    }

    #[test]
    fn content_over_its_area_by_a_fraction_hides_the_bar() {
        // The layout sweep, 2026-12-13: pages over by 0.03 to 3 points showed egui's bar with
        // nothing to scroll and no arrow.
        let hidden = |over: f32| -> bool {
            let context = egui::Context::default();
            let mut hidden = false;
            for _ in 0..4 {
                let _ = context.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let key = ui.next_auto_id().with("scroll-rounding");
                        hidden =
                            format!("{:?}", rounding_bar(egui::ScrollArea::vertical(), ui, key))
                                .contains("AlwaysHidden");
                        let _ =
                            egui::ScrollArea::vertical()
                                .max_height(100.0)
                                .show_cued(ui, |ui| {
                                    ui.allocate_exact_size(
                                        egui::vec2(50.0, 100.0 + over),
                                        egui::Sense::hover(),
                                    );
                                });
                    });
                });
            }
            hidden
        };
        assert!(hidden(0.5), "a fraction over is rounding");
        assert!(hidden(2.0), "two points over is spacing");
        assert!(!hidden(5.0), "five points over keeps its bar");
        assert!(!hidden(-5.0), "an area that fits has no bar anyway");
    }

    #[test]
    fn a_menu_button_goes_whole_to_the_next_row() {
        // Seen on 2026-12-07 in the deck editor at 760 points: Import and Export stood a letter
        // a line in the room left of their row.
        let squeezed = import_after_a_wide_button(false);
        assert!(
            squeezed.height() > 25.0,
            "the fault it guards against: {squeezed:?}"
        );
        let wrapped = import_after_a_wide_button(true);
        assert!(wrapped.height() < 25.0, "on one line: {wrapped:?}");
        assert!(
            wrapped.left() < 40.0,
            "at the next row's start: {wrapped:?}"
        );
    }

    #[test]
    fn a_grid_wraps_into_rows_within_the_window() {
        // Found on 2026-12-07: My decks laid every deck in one row, past the window's edge.
        for (window, sideways) in [
            (1200.0, false),
            (700.0, false),
            (420.0, false),
            (700.0, true),
            (420.0, true),
        ] {
            let (panel, tiles) = grid_in(window, 11, sideways);
            assert_eq!(tiles.len(), 11);
            let across = tiles
                .iter()
                .filter(|tile| tile.top() == tiles[0].top())
                .count();
            assert!(across >= LEAST_ACROSS, "{window}: {across} across");
            for (index, tile) in tiles.iter().enumerate() {
                assert!(
                    tile.right() <= panel.right() + 0.5,
                    "{window} {sideways}: tile {index} {tile:?} past {panel:?}"
                );
                // Rows under each other, columns lined up.
                let (row, column) = (index / across, index % across);
                assert_eq!(
                    tile.left(),
                    tiles[column].left(),
                    "{window}: column of {index}"
                );
                if row > 0 {
                    assert!(
                        tile.top() > tiles[index - across].bottom(),
                        "{window}: row of {index}"
                    );
                }
            }
        }
        // A wide window takes more to a row; a narrow one keeps four, narrower.
        let (_, wide) = grid_in(1200.0, 11, false);
        let (_, narrow) = grid_in(420.0, 11, false);
        assert!(
            wide.iter()
                .filter(|tile| tile.top() == wide[0].top())
                .count()
                > LEAST_ACROSS
        );
        assert_eq!(
            narrow
                .iter()
                .filter(|tile| tile.top() == narrow[0].top())
                .count(),
            4
        );
        assert!(narrow[0].width() < 150.0);
    }

    /// Scrolls a long list of buttons part way down, then clicks a button lower in it with the
    /// move and the press in the same frame, as a quick mouse or a remote screen sends them;
    /// returns how far the list moved.
    fn list_shift_on_a_quick_click(source: egui::scroll_area::ScrollSource) -> f32 {
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let frame = |events: Vec<egui::Event>, start: Option<f32>| {
            let mut offset = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    let mut area = egui::ScrollArea::vertical().scroll_source(source);
                    if let Some(start) = start {
                        area = area.vertical_scroll_offset(start);
                    }
                    offset = area
                        .show(ui, |ui| {
                            for row in 0..100 {
                                let _ = ui.button(format!("Row {row}"));
                            }
                        })
                        .state
                        .offset
                        .y;
                });
            });
            offset
        };
        frame(
            vec![egui::Event::PointerMoved(egui::pos2(60.0, 20.0))],
            Some(500.0),
        );
        let before = frame(Vec::new(), None);
        let at = egui::pos2(30.0, 250.0);
        let after = frame(
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            None,
        );
        after - before
    }

    #[test]
    fn a_quick_click_in_a_list_leaves_it_where_it_is() {
        // egui's own default moves the list by the pointer's jump: the bug this guards.
        assert!(list_shift_on_a_quick_click(egui::scroll_area::ScrollSource::ALL).abs() > 100.0);
        assert_eq!(list_shift_on_a_quick_click(SCROLL), 0.0);
    }

    #[test]
    fn a_game_keeps_its_room_and_other_screens_their_size() {
        let small = egui::vec2(1120.0, 780.0);
        // 150 % leaves a game 747 × 520 points: it is shown smaller, with all its room.
        let zoom = zoom_in(small, 1.5, true);
        let room = small / zoom;
        assert!(
            room.x >= GAME_ROOM.x - 0.01 && room.y >= GAME_ROOM.y - 0.01,
            "{room:?}"
        );
        // The width binds first here: 1120 points, the whole window.
        assert!((zoom - 1.0).abs() < 0.001, "{zoom}");
        // The lobby and the other screens keep the size asked for where it leaves them 760 × 560
        // points, and else show as large as leaves them that: 150 % here would leave 747 × 520,
        // so 139 %, the height binding.
        let zoom = zoom_in(small, 1.5, false);
        assert!((zoom - 780.0 / 560.0).abs() < 0.001, "{zoom}");
        assert!((zoom_in(egui::vec2(1680.0, 1140.0), 1.5, false) - 1.5).abs() < 0.001);
        // The owner's case: 200 % in the least window, 760 × 560, shows at 100 %, its screens
        // as at 100 % rather than 380 × 280 points; a game there is smaller still, for its room.
        let least = SCREEN_ROOM;
        assert!((zoom_in(least, 2.0, false) - 1.0).abs() < 0.001);
        let room = least / zoom_in(least, 2.0, false);
        assert!(
            room.x >= SCREEN_ROOM.x - 0.01 && room.y >= SCREEN_ROOM.y - 0.01,
            "{room:?}"
        );
        assert!((zoom_in(least, 2.0, true) - 760.0 / 1120.0).abs() < 0.001);
        // Fit to window's 58 % in that window is below the ceiling and stays.
        assert!((zoom_in(least, 0.583, false) - 0.583).abs() < 0.001);
        // A game in a window with room enough keeps it too, as with Fit to window.
        assert!((zoom_in(egui::vec2(1920.0, 1040.0), 1.0, true) - 1.0).abs() < 0.001);
        assert!((zoom_in(egui::vec2(1920.0, 1040.0), 1.25, true) - 1.25).abs() < 0.001);
        assert!((zoom_in(egui::vec2(3840.0, 2100.0), 0.7 * 2.0, true) - 1.4).abs() < 0.001);
        // 200 % on Full HD is shown as big as a game's room allows.
        let zoom = zoom_in(egui::vec2(1920.0, 1040.0), 2.0, true);
        assert!((zoom - 1040.0 / 760.0).abs() < 0.001, "{zoom}");
    }

    #[test]
    fn ctrl_and_plus_or_minus_step_from_what_shows() {
        // Shown as chosen, a step changes the size by the step.
        assert_eq!(keyed_scale(1.0, 1.0, 1.1, 1.0, false), Some(1.1));
        assert_eq!(keyed_scale(1.0, 0.6, 0.54, 0.6, false), Some(0.9));
        assert_eq!(keyed_scale(1.0, 1.0, 1.0, 1.0, false), None);
        // 150 % in a game shown at 99 % for its room: a step down shows at once,
        assert_eq!(keyed_scale(1.5, 0.99, 0.891, 1.0, false), Some(0.89));
        // and a step up can't grow the game, nor lowers the size.
        assert_eq!(keyed_scale(1.5, 0.99, 1.089, 1.0, false), Some(1.5));
        // Ctrl and 0 returns to 100 %,
        assert_eq!(keyed_scale(1.5, 0.99, 1.0, 1.0, true), Some(1.0));
        // also where the zoom was 100 % already (150 % in a game shown at 100 % for its room).
        assert_eq!(keyed_scale(1.5, 1.0, 1.0, 1.0, true), Some(1.0));
        // A step of + that lands on 100 % is a step up (Codex, 2026-12-07: 150 % with Fit to
        // window in a 760 × 560 window shows at 87.5 %, and + had been taken for Ctrl and 0).
        let fit = fit_in(egui::vec2(760.0, 560.0));
        assert_eq!(keyed_scale(1.5, 1.5 * fit, 1.0, fit, false), Some(1.71));
    }

    #[test]
    fn fit_to_window_shrinks_no_further_than_the_standard_window() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.001;
        // Full HD as it is, and a bigger window larger.
        assert!(close(fit_in(egui::vec2(1920.0, 1080.0)), 1.0));
        assert!(close(fit_in(egui::vec2(2560.0, 1440.0)), 2560.0 / 1920.0));
        // The standard window shows the Full HD screen at 58 %, the tighter side its width,
        let standard = fit_in(egui::vec2(1120.0, 760.0));
        assert!(close(standard, 1120.0 / 1920.0));
        // and a smaller window no smaller (the owner's choice, 2026-12-07: 760 × 560 had shown
        // it at 40 %), nor a short one.
        assert!(close(fit_in(egui::vec2(760.0, 560.0)), standard));
        assert!(close(fit_in(egui::vec2(1920.0, 500.0)), standard));
        // Between the two, it still scales.
        let between = fit_in(egui::vec2(1500.0, 900.0));
        assert!(between > standard && between < 1.0, "{between}");
        // In a window too small for a game at that size, the game still keeps its room.
        let game = zoom_in(
            egui::vec2(560.0, 380.0),
            fit_in(egui::vec2(560.0, 380.0)),
            true,
        );
        assert!(close(game, 0.5), "{game}");
    }

    /// The interface size kept after each frame of a 760 × 560 window at 150 % with Fit to
    /// window, with `keys` pressed in the second frame, as the client's frames run: the keys'
    /// size first, then the zoom.
    fn size_after_keys(keys: egui::Key) -> f32 {
        let context = egui::Context::default();
        let mut appearance = Appearance {
            scale: 1.5,
            fit_window: true,
            ..Appearance::default()
        };
        for frame in 0..4 {
            let events = if frame == 1 {
                vec![egui::Event::Key {
                    key: keys,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }]
            } else {
                Vec::new()
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760.0, 560.0) / context.zoom_factor(),
                )),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                if let Some(scale) = keyboard_scale(ctx, &appearance) {
                    appearance.scale = scale;
                }
                set_zoom(ctx, &appearance, false);
            });
        }
        appearance.scale
    }

    /// The heading's rect, the close X's where egui put it, the dialog's and the window's, for a
    /// dialog of `width` (or sized by its content) whose only line is `heading`, in a window
    /// `window` points wide.
    fn heading_and_close_x(
        heading: &str,
        width: Option<f32>,
        window: f32,
    ) -> (egui::Rect, egui::Rect, egui::Rect, egui::Rect) {
        let context = egui::Context::default();
        let id = egui::Id::new("heading-test");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window, 760.0));
        let mut shown = egui::Rect::NOTHING;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                shown = modal(ctx, id, |ui| {
                    if let Some(width) = width {
                        ui.set_width(dialog_width(ui, width));
                    }
                    dialog_heading(ui, heading).rect
                })
                .inner;
            });
        }
        let (frame, x) = context.memory(|memory| {
            (
                memory.area_rect(id).expect("the dialog shows"),
                memory.area_rect(id.with("close-x")).expect("the X shows"),
            )
        });
        (shown, x, frame, screen)
    }

    #[test]
    fn a_dialog_heading_keeps_clear_of_the_close_x() {
        const LONG: &str = "Save the changes to this deck before you close the deck editor?";
        // Seen live on 0.2.0-rc.9: the game result's heading, its widest line, ran under the X.
        let (heading, x, frame, _) =
            heading_and_close_x("You lost the game on turn 3.", None, 1120.0);
        assert!(heading.right() < x.left(), "{heading:?} under {x:?}");
        assert!(
            (x.right() - (frame.right() - 6.0)).abs() < 0.5,
            "X in the corner: {x:?} {frame:?}"
        );
        // In a dialog of a set width a long heading wraps short of the X.
        let (heading, x, _, _) = heading_and_close_x(LONG, Some(300.0), 1120.0);
        assert!(heading.right() < x.left(), "{heading:?} under {x:?}");
        assert!(heading.height() > 40.0, "wrapped: {heading:?}");
        // A dialog wider than the window's room, as the file name dialog's 495 points in a 760
        // pixel window at 200 % (380 points), is narrowed, so the X stays in its corner rather
        // than kept in the window over the heading.
        let (heading, x, frame, screen) = heading_and_close_x(LONG, Some(495.0), 380.0);
        assert!(screen.contains_rect(frame), "{frame:?} in {screen:?}");
        assert!(
            (x.right() - (frame.right() - 6.0)).abs() < 0.5,
            "X in the corner: {x:?} {frame:?}"
        );
        assert!(heading.right() < x.left(), "{heading:?} under {x:?}");
    }

    #[test]
    fn a_dialog_taller_than_the_window_scrolls_within_it() {
        // Seen at 760 × 560 without Fit to window: Generate's popular decks ran past the
        // window's top and bottom, its heading and Cancel out of view.
        let context = egui::Context::default();
        let id = egui::Id::new("tall-test");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN_ROOM);
        let mut heading = egui::Rect::NOTHING;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                heading = modal(ctx, id, |ui| {
                    let heading = dialog_heading(ui, "Generate a deck").rect;
                    for line in 0..60 {
                        ui.label(format!("Line {line}"));
                    }
                    let _ = ui.button("Cancel");
                    heading
                })
                .inner;
            });
        }
        let frame = context
            .memory(|memory| memory.area_rect(id))
            .expect("the dialog shows");
        assert!(screen.contains_rect(frame), "{frame:?} in {screen:?}");
        assert!(frame.contains_rect(heading), "{heading:?} in {frame:?}");
        // It takes the window's height, less the room it leaves, rather than staying short.
        assert!(
            frame.height() >= SCREEN_ROOM.y - DIALOG_ROOM_TALL - 1.0,
            "{frame:?}"
        );
        // Nothing to click or drag lies under its X, the scroll bar starting below it (Fable,
        // 2026-12-07: a click on the bar's top end closed the dialog).
        let x = context
            .memory(|memory| memory.area_rect(id.with("close-x")))
            .expect("the X shows");
        let under_x: Vec<egui::Rect> = context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .filter(|(layer, _)| layer.id != id.with("close-x"))
                .flat_map(|(_, widgets)| widgets.iter())
                .filter(|widget| {
                    (widget.sense.senses_click() || widget.sense.senses_drag())
                        && widget.interact_rect.width() < frame.width() / 2.0
                        && widget.interact_rect.intersects(x)
                })
                .map(|widget| widget.interact_rect)
                .collect()
        });
        assert!(under_x.is_empty(), "{under_x:?} under {x:?}");
    }

    /// Shows a dialog of 60 lines in the least window for a pass, when `show`, with `events`;
    /// the heading's rect and the dialog's.
    fn tall_dialog_pass(
        context: &egui::Context,
        show: bool,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, egui::Rect) {
        tall_dialog_pass_in(context, SCREEN_ROOM, show, events)
    }

    /// [`tall_dialog_pass`] in a window of `window` points.
    fn tall_dialog_pass_in(
        context: &egui::Context,
        window: egui::Vec2,
        show: bool,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, egui::Rect) {
        let id = egui::Id::new("reopen-test");
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window)),
            events,
            ..Default::default()
        };
        let mut heading = egui::Rect::NOTHING;
        let _ = context.run(input, |ctx| {
            if show {
                heading = modal(ctx, id, |ui| {
                    let heading = dialog_heading(ui, "Generate a deck").rect;
                    for line in 0..60 {
                        ui.label(format!("Line {line}"));
                    }
                    heading
                })
                .inner;
            }
        });
        let frame = context
            .memory(|memory| memory.area_rect(id))
            .unwrap_or(egui::Rect::NOTHING);
        (heading, frame)
    }

    #[test]
    fn a_list_in_a_dialog_opens_again_at_its_top() {
        // Codex, 2026-12-07: a list's scroll area inside a dialog, such as the card details,
        // opened where it was left the last time; Fable: so did one shown again inside its open
        // dialog, as the Lands set list.
        let context = egui::Context::default();
        let id = egui::Id::new("list-test");
        // A pass with the dialog shown, when `dialog`, and the list in it, when `list`; the
        // list's offset.
        let pass = |dialog: bool, list: bool, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN_ROOM)),
                events,
                ..Default::default()
            };
            let mut offset = None;
            let _ = context.run(input, |ctx| {
                if dialog {
                    offset = modal(ctx, id, |ui| {
                        dialog_heading(ui, "Add basic lands");
                        if !list {
                            ui.label("From set");
                            return None;
                        }
                        Some(
                            dialog_scroll_area(ui, "list-test")
                                .max_height(200.0)
                                // The dialog's width, under the pointer at the window's centre.
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for line in 0..100 {
                                        ui.label(format!("Line {line}"));
                                    }
                                })
                                .state
                                .offset
                                .y,
                        )
                    })
                    .inner;
                }
            });
            offset
        };
        let centre = (SCREEN_ROOM / 2.0).to_pos2();
        let scroll_down = || {
            for _ in 0..4 {
                pass(true, true, Vec::new());
            }
            pass(
                true,
                true,
                vec![
                    egui::Event::PointerMoved(centre),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -3000.0),
                        modifiers: egui::Modifiers::default(),
                    },
                ],
            );
            let mut offset = None;
            for _ in 0..40 {
                offset = pass(true, true, Vec::new());
            }
            assert!(offset.is_some_and(|y| y > 100.0), "scrolled: {offset:?}");
        };
        // The dialog closed and opened again.
        scroll_down();
        for _ in 0..2 {
            pass(false, false, Vec::new());
        }
        let mut offset = None;
        for _ in 0..3 {
            offset = pass(true, true, Vec::new());
        }
        assert_eq!(offset, Some(0.0), "the dialog opened again");
        // The list hidden and shown again while its dialog stays open.
        scroll_down();
        for _ in 0..2 {
            pass(true, false, Vec::new());
        }
        for _ in 0..3 {
            offset = pass(true, true, Vec::new());
        }
        assert_eq!(offset, Some(0.0), "the list shown again");
    }

    #[test]
    fn a_list_keeps_its_place_when_its_dialog_starts_scrolling() {
        // Codex, 2026-12-07: the dialog's scroll area gave the lists inside it other ids, so a
        // window made smaller under an open dialog sent its list back to the top.
        let context = egui::Context::default();
        let id = egui::Id::new("resize-test");
        // A pass in a window of `window` points; the list's offset and rect.
        let pass = |window: egui::Vec2, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window)),
                events,
                ..Default::default()
            };
            let mut list = (0.0, egui::Rect::NOTHING);
            let _ = context.run(input, |ctx| {
                list = modal(ctx, id, |ui| {
                    dialog_heading(ui, "Generate a deck");
                    let output = dialog_scroll_area(ui, "resize-list")
                        .max_height(150.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for line in 0..100 {
                                ui.label(format!("Deck {line}"));
                            }
                        });
                    for line in 0..40 {
                        ui.label(format!("Card {line}"));
                    }
                    (output.state.offset.y, output.inner_rect)
                })
                .inner;
            });
            list
        };
        let large = egui::vec2(1400.0, 1600.0);
        let mut list = (0.0, egui::Rect::NOTHING);
        for _ in 0..4 {
            list = pass(large, Vec::new());
        }
        pass(
            large,
            vec![
                egui::Event::PointerMoved(list.1.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -400.0),
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        for _ in 0..40 {
            list = pass(large, Vec::new());
        }
        let scrolled = list.0;
        assert!(scrolled > 50.0, "scrolled: {scrolled}");
        // The window made the least: the dialog scrolls, the list where it was.
        for _ in 0..5 {
            list = pass(SCREEN_ROOM, Vec::new());
        }
        assert_eq!(list.0, scrolled, "in the scrolling dialog");
    }

    #[test]
    fn a_dialog_opened_again_fits_its_new_text() {
        // Fable, 2026-12-07: egui offered a dialog opened again the size it last had, so a long
        // game message after a short one wrapped to the short one's width.
        let context = egui::Context::default();
        let id = egui::Id::new("message-test");
        let size = egui::TextStyle::Body.resolve(&context.style()).size;
        let pass = |text: Option<&str>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN_ROOM)),
                ..Default::default()
            };
            let mut body = egui::Rect::NOTHING;
            let _ = context.run(input, |ctx| {
                if let Some(text) = text {
                    body = modal(ctx, id, |ui| {
                        dialog_heading(ui, "Message");
                        let body = ui.label(text).rect;
                        let _ = ui.button("OK");
                        body
                    })
                    .inner;
                }
            });
            body
        };
        for _ in 0..4 {
            pass(Some("Draw."));
        }
        for _ in 0..2 {
            pass(None);
        }
        let mut body = egui::Rect::NOTHING;
        for _ in 0..4 {
            body = pass(Some(
                "You lost the game on turn 12: your library was empty when you drew.",
            ));
        }
        // One line is a little over the font's size; two would be over twice it.
        assert!(body.height() < size * 1.8, "{body:?}, the font {size}");
    }

    #[test]
    fn a_scrolled_dialog_opens_again_at_its_top() {
        // Fable, 2026-12-07: a dialog kept its scroll from the last time its id was shown.
        let context = egui::Context::default();
        for _ in 0..4 {
            tall_dialog_pass(&context, true, Vec::new());
        }
        let centre = (SCREEN_ROOM / 2.0).to_pos2();
        tall_dialog_pass(
            &context,
            true,
            vec![
                egui::Event::PointerMoved(centre),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -3000.0),
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        let mut shown = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        for _ in 0..40 {
            shown = tall_dialog_pass(&context, true, Vec::new());
        }
        let (heading, frame) = shown;
        assert!(
            heading.top() < frame.top(),
            "scrolled: {heading:?} {frame:?}"
        );
        for _ in 0..2 {
            tall_dialog_pass(&context, false, Vec::new());
        }
        for _ in 0..3 {
            shown = tall_dialog_pass(&context, true, Vec::new());
        }
        let (heading, frame) = shown;
        assert!(
            frame.contains_rect(heading),
            "at its top: {heading:?} {frame:?}"
        );
        // Scrolled down again, then shown in a window it fits (it stops scrolling), closed, and
        // opened in the small window: it scrolls from its top (Fable's case, 2026-12-07; egui
        // clamps the offset to 0 in the pass that finds it fits, so this held before too).
        tall_dialog_pass(
            &context,
            true,
            vec![
                egui::Event::PointerMoved(centre),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -3000.0),
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        for _ in 0..40 {
            shown = tall_dialog_pass(&context, true, Vec::new());
        }
        assert!(shown.0.top() < shown.1.top(), "scrolled: {shown:?}");
        for _ in 0..3 {
            tall_dialog_pass_in(&context, egui::vec2(1920.0, 2400.0), true, Vec::new());
        }
        tall_dialog_pass(&context, false, Vec::new());
        for _ in 0..3 {
            shown = tall_dialog_pass(&context, true, Vec::new());
        }
        let (heading, frame) = shown;
        assert!(
            frame.contains_rect(heading),
            "at its top after fitting: {heading:?} {frame:?}"
        );
    }

    #[test]
    fn only_the_topmost_dialog_has_its_close_x() {
        // Fable, 2026-12-07: the X of Phase stops showed over a game message's backdrop and
        // closed Phase stops from underneath.
        let context = egui::Context::default();
        let lower = egui::Id::new("lower-dialog");
        let upper = egui::Id::new("upper-dialog");
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN_ROOM)),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                modal(ctx, lower, |ui| {
                    dialog_heading(ui, "Phase stops and priority")
                });
                modal(ctx, upper, |ui| dialog_heading(ui, "Game message"));
            });
        }
        let layers: Vec<egui::Id> = context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .map(|(layer, _)| layer.id)
                .collect()
        });
        assert!(layers.contains(&upper.with("close-x")), "{layers:?}");
        assert!(!layers.contains(&lower.with("close-x")), "{layers:?}");
    }

    #[test]
    fn a_short_dialog_keeps_its_text_on_one_line_at_a_small_size() {
        // Seen live: with every dialog in a scroll area, the Concede dialog at 41 % (70 % with
        // Fit to window in the standard window) wrapped "loss." onto a line of its own.
        let context = egui::Context::default();
        let id = egui::Id::new("short-test");
        let appearance = Appearance {
            scale: 0.7,
            fit_window: true,
            ..Appearance::default()
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1120.0, 760.0));
        let mut body = egui::Rect::NOTHING;
        for _ in 0..8 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                apply(ctx, &appearance);
                body = modal(ctx, id, |ui| {
                    dialog_heading(ui, "Concede game");
                    let body = ui.label("XMage will record this game as a loss.").rect;
                    let _ = ui.button("Confirm");
                    body
                })
                .inner;
            });
        }
        assert!((context.zoom_factor() - 0.7 * 0.5833).abs() < 0.01);
        // One line is a little over the font's size; two would be over twice it.
        let size = egui::TextStyle::Body.resolve(&context.style()).size;
        assert!(body.height() < size * 1.8, "{body:?}, the font {size}");
    }

    #[test]
    fn ctrl_and_0_is_told_from_a_step_that_lands_on_100_percent() {
        // Codex, 2026-12-07: shown at 87.5 %, + steps to 100 % and had been taken for Ctrl and 0.
        assert_eq!(size_after_keys(egui::Key::Plus), 1.71);
        assert_eq!(size_after_keys(egui::Key::Num0), 1.0);
        // − steps to 80 % (egui rounds to tenths), 137 % at this window's 58 %.
        assert_eq!(size_after_keys(egui::Key::Minus), 1.37);
    }

    #[test]
    fn a_window_size_comes_out_the_same_at_any_zoom() {
        let wanted = WindowSize::Larger.logical(1.0);
        // egui multiplies the points by the zoom: whatever the zoom, the window gets the size.
        for zoom in [0.58, 1.0, 1.25, 2.0] {
            let points = inner_size_points(wanted, zoom);
            assert!((points * zoom - wanted).length() < 0.01, "{zoom}");
        }
    }

    #[test]
    fn a_resized_window_keeps_its_centre_and_stays_on_the_main_screen() {
        let screen = Some(egui::vec2(2560.0, 1440.0));
        let full_hd = egui::vec2(1936.0, 1119.0);
        // Seen on Windows: Standard at (338, 338) grew to Full HD past the screen's bottom.
        let standard =
            egui::Rect::from_min_size(egui::pos2(338.0, 338.0), egui::vec2(1136.0, 799.0));
        let at = placed(standard, full_hd, screen);
        assert_eq!(at, egui::pos2(0.0, 178.0));
        assert!(at.y + full_hd.y <= 1440.0 && at.x >= 0.0);
        // In the middle of the screen it simply keeps its centre.
        let middle =
            egui::Rect::from_center_size(egui::pos2(1280.0, 720.0), egui::vec2(1136.0, 799.0));
        assert_eq!(placed(middle, full_hd, screen), egui::pos2(312.0, 160.5));
        // In the corner it stays in the corner rather than going off the top left.
        let corner = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1136.0, 799.0));
        assert_eq!(placed(corner, full_hd, screen), egui::Pos2::ZERO);
        // On another screen, left of the main one, it only keeps its centre.
        let left = egui::Rect::from_min_size(egui::pos2(-1000.0, 200.0), egui::vec2(800.0, 600.0));
        assert_eq!(
            placed(left, egui::vec2(1000.0, 700.0), screen),
            egui::pos2(-1100.0, 150.0)
        );
        // A window bigger than the screen starts at its corner.
        assert_eq!(
            placed(middle, egui::vec2(3000.0, 1600.0), screen),
            egui::Pos2::ZERO
        );
    }

    #[test]
    fn colours_mix_linearly_and_clamp() {
        let black = Color32::from_rgb(0, 0, 0);
        let white = Color32::from_rgb(255, 255, 255);
        assert_eq!(mix(black, white, 0.5), Color32::from_rgb(128, 128, 128));
        assert_eq!(mix(black, white, 2.0), white);
        assert_eq!(ease_in(0.0, 0.2), 0.0);
        assert_eq!(ease_in(1.0, 0.2), 1.0);
    }

    #[test]
    fn the_app_icon_is_the_crossed_cards_on_a_rounded_tile() {
        let icon = app_icon();
        assert_eq!(
            (icon.width, icon.height, icon.rgba.len()),
            (256, 256, 256 * 256 * 4)
        );
        let pixel = |x: usize, y: usize| &icon.rgba[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4];
        assert_eq!(pixel(0, 0)[3], 0, "the tile's corners are transparent");
        // The middle of the front card is emerald and opaque.
        let middle = pixel(128, 133);
        assert_eq!(middle[3], 255);
        assert!(
            middle[1] > middle[0] + 60 && middle[1] > middle[2],
            "{middle:?}"
        );
    }
}
