//! Battlefield drawing in the style of the stock XMage client: card pictures, tapped cards
//! turned a quarter clockwise, rows mirrored for opponents, attachments tucked under their
//! host, piles of identical permanents, and arrows from acting cards to what they affect.
use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;

use eframe::egui::epaint::QuadraticBezierShape;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    Vec2,
};
use uuid::Uuid;

use crate::card_images::CardImages;
use crate::game::{GameCard, GamePlayer, GameView};

/// Scryfall's card images are 488 × 680, and cards keep that shape so pictures never stretch.
pub const CARD_ASPECT: f32 = 680.0 / 488.0;
const PILE_LIMIT: usize = 5;
/// Each card in a pile moves right and down by these fractions of the card's size.
const PILE_STEP: Vec2 = Vec2::new(0.07, 0.10);
/// Each tucked attachment shows this fraction of its height above the next card.
const ATTACHMENT_STEP: f32 = 0.16;

const ATTACK: Color32 = Color32::from_rgb(232, 48, 40);
const BLOCKED: Color32 = Color32::from_rgb(160, 160, 160);
const BLOCK: Color32 = Color32::from_rgb(64, 116, 255);
const SOURCE: Color32 = BLOCK;
const PAIRED: Color32 = Color32::from_rgb(70, 200, 90);
const BANDED: Color32 = Color32::from_rgb(240, 208, 48);
const ENCHANTED_PLAYER: Color32 = Color32::from_rgb(220, 70, 220);

/// Where cards and players were drawn this frame, for arrows.
#[derive(Default)]
pub struct Positions {
    pub cards: HashMap<Uuid, Rect>,
    pub players: HashMap<Uuid, Rect>,
    pub hovered: Option<Uuid>,
}

#[derive(Clone, Copy, Default)]
pub struct Look {
    pub selectable: bool,
    pub attacking: bool,
    pub blocking: bool,
    /// Permanents turn sideways when tapped and show summoning sickness.
    pub battlefield: bool,
}

/// A card's footprint: upright, or landscape when tapped.
pub fn slot_size(width: f32, tapped: bool) -> Vec2 {
    let height = (width * CARD_ASPECT).round();
    if tapped {
        Vec2::new(height, width)
    } else {
        Vec2::new(width, height)
    }
}

/// Maps a point in the card's own upright coordinates (0 to 1) onto the screen. A tapped card
/// is turned a quarter clockwise, so its top edge faces right and its P/T box ends bottom-left.
pub fn card_point(rect: Rect, tapped: bool, u: f32, v: f32) -> Pos2 {
    if !tapped {
        return rect.min + Vec2::new(u * rect.width(), v * rect.height());
    }
    let (width, height) = (rect.height(), rect.width());
    let offset = Vec2::new(u * width - width / 2.0, v * height - height / 2.0);
    rect.center() + Vec2::new(-offset.y, offset.x)
}

pub struct CardDraw<'a> {
    pub images: &'a mut CardImages,
    pub positions: &'a mut Positions,
}

impl CardDraw<'_> {
    /// Lays out one card and returns whether it was clicked.
    pub fn card(&mut self, ui: &mut egui::Ui, card: &GameCard, width: f32, look: Look) -> bool {
        let (_, rect) = ui.allocate_space(slot_size(width, look.battlefield && card.tapped));
        self.card_at(ui, rect, card, look)
    }

    /// Draws a card in a rectangle chosen by the caller, for piles and attachments.
    pub fn card_at(&mut self, ui: &mut egui::Ui, rect: Rect, card: &GameCard, look: Look) -> bool {
        let tapped = look.battlefield && card.tapped;
        let sense = if look.selectable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, ui.id().with(("card", card.id)), sense);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, look.selectable, &card.name)
        });
        let visible = ui.is_rect_visible(rect);
        let texture = if visible {
            self.positions.cards.insert(card.id, rect);
            self.images.texture(card)
        } else {
            None
        };
        if response.hovered() {
            self.positions.hovered = Some(card.id);
        }
        if visible {
            paint_card(
                ui,
                rect,
                card,
                look,
                tapped,
                texture.as_ref(),
                response.hovered(),
            );
        }
        let clicked = look.selectable && response.clicked();
        response.on_hover_ui(|ui| details(ui, card, texture.as_ref()));
        clicked
    }

    /// Draws a pile or a host with its attachments in the area `flow` gave the slot.
    pub fn slot_at(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        slot: &Slot<'_>,
        width: f32,
        look: impl Fn(&GameCard) -> Look,
    ) -> Option<Uuid> {
        let (_, rects) = slot_rects(slot, width);
        let mut clicked = None;
        for (card, rect) in slot.attachments.iter().chain(&slot.pile).zip(rects) {
            if self.card_at(ui, rect.translate(area.min.to_vec2()), card, look(card)) {
                clicked = Some(card.id);
            }
        }
        clicked
    }
}

/// The range auto-fit chooses card widths from, in points.
pub const FIT_WIDTHS: std::ops::RangeInclusive<f32> = 64.0..=240.0;
const SEAT_CHROME: f32 = 18.0 + 24.0 + 22.0 + 9.0;
const ROW_GAP: Vec2 = Vec2::new(10.0, 10.0);

/// What the battlefield holds, for sizing cards to fit it.
pub struct BoardShape<'a> {
    pub seats: &'a [&'a GamePlayer],
    /// The seat drawn at the bottom; the others are mirrored.
    pub bottom: usize,
    /// More than two seats sit two to a line.
    pub two_columns: bool,
    pub stack: usize,
    pub zones: usize,
}

/// The battlefield's height for a card width, following the match screen's layout: the
/// stack, each seat's frame, name and zone lines and permanent rows, and revealed zones.
pub fn board_height(
    width: f32,
    area_width: f32,
    shape: &BoardShape<'_>,
    role: &impl Fn(Uuid) -> u8,
) -> f32 {
    let BoardShape {
        seats,
        bottom,
        two_columns,
        stack,
        zones,
    } = *shape;
    let seat_width = if two_columns {
        (area_width - 12.0) / 2.0
    } else {
        area_width
    } - 18.0;
    let seat_height = |index: usize, seat: &GamePlayer| {
        let rows = rows(seat, index != bottom, role);
        let permanents: f32 = rows
            .iter()
            .map(|row| {
                let sizes: Vec<_> = row.iter().map(|slot| slot_rects(slot, width).0).collect();
                flow_rects(seat_width, &sizes, ROW_GAP).1 + 4.0 + 4.0
            })
            .sum();
        SEAT_CHROME + permanents.max(18.0)
    };
    let mut height = zones as f32 * 22.0;
    if stack > 0 {
        let sizes = vec![slot_size(width * 0.9, false); stack];
        height += 40.0 + flow_rects(area_width - 12.0, &sizes, Vec2::new(8.0, 10.0)).1;
    }
    if two_columns {
        for (pair_index, pair) in seats.chunks(2).enumerate() {
            height += pair
                .iter()
                .enumerate()
                .map(|(index, seat)| seat_height(pair_index * 2 + index, seat))
                .fold(0.0, f32::max);
        }
    } else {
        height += seats
            .iter()
            .enumerate()
            .map(|(index, seat)| seat_height(index, seat))
            .sum::<f32>();
    }
    height
}

/// The largest card width whose battlefield fits the visible area, as the stock client's
/// auto-fit does, in steps of four points.
pub fn fit_width(available: Vec2, measure: impl Fn(f32, f32) -> f32) -> f32 {
    let mut width = *FIT_WIDTHS.end();
    while width > *FIT_WIDTHS.start() && measure(width, available.x) > available.y {
        width -= 4.0;
    }
    width
}

/// Places boxes left to right in lines that wrap at `width`, each aligned to the bottom of
/// its line so tapped cards keep their bottom edge. Returns the rectangles and total height.
pub fn flow_rects(width: f32, sizes: &[Vec2], gap: Vec2) -> (Vec<Rect>, f32) {
    let mut rects: Vec<Rect> = Vec::with_capacity(sizes.len());
    let (mut x, mut top, mut line_height, mut line_start) = (0.0_f32, 0.0_f32, 0.0_f32, 0);
    let settle = |rects: &mut [Rect], height: f32| {
        for rect in rects {
            *rect = rect.translate(Vec2::new(0.0, height - rect.height()));
        }
    };
    for size in sizes {
        if x > 0.0 && x + size.x > width {
            settle(&mut rects[line_start..], line_height);
            top += line_height + gap.y;
            (x, line_height, line_start) = (0.0, 0.0, rects.len());
        }
        rects.push(Rect::from_min_size(egui::pos2(x, top), *size));
        x += size.x + gap.x;
        line_height = line_height.max(size.y);
    }
    settle(&mut rects[line_start..], line_height);
    let height = if sizes.is_empty() {
        0.0
    } else {
        top + line_height
    };
    (rects, height)
}

/// Allocates the space `flow_rects` needs in the current layout and returns screen rectangles.
pub fn flow(ui: &mut egui::Ui, sizes: &[Vec2], gap: Vec2) -> Vec<Rect> {
    let width = ui.available_width().max(1.0);
    let (rects, height) = flow_rects(width, sizes, gap);
    let (_, area) = ui.allocate_space(Vec2::new(width, height));
    rects
        .into_iter()
        .map(|rect| rect.translate(area.min.to_vec2()))
        .collect()
}

fn paint_card(
    ui: &egui::Ui,
    rect: Rect,
    card: &GameCard,
    look: Look,
    tapped: bool,
    texture: Option<&TextureHandle>,
    hovered: bool,
) {
    let painter = ui.painter();
    let upright = Rect::from_center_size(
        rect.center(),
        if tapped {
            Vec2::new(rect.height(), rect.width())
        } else {
            rect.size()
        },
    );
    let width = upright.width();
    painter.rect_filled(rect.expand(1.5), 5.0, Color32::BLACK);
    if card.face_down {
        paint_back(painter, rect);
    } else if let Some(texture) = texture {
        let image = egui::Image::new((texture.id(), upright.size()));
        // egui cannot round the corners of a rotated image, so only upright cards are rounded.
        if tapped {
            image
                .rotate(FRAC_PI_2, Vec2::splat(0.5))
                .paint_at(ui, upright);
        } else {
            image.corner_radius(4).paint_at(ui, upright);
        }
    } else {
        paint_text_card(painter, rect, card);
    }

    // Overlays stay above the bottom strip, which carries the artist and copyright lines
    // that Scryfall's image guidelines say must not be covered.
    let point = |u, v| card_point(rect, tapped, u, v);
    let font = (width * 0.115).clamp(9.0, 15.0);
    if look.battlefield && card.summoning_sickness && card.is_creature() {
        for (start, end) in [((0.16, 0.14), (0.84, 0.54)), ((0.84, 0.14), (0.16, 0.54))] {
            let line = [point(start.0, start.1), point(end.0, end.1)];
            painter.line_segment(
                line,
                Stroke::new(width * 0.07, Color32::from_black_alpha(150)),
            );
            painter.line_segment(
                line,
                Stroke::new(width * 0.03, Color32::from_white_alpha(210)),
            );
        }
    }
    let loyalty = card.stats.ends_with("loyalty");
    for (index, (name, count)) in card
        .counters
        .iter()
        .filter(|(name, _)| !(loyalty && name.eq_ignore_ascii_case("loyalty")))
        .take(4)
        .enumerate()
    {
        badge(
            painter,
            point(0.08, 0.2 + 0.1 * index as f32),
            Align2::LEFT_CENTER,
            &format!("{name} ×{count}"),
            Color32::from_rgb(36, 38, 48),
            font,
        );
    }
    if card.damage > 0 {
        badge(
            painter,
            point(0.6, 0.885),
            Align2::CENTER_CENTER,
            &format!("{} dmg", card.damage),
            Color32::from_rgb(170, 30, 30),
            font,
        );
    }
    if let Some((text, fill)) = stats_badge(&card.stats) {
        badge(
            painter,
            point(0.85, 0.885),
            Align2::CENTER_CENTER,
            &text,
            fill,
            font,
        );
    }

    let role = if look.attacking {
        Some(ATTACK)
    } else if look.blocking {
        Some(BLOCK)
    } else {
        None
    };
    if let Some(color) = role {
        painter.rect_stroke(
            rect.expand(2.5),
            5.0,
            Stroke::new(3.0_f32, color),
            StrokeKind::Outside,
        );
    }
    if look.selectable {
        let (color, thickness) = if hovered {
            (Color32::from_rgb(160, 255, 180), 3.5_f32)
        } else {
            (Color32::from_rgb(70, 210, 110), 2.5_f32)
        };
        let spacing = if role.is_some() { 6.0 } else { 2.5 };
        painter.rect_stroke(
            rect.expand(spacing),
            6.0,
            Stroke::new(thickness, color),
            StrokeKind::Outside,
        );
    }
}

fn stats_badge(stats: &str) -> Option<(String, Color32)> {
    if stats.is_empty() {
        None
    } else if let Some(loyalty) = stats.strip_suffix(" loyalty") {
        Some((loyalty.to_owned(), Color32::from_rgb(92, 52, 140)))
    } else if let Some(defense) = stats.strip_suffix(" defense") {
        Some((defense.to_owned(), Color32::from_rgb(120, 72, 32)))
    } else {
        Some((stats.to_owned(), Color32::from_rgb(24, 24, 24)))
    }
}

fn badge(
    painter: &egui::Painter,
    anchor: Pos2,
    align: Align2,
    text: &str,
    fill: Color32,
    size: f32,
) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE);
    let padding = Vec2::new(size * 0.35, size * 0.12);
    let rect = align.anchor_size(anchor, galley.size() + padding * 2.0);
    painter.rect_filled(rect, size * 0.3, fill);
    painter.rect_stroke(
        rect,
        size * 0.3,
        Stroke::new(1.0_f32, Color32::from_white_alpha(80)),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + padding, galley, Color32::WHITE);
}

fn paint_back(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, 4.0, Color32::from_rgb(74, 50, 32));
    painter.rect_stroke(
        rect.shrink(rect.width().min(rect.height()) * 0.08),
        6.0,
        Stroke::new(2.0_f32, Color32::from_rgb(150, 110, 60)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Face down",
        FontId::proportional(11.0),
        Color32::from_rgb(220, 190, 140),
    );
}

/// A readable stand-in while a picture loads or when the catalogue has none.
fn paint_text_card(painter: &egui::Painter, rect: Rect, card: &GameCard) {
    painter.rect_filled(rect, 4.0, Color32::from_rgb(32, 51, 44));
    let inner = rect.shrink(6.0);
    let color = Color32::from_gray(232);
    let size = (rect.width().min(rect.height()) * 0.13).clamp(9.0, 14.0);
    let mut title = LayoutJob::simple(
        card.name.clone(),
        FontId::proportional(size),
        color,
        inner.width(),
    );
    title.wrap.max_rows = 2;
    let title = painter.layout_job(title);
    let mut y = inner.min.y + title.size().y + 3.0;
    painter.galley(inner.min, title, color);
    let types = if card.type_line.is_empty() {
        &card.types
    } else {
        &card.type_line
    };
    for line in [types.as_str(), card.mana.as_str()] {
        if line.is_empty() || y + size > inner.max.y - size * 1.6 {
            continue;
        }
        let mut job = LayoutJob::simple(
            line.to_owned(),
            FontId::proportional(size * 0.85),
            color.gamma_multiply(0.8),
            inner.width(),
        );
        job.wrap.max_rows = 2;
        let galley = painter.layout_job(job);
        let height = galley.size().y;
        painter.galley(egui::pos2(inner.min.x, y), galley, color);
        y += height + 2.0;
    }
}

fn details(ui: &mut egui::Ui, card: &GameCard, texture: Option<&TextureHandle>) {
    ui.set_max_width(270.0);
    if let Some(texture) = texture {
        ui.image((
            texture.id(),
            Vec2::new(250.0, (250.0 * CARD_ASPECT).round()),
        ));
    }
    ui.strong(&card.name);
    let types = if card.type_line.is_empty() {
        &card.types
    } else {
        &card.type_line
    };
    for line in [types, &card.mana, &card.rules] {
        if !line.is_empty() {
            ui.label(line);
        }
    }
    let mut facts = Vec::new();
    if !card.set.is_empty() {
        facts.push(format!("{} #{}", card.set, card.number));
    }
    if !card.stats.is_empty() {
        facts.push(card.stats.clone());
    }
    if card.damage > 0 {
        facts.push(format!("{} damage marked", card.damage));
    }
    for (name, count) in &card.counters {
        let noun = if *count == 1 { "counter" } else { "counters" };
        facts.push(format!("{count} {name} {noun}"));
    }
    if card.attached_to.is_some() {
        facts.push("Attached".into());
    }
    if !card.targets.is_empty() {
        facts.push(format!("{} targets", card.targets.len()));
    }
    if !facts.is_empty() {
        ui.weak(facts.join("\n"));
    }
}

/// One place on a battlefield row: a pile of identical permanents, or a host with the
/// attachments tucked behind it.
pub struct Slot<'a> {
    pub pile: Vec<&'a GameCard>,
    pub attachments: Vec<&'a GameCard>,
}

/// Arranges a seat's permanents as XMage does: creatures (with other non-land permanents to
/// their right) and lands, with lands at the edge nearest the player. Seats drawn above the
/// local player are mirrored. `role` tells piles apart by their part in combat.
pub fn rows<'a>(seat: &'a GamePlayer, top: bool, role: impl Fn(Uuid) -> u8) -> Vec<Vec<Slot<'a>>> {
    let by_id: HashMap<Uuid, &GameCard> = seat
        .battlefield
        .iter()
        .map(|card| (card.id, card))
        .collect();
    let host_of = |card: &GameCard| -> Option<Uuid> {
        let mut current = card.attached_to.filter(|host| by_id.contains_key(host))?;
        for _ in 0..by_id.len() {
            match by_id[&current]
                .attached_to
                .filter(|host| by_id.contains_key(host))
            {
                Some(next) => current = next,
                None => return Some(current),
            }
        }
        // An attachment cycle has no host on this battlefield, so its cards stay in the rows.
        None
    };
    let mut attached: HashMap<Uuid, Vec<&GameCard>> = HashMap::new();
    for card in &seat.battlefield {
        if let Some(host) = host_of(card).filter(|host| *host != card.id) {
            attached.entry(host).or_default().push(card);
        }
    }
    let tucked: HashSet<Uuid> = attached.values().flatten().map(|card| card.id).collect();
    let (mut creatures, mut lands, mut others) = (Vec::new(), Vec::new(), Vec::new());
    for card in seat
        .battlefield
        .iter()
        .filter(|card| !tucked.contains(&card.id))
    {
        let row = if card.is_creature() {
            &mut creatures
        } else if card.is_land() {
            &mut lands
        } else {
            &mut others
        };
        place(
            row,
            card,
            attached.remove(&card.id).unwrap_or_default(),
            &role,
        );
    }
    creatures.extend(others);
    let rows = if top {
        [lands, creatures]
    } else {
        [creatures, lands]
    };
    rows.into_iter().filter(|row| !row.is_empty()).collect()
}

fn place<'a>(
    row: &mut Vec<Slot<'a>>,
    card: &'a GameCard,
    attachments: Vec<&'a GameCard>,
    role: &impl Fn(Uuid) -> u8,
) {
    if attachments.is_empty()
        && let Some(slot) = row.iter_mut().find(|slot| {
            slot.attachments.is_empty()
                && slot.pile.len() < PILE_LIMIT
                && same_pile(slot.pile[0], card, role)
        })
    {
        slot.pile.push(card);
        return;
    }
    row.push(Slot {
        pile: vec![card],
        attachments,
    });
}

fn same_pile(first: &GameCard, card: &GameCard, role: &impl Fn(Uuid) -> u8) -> bool {
    first.name == card.name
        && first.set == card.set
        && first.number == card.number
        && first.token == card.token
        && first.face_down == card.face_down
        && first.types == card.types
        && first.tapped == card.tapped
        && first.stats == card.stats
        && first.damage == card.damage
        && first.counters == card.counters
        && first.summoning_sickness == card.summoning_sickness
        && first.targets.is_empty()
        && card.targets.is_empty()
        && role(first.id) == role(card.id)
}

/// The slot's size and each card's rectangle from its top-left corner, back to front:
/// attachments first, then the pile, so the last card drawn is on top.
pub fn slot_rects(slot: &Slot<'_>, width: f32) -> (Vec2, Vec<Rect>) {
    let height = (width * CARD_ASPECT).round();
    let mut rects = Vec::new();
    for (index, card) in slot.attachments.iter().enumerate() {
        let top = index as f32 * ATTACHMENT_STEP * height;
        rects.push(Rect::from_min_size(
            egui::pos2(0.0, top),
            slot_size(width, card.tapped),
        ));
    }
    let base = slot.attachments.len() as f32 * ATTACHMENT_STEP * height;
    for (index, card) in slot.pile.iter().enumerate() {
        let offset = Vec2::new(
            index as f32 * PILE_STEP.x * width,
            base + index as f32 * PILE_STEP.y * height,
        );
        rects.push(Rect::from_min_size(
            offset.to_pos2(),
            slot_size(width, card.tapped),
        ));
    }
    let size = rects
        .iter()
        .fold(Vec2::ZERO, |size, rect| size.max(rect.max.to_vec2()));
    (size, rects)
}

/// Arrows to draw this frame: combat always, and the hovered card's targets, source,
/// pairing, banding and enchanted player, each from the acting card.
pub fn arrows(view: &GameView, positions: &Positions) -> Vec<(Pos2, Pos2, Color32)> {
    let point = |id: &Uuid| {
        positions
            .cards
            .get(id)
            .or_else(|| positions.players.get(id))
            .map(Rect::center)
    };
    let mut arrows = Vec::new();
    for group in &view.combat {
        let defender = group.defender_id.as_ref().and_then(point);
        for attacker in &group.attackers {
            if let (Some(from), Some(to)) = (point(&attacker.id), defender) {
                arrows.push((from, to, if group.blocked { BLOCKED } else { ATTACK }));
            }
        }
        for blocker in &group.blockers {
            let Some(from) = point(&blocker.id) else {
                continue;
            };
            for attacker in &group.attackers {
                if let Some(to) = positions.cards.get(&attacker.id) {
                    arrows.push((from, to.center(), BLOCK));
                }
            }
        }
    }
    let hovered = positions.hovered.and_then(|id| find_card(view, id));
    if let Some((card, here)) = hovered.and_then(|card| Some((card, point(&card.id)?))) {
        for target in &card.targets {
            // A card in a graveyard that isn't on screen is shown by its owner's seat.
            let to = point(target).or_else(|| {
                view.players
                    .iter()
                    .find(|seat| seat.graveyard.iter().any(|entry| entry.id == *target))
                    .and_then(|seat| point(&seat.id))
            });
            if let Some(to) = to {
                arrows.push((here, to, ATTACK));
            }
        }
        if let Some(from) = card.source.as_ref().and_then(point) {
            arrows.push((from, here, SOURCE));
        }
        if let Some(to) = card.paired.as_ref().and_then(point) {
            arrows.push((here, to, PAIRED));
        }
        for to in card.banded.iter().filter_map(point) {
            arrows.push((here, to, BANDED));
        }
        if let Some(to) = card
            .attached_to
            .as_ref()
            .and_then(|id| positions.players.get(id))
        {
            arrows.push((here, to.center(), ENCHANTED_PLAYER));
        }
    }
    arrows.retain(|(from, to, _)| from.distance(*to) > 12.0);
    arrows
}

fn find_card(view: &GameView, id: Uuid) -> Option<&GameCard> {
    let seats = view.players.iter().flat_map(|seat| {
        seat.battlefield
            .iter()
            .chain(&seat.graveyard)
            .chain(&seat.exile)
            .chain(&seat.command)
    });
    view.hand
        .iter()
        .chain(&view.stack)
        .chain(seats)
        .chain(view.zones.iter().flat_map(|zone| &zone.cards))
        .find(|card| card.id == id)
}

/// A gentle curve from `from` to `to` that bends to the left of travel, as XMage's arrows do.
pub fn arrow_curve(from: Pos2, to: Pos2) -> [Pos2; 3] {
    let travel = to - from;
    let bend = Vec2::new(travel.y, -travel.x) * 0.18;
    [from, from + travel * 0.5 + bend, to]
}

/// The arrowhead's tip and two back corners, pointing along the curve's last stretch.
pub fn arrow_head(control: Pos2, tip: Pos2, size: f32) -> [Pos2; 3] {
    let direction = (tip - control).normalized();
    let side = direction.rot90() * size * 0.55;
    let back = tip - direction * size;
    [tip, back + side, back - side]
}

pub fn paint_arrow(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    let [start, control, end] = arrow_curve(from, to);
    for (thickness, stroke) in [(7.0_f32, Color32::from_black_alpha(140)), (3.5, color)] {
        painter.add(QuadraticBezierShape::from_points_stroke(
            [start, control, end],
            false,
            Color32::TRANSPARENT,
            Stroke::new(thickness, stroke),
        ));
    }
    painter.add(Shape::convex_polygon(
        arrow_head(control, end, 18.0).to_vec(),
        color,
        Stroke::new(1.5_f32, Color32::from_black_alpha(160)),
    ));
    painter.circle_filled(start, 4.0, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::CombatGroup;

    fn card(id: u64, name: &str, types: &str) -> GameCard {
        GameCard {
            id: Uuid::from_u64_pair(0, id),
            name: name.into(),
            types: types.into(),
            ..GameCard::default()
        }
    }

    #[test]
    fn tapped_cards_turn_clockwise_with_their_top_to_the_right() {
        assert_eq!(slot_size(100.0, false), Vec2::new(100.0, 139.0));
        assert_eq!(slot_size(100.0, true), Vec2::new(139.0, 100.0));
        let tapped = Rect::from_min_size(Pos2::ZERO, slot_size(100.0, true));
        // The upright card's top centre moves to the right edge's centre.
        let top = card_point(tapped, true, 0.5, 0.0);
        assert!((top.x - 139.0).abs() < 0.01 && (top.y - 50.0).abs() < 0.01);
        // Its P/T box (bottom right) ends up at the bottom left, as in the stock client.
        let pt = card_point(tapped, true, 0.85, 0.885);
        assert!(pt.x < 30.0 && pt.y > 75.0, "{pt:?}");
        let upright = Rect::from_min_size(Pos2::ZERO, slot_size(100.0, false));
        assert_eq!(card_point(upright, false, 0.5, 0.5), Pos2::new(50.0, 69.5));
    }

    #[test]
    fn rows_mirror_for_opponents_pile_twins_and_tuck_attachments() {
        let bear = |id| card(id, "Bear", "CREATURE");
        let mut aura = card(5, "Aura", "ENCHANTMENT");
        let host = bear(4);
        aura.attached_to = Some(host.id);
        let mut tapped_bear = bear(3);
        tapped_bear.tapped = true;
        let seat = GamePlayer {
            battlefield: vec![
                card(10, "Forest", "LAND"),
                bear(1),
                bear(2),
                tapped_bear,
                host,
                aura,
                card(11, "Forest", "LAND"),
                card(12, "Relic", "ARTIFACT"),
                card(13, "Dryad Arbor", "LAND CREATURE"),
            ],
            ..GamePlayer::default()
        };
        let names = |rows: &Vec<Vec<Slot<'_>>>| -> Vec<Vec<Vec<String>>> {
            rows.iter()
                .map(|row| {
                    row.iter()
                        .map(|slot| {
                            slot.attachments
                                .iter()
                                .chain(&slot.pile)
                                .map(|card| card.name.clone())
                                .collect()
                        })
                        .collect()
                })
                .collect()
        };
        let bottom = rows(&seat, false, |_| 0);
        assert_eq!(
            names(&bottom),
            vec![
                vec![
                    vec!["Bear", "Bear"],
                    vec!["Bear"],
                    vec!["Aura", "Bear"],
                    vec!["Dryad Arbor"],
                    vec!["Relic"],
                ],
                vec![vec!["Forest", "Forest"]],
            ]
        );
        assert_eq!(bottom[0][2].pile[0].id, Uuid::from_u64_pair(0, 4));
        let top = rows(&seat, true, |_| 0);
        assert_eq!(top[0][0].pile[0].name, "Forest");
        // Attackers never share a pile with creatures that stay home.
        let split = rows(&seat, false, |id| u8::from(id == Uuid::from_u64_pair(0, 2)));
        assert_eq!(split[0][0].pile.len(), 1);
    }

    #[test]
    fn piles_and_attachments_share_one_bottom_aligned_footprint() {
        let (one, two) = (card(1, "Spawn", "CREATURE"), card(2, "Spawn", "CREATURE"));
        let pile = Slot {
            pile: vec![&one, &two],
            attachments: Vec::new(),
        };
        let (size, rects) = slot_rects(&pile, 100.0);
        assert!((rects[1].min - Pos2::new(7.0, 13.9)).length() < 0.01);
        assert_eq!(size, rects[1].max.to_vec2());
        let host = Slot {
            pile: vec![&one],
            attachments: vec![&two],
        };
        let (size, rects) = slot_rects(&host, 100.0);
        assert!(
            rects[0].min.y < rects[1].min.y,
            "the attachment peeks out above its host"
        );
        assert_eq!(size.y, rects[1].max.y);
    }

    #[test]
    fn combat_and_hover_arrows_start_at_the_acting_card() {
        let attacker = card(1, "Attacker", "CREATURE");
        let blocker = card(2, "Blocker", "CREATURE");
        let mut spell = card(3, "Shock", "INSTANT");
        let defender = Uuid::from_u64_pair(9, 9);
        spell.targets = vec![defender, blocker.id];
        let view = GameView {
            stack: vec![spell.clone()],
            combat: vec![CombatGroup {
                defender_id: Some(defender),
                attackers: vec![attacker.clone()],
                blockers: vec![blocker.clone()],
                blocked: true,
            }],
            ..GameView::default()
        };
        let rect = |x: f32| Rect::from_min_size(Pos2::new(x, 0.0), Vec2::splat(50.0));
        let mut positions = Positions::default();
        positions.cards.insert(attacker.id, rect(0.0));
        positions.cards.insert(blocker.id, rect(200.0));
        positions.cards.insert(spell.id, rect(400.0));
        positions.players.insert(defender, rect(600.0));
        let combat = arrows(&view, &positions);
        assert_eq!(
            combat,
            vec![
                (rect(0.0).center(), rect(600.0).center(), BLOCKED),
                (rect(200.0).center(), rect(0.0).center(), BLOCK),
            ]
        );
        positions.hovered = Some(spell.id);
        let all = arrows(&view, &positions);
        assert_eq!(all.len(), 4);
        assert!(
            all[2..]
                .iter()
                .all(|(from, _, color)| *from == rect(400.0).center() && *color == ATTACK)
        );
    }

    #[test]
    fn flow_wraps_lines_and_aligns_cards_to_the_bottom() {
        let (upright, tapped) = (slot_size(100.0, false), slot_size(100.0, true));
        let (rects, height) = flow_rects(260.0, &[upright, tapped, upright], Vec2::new(10.0, 10.0));
        assert_eq!(rects[0].min, Pos2::new(0.0, 0.0));
        // The tapped card shares the first line and sits on its bottom edge.
        assert_eq!(rects[1].min, Pos2::new(110.0, 39.0));
        assert_eq!(rects[1].max.y, rects[0].max.y);
        // The third card wraps to a second line.
        assert_eq!(rects[2].min, Pos2::new(0.0, 149.0));
        assert_eq!(height, 288.0);
        assert_eq!(flow_rects(260.0, &[], Vec2::ZERO).1, 0.0);
    }

    #[test]
    fn auto_fit_picks_the_largest_cards_that_fit_the_board() {
        let seat = GamePlayer {
            battlefield: (0..12)
                .map(|id| card(id, &format!("Card {id}"), "CREATURE"))
                .collect(),
            ..GamePlayer::default()
        };
        let seats = [&seat, &seat];
        let shape = BoardShape {
            seats: &seats,
            bottom: 1,
            two_columns: false,
            stack: 0,
            zones: 0,
        };
        let measure = |width, area| board_height(width, area, &shape, &|_| 0);
        let roomy = fit_width(Vec2::new(2400.0, 1200.0), measure);
        let tight = fit_width(Vec2::new(1200.0, 700.0), measure);
        assert!(roomy > tight, "{roomy} > {tight}");
        assert!(measure(roomy, 2400.0) <= 1200.0);
        assert!(roomy == *FIT_WIDTHS.end() || measure(roomy + 4.0, 2400.0) > 1200.0);
        assert_eq!(
            fit_width(Vec2::new(300.0, 50.0), measure),
            *FIT_WIDTHS.start()
        );
    }

    #[test]
    fn arrowheads_point_at_the_target() {
        let [tip, left, right] = arrow_head(Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0), 18.0);
        assert_eq!(tip, Pos2::new(100.0, 0.0));
        assert!(left.x < 100.0 && right.x < 100.0 && (left.y + right.y).abs() < 0.01);
        let [start, control, end] = arrow_curve(Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0));
        assert!(control.y < 0.0 && start.x == 0.0 && end.x == 100.0);
    }
}
