//! The desktop client's look: a layered dark theme with an emerald accent, a type scale, and
//! small building blocks shared by every screen (pills, raised cards, the battlefield felt).
use std::collections::BTreeMap;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Mesh, RichText, Shadow, Stroke,
    TextStyle, Vec2, pos2, style::WidgetVisuals,
};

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
const FELT_CENTER: Color32 = Color32::from_rgb(19, 42, 37);
const FELT_EDGE: Color32 = Color32::from_rgb(8, 14, 15);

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

/// Installs the theme, spacing, type scale and animation speed.
pub fn apply(context: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = INPUT;
    visuals.faint_bg_color = Color32::from_rgb(14, 19, 26);
    visuals.code_bg_color = RAISED;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_shadow = Shadow {
        offset: [0, 14],
        blur: 40,
        spread: 0,
        color: Color32::from_black_alpha(150),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 26,
        spread: 0,
        color: Color32::from_black_alpha(130),
    };
    visuals.selection.bg_fill = ACCENT_DEEP;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.widgets.noninteractive = widget(SURFACE, Stroke::new(1.0_f32, BORDER), TEXT, 0.0);
    visuals.widgets.inactive = widget(RAISED, Stroke::new(1.0_f32, BORDER), TEXT, 0.0);
    visuals.widgets.hovered = widget(
        HOVER,
        Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.55)),
        Color32::WHITE,
        1.0,
    );
    visuals.widgets.active = widget(
        ACCENT_DEEP,
        Stroke::new(1.0_f32, ACCENT),
        Color32::WHITE,
        1.0,
    );
    visuals.widgets.open = widget(HOVER, Stroke::new(1.0_f32, BORDER), TEXT, 0.0);

    let mut style = (*context.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.window_margin = Margin::same(18);
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.animation_time = 0.18;
    // Card text shows after the pointer rests a moment, so tooltips don't flicker over the board.
    style.interaction.tooltip_delay = 0.7;
    style.text_styles = BTreeMap::from([
        (
            TextStyle::Heading,
            FontId::new(24.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        ),
    ]);
    context.set_style(style);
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

/// The emphasised button for the main action on a row or form.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(BACKGROUND)).fill(ACCENT)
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
                mix(FELT_CENTER, FELT_EDGE, shade),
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
        egui::TextureOptions::LINEAR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
