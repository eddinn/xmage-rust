//! Battlefield drawing in the style of the stock XMage client: card pictures, tapped cards
//! turned a quarter clockwise, rows mirrored for opponents, attachments tucked under their
//! host, piles of identical permanents, and arrows from acting cards to what they affect.
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI};

use eframe::egui::emath::Rot2;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Pos2, Rect, Sense, Shadow, Shape, Stroke, StrokeKind,
    TextureHandle, Vec2, pos2, vec2,
};
use uuid::Uuid;

use crate::card_images::CardImages;
use crate::game::{GameCard, GamePlayer, GameView};
use crate::keywords;
use crate::mana;
use crate::motion::Motion;
use crate::set_icons::SetIcons;
use crate::theme;

/// Scryfall's card images are 488 × 680, and cards keep that shape so pictures never stretch.
pub const CARD_ASPECT: f32 = 680.0 / 488.0;
/// The width of a card's picture when the pointer rests on it.
const ENLARGED_WIDTH: f32 = 240.0;

/// The enlarged card's width with the card pop-up size applied.
fn enlarged_width() -> f32 {
    ENLARGED_WIDTH * crate::sizes::factor(crate::sizes::Area::Popup)
}
/// A printed card's corner radius as a share of its width.
pub const CORNER_RADIUS: f32 = 0.045;
const PILE_LIMIT: usize = 5;
/// Each card in a pile moves right and down by these fractions of the card's size.
const PILE_STEP: Vec2 = Vec2::new(0.07, 0.10);
/// Each tucked attachment shows this fraction of its height above the next card.
const ATTACHMENT_STEP: f32 = 0.16;
/// The stack as a pile: each older object shows this share of its height above the next,
/// enough for its name, and at least the smaller share when the pile is tall.
const STACK_PEEK: f32 = 0.15;
const STACK_PEEK_TIGHT: f32 = 0.09;
/// The stack's top card is drawn at most this wide, readable without growing past the column.
const STACK_TOP_WIDTH: f32 = 250.0;
/// Narrower than this, the pile's top card can't be read; the column scrolls instead.
const STACK_MIN_PILE_WIDTH: f32 = 120.0;

const ATTACK: Color32 = Color32::from_rgb(232, 48, 40);
const BLOCKED: Color32 = Color32::from_rgb(160, 160, 160);
const BLOCK: Color32 = Color32::from_rgb(64, 116, 255);
const SOURCE: Color32 = BLOCK;
const PAIRED: Color32 = Color32::from_rgb(70, 200, 90);
const BANDED: Color32 = Color32::from_rgb(240, 208, 48);
const ENCHANTED_PLAYER: Color32 = Color32::from_rgb(220, 70, 220);
/// The aiming arrow while you choose a target, as MTG Arena draws one.
pub const AIM: Color32 = Color32::from_rgb(250, 214, 120);

/// Where cards and players were drawn this frame, for arrows.
#[derive(Default)]
pub struct Positions {
    pub cards: HashMap<Uuid, Rect>,
    pub players: HashMap<Uuid, Rect>,
    /// Each seat's Graveyard and Exile buttons, where cards fly when they go there.
    pub zones: HashMap<(Uuid, &'static str), Rect>,
    /// Each seat's library count, where drawn cards come from.
    pub libraries: HashMap<Uuid, Rect>,
    /// First commander damage total, above the library count and below the priority ring.
    pub commander_totals: HashMap<Uuid, Rect>,
    pub hovered: Option<Uuid>,
    /// The card the player asked to inspect this frame, with a right-click.
    pub inspected: Option<Uuid>,
    /// A menu is open beside the pointer, as the ability menu by the card clicked: no card
    /// shows enlarged under the pointer, as the picture would cover the menu and, being over it,
    /// take its clicks (seen on archvillain on 2026-12-08, Cavern of Souls's menu).
    pub no_preview: bool,
}

/// What clicking a card that may be clicked does, which its ring's colour tells, as the stock
/// client's borders do: a legal choice or target, a card to play, a creature that may attack
/// or block.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Mark {
    /// A legal choice or target: the accent colour.
    #[default]
    Choose,
    /// A card to play or an ability to use now: purple, the stock client's playable border.
    Play,
    /// A creature that may attack: red, as the stock client's can-attack border.
    Attack,
    /// A creature that may block: blue, the colour blockers glow.
    Block,
}

#[derive(Clone, Copy, Default)]
pub struct Look {
    pub selectable: bool,
    /// What a click on the card does when it is selectable.
    pub mark: Mark,
    /// Already picked in a choice of several targets.
    pub chosen: bool,
    pub attacking: bool,
    pub blocking: bool,
    /// Permanents turn sideways when tapped and show summoning sickness.
    pub battlefield: bool,
    /// New on the table since your last turn, as the turn recap tells.
    pub fresh: bool,
    /// Seconds since the permanent landed on the battlefield, for a short burst of light.
    pub landed: Option<f32>,
    /// How far a card in your hand pops out under the pointer, 0 to 1: it grows and rises
    /// from its bottom edge.
    pub pop: f32,
    /// On the table: a permanent, or a card in your hand. Such a card is drawn past the edge of
    /// the area it sits in (its seat, the hand), so its glow, a lift under the pointer, the ring
    /// where it lands and a glide from elsewhere aren't cut off there. A permanent always is,
    /// unless its field scrolls (`kept`); a hand card only while it glides or pops, as the hand
    /// scrolls and hides what is out of view.
    pub table: bool,
    /// A permanent in a field that scrolls: at rest it is kept to the field, which cuts it
    /// at its edges; only gliding or lifted does it paint past them.
    pub kept: bool,
    /// Drawn faintly: a hand card being dragged, in the place it would drop into.
    pub ghost: bool,
    /// A hand card: the part of the place it lies in that no later card covers. Popped, the
    /// card still holds it, so the pointer left at its foot stays on it rather than on the
    /// card before it that the rise uncovered; the rest of the place is the next card's.
    pub own_place: Option<Rect>,
}

/// How much a popped hand card grows, and how far it rises, as parts of its size.
pub const POP_GROW: f32 = 0.22;
pub const POP_RISE: f32 = 0.28;

/// How far a card's rings reach outside it: the outer ring of a choice, its margin and stroke.
/// Whatever holds cards leaves this much room around them, so no ring is cut off.
pub const RING_REACH: f32 = 12.0;

/// Whether the left press in progress, or the one just let go, was cancelled while held: by
/// Escape, by another button's press or by the pointer leaving (a cancelled touch). egui counts
/// a press and release within 0.8 s as a click whatever happens between, so a card would be
/// played on the release (seen on Windows, 2026-12-09: Escape mid-press, and Fire // Ice was
/// cast). It holds until the next left press. Every card asks, each frame; the answer is the
/// same however often it is asked.
pub(crate) fn press_cancelled(context: &egui::Context) -> bool {
    let id = egui::Id::new("left-press-cancelled");
    let (down, pressed, released, cancel) = context.input(|input| {
        let pointer = &input.pointer;
        let pressed = pointer.primary_pressed();
        (
            pointer.button_down(egui::PointerButton::Primary),
            pressed,
            pointer.primary_released(),
            input.key_pressed(egui::Key::Escape)
                || pointer.latest_pos().is_none()
                || (pointer.any_pressed() && !pressed),
        )
    });
    let was = context
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false);
    let cancelled = if pressed {
        false
    } else if down && cancel {
        true
    } else {
        // Kept through the release's frame, where egui reports the click.
        was && (down || released)
    };
    if cancelled != was {
        context.data_mut(|data| data.insert_temp(id, cancelled));
    }
    cancelled
}

/// A hand card's rectangle popped out by `pop` (0 to 1): larger, standing on its bottom centre
/// and lifted.
pub fn popped(rect: Rect, pop: f32) -> Rect {
    if pop <= 0.0 {
        return rect;
    }
    let size = rect.size() * (1.0 + POP_GROW * pop);
    Rect::from_min_size(
        pos2(
            rect.center().x - size.x / 2.0,
            rect.bottom() - size.y - rect.height() * POP_RISE * pop,
        ),
        size,
    )
}

/// How long the burst of light lasts where a permanent lands.
pub const LANDING_SECONDS: f32 = 0.8;

/// [`LANDING_SECONDS`] at the chosen animation speed.
pub fn landing_seconds() -> f32 {
    crate::effects::seconds_f32(LANDING_SECONDS)
}

/// A card's footprint: upright, or landscape when tapped.
pub fn slot_size(width: f32, tapped: bool) -> Vec2 {
    shaped_size(width, CARD_ASPECT, tapped)
}

/// Height over width of a compact battlefield card: the art's own shape, as XMage Nexus's
/// compact tiles have the shape of Scryfall's art crop, so the whole art shows unzoomed.
pub const COMPACT_ASPECT: f32 = 0.75;

/// Height over width of a permanent on the battlefield: a card, or its art when compact.
pub fn battlefield_aspect() -> f32 {
    if COMPACT.load(std::sync::atomic::Ordering::Relaxed) {
        COMPACT_ASPECT
    } else {
        CARD_ASPECT
    }
}

/// A permanent's footprint on the battlefield, turned sideways when tapped.
pub fn permanent_size(width: f32, tapped: bool) -> Vec2 {
    shaped_size(width, battlefield_aspect(), tapped)
}

fn shaped_size(width: f32, aspect: f32, tapped: bool) -> Vec2 {
    let height = (width * aspect).round();
    if tapped {
        Vec2::new(height, width)
    } else {
        Vec2::new(width, height)
    }
}

/// The double-faced cards turned to their other face on the table (a set of card ids in the
/// egui memory).
const TURNED_FACES: &str = "turned-faces";

/// A button at a card's top left (see `CardDraw::card_buttons`).
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum CardButton {
    Day,
    Night,
    Copy,
    Mutate,
}

impl CardButton {
    /// What the button is called to a screen reader.
    fn label(self) -> &'static str {
        match self {
            Self::Day | Self::Night => "Turn to the other face",
            Self::Copy => "See the card itself",
            Self::Mutate => "See the mutate stack",
        }
    }
}

/// Where a card is drawn: its upright rectangle, turned about a pivot. XMage turns a tapped card
/// a quarter clockwise about the centre of the square the upright and tapped card share at the
/// bottom left, so the footprint keeps its bottom-left corner, the top edge ends on the right
/// and the P/T box at the bottom left.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub upright: Rect,
    pub pivot: Pos2,
    pub angle: f32,
    /// How far a flip card is turned over, 0 to 1 (180°): its picture turns about its centre.
    pub spin: f32,
    /// The picture's width as a part of the card's, 0 to 1: it narrows to nothing and widens
    /// again as a card transforms, as the stock client turns one over.
    pub squash: f32,
}

impl Pose {
    /// `slot` is the card's footprint, landscape when it is tapped; `turn` runs from 0
    /// (upright) to 1 (tapped).
    pub fn new(slot: Rect, tapped: bool, turn: f32) -> Self {
        let (width, height) = if tapped {
            (slot.height(), slot.width())
        } else {
            (slot.width(), slot.height())
        };
        let upright = Rect::from_min_size(
            pos2(slot.left(), slot.bottom() - height),
            vec2(width, height),
        );
        Self {
            upright,
            pivot: pos2(upright.left() + width / 2.0, upright.bottom() - width / 2.0),
            angle: turn.clamp(0.0, 1.0) * FRAC_PI_2,
            spin: 0.0,
            squash: 1.0,
        }
    }

    /// Maps a point in the card's own upright coordinates (0 to 1) onto the screen.
    pub fn point(&self, u: f32, v: f32) -> Pos2 {
        let point = self.upright.min + vec2(u * self.upright.width(), v * self.upright.height());
        self.pivot + Rot2::from_angle(self.angle) * (point - self.pivot)
    }

    pub fn corners(&self, margin: f32) -> Vec<Pos2> {
        let (du, dv) = (
            margin / self.upright.width(),
            margin / self.upright.height(),
        );
        vec![
            self.point(-du, -dv),
            self.point(1.0 + du, -dv),
            self.point(1.0 + du, 1.0 + dv),
            self.point(-du, 1.0 + dv),
        ]
    }

    pub fn bounds(&self) -> Rect {
        Rect::from_points(&self.corners(0.0))
    }

    fn square(&self) -> bool {
        let turn = self.angle / FRAC_PI_2;
        (turn - turn.round()).abs() < 0.001
    }

    fn translate(self, offset: Vec2) -> Self {
        Self {
            upright: self.upright.translate(offset),
            pivot: self.pivot + offset,
            ..self
        }
    }
}

pub struct CardDraw<'a> {
    pub images: &'a mut CardImages,
    pub positions: &'a mut Positions,
    pub motion: &'a mut Motion,
}

impl CardDraw<'_> {
    /// Lays out one card and returns whether it was clicked.
    pub fn card(&mut self, ui: &mut egui::Ui, card: &GameCard, width: f32, look: Look) -> bool {
        let size = if look.battlefield {
            permanent_size(width, card.tapped)
        } else {
            slot_size(width, false)
        };
        let (_, rect) = ui.allocate_space(size);
        self.card_at(ui, rect, card, look)
    }

    /// Draws a card whose layout puts it at `target`, gliding there from where it was.
    pub fn card_at(
        &mut self,
        ui: &mut egui::Ui,
        target: Rect,
        card: &GameCard,
        look: Look,
    ) -> bool {
        self.sensed_card_at(ui, target, card, look, Sense::click())
            .0
    }

    /// A card that can also be dragged, as hand cards are; returns whether it was chosen and
    /// its response.
    pub fn draggable_card_at(
        &mut self,
        ui: &mut egui::Ui,
        target: Rect,
        card: &GameCard,
        look: Look,
    ) -> (bool, egui::Response) {
        self.sensed_card_at(ui, target, card, look, Sense::click_and_drag())
    }

    /// Paints a card under the pointer above everything else, as one being dragged.
    pub fn floating(&mut self, context: &egui::Context, card: &GameCard, rect: Rect, look: Look) {
        let sideways = card.tapped && rect.width() > rect.height();
        let pixels = copy_width(rect, sideways, compact(look)) * context.pixels_per_point();
        let texture = self.images.texture_for(card, pixels);
        let painter = context.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("dragged-card"),
        ));
        let time = context.input(|input| input.time);
        painter.rect_filled(
            rect.translate(vec2(0.0, 8.0)).expand(2.0),
            rect.width() * 0.05,
            egui::Color32::from_black_alpha(110),
        );
        paint_card(
            &painter,
            // A tapped permanent flies as it lay, sideways, rather than stretched upright into
            // its landscape footprint.
            &if sideways {
                Pose::new(rect, true, 1.0)
            } else {
                Pose::new(rect, false, 0.0)
            },
            card,
            look,
            texture.as_ref(),
            1.0,
            time,
        );
    }

    /// The stock client's buttons at a card's top left: turn a double-faced card to its
    /// other face, see the card a copy is, see the cards a mutated creature is merged with.
    /// The last two open the inspector, which shows them.
    fn card_buttons(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        card: &GameCard,
        turned: bool,
    ) {
        let size = (rect.width().min(rect.height()) * 0.18).clamp(12.0, 22.0);
        let mut at = rect.min + vec2(rect.width() / 20.0, rect.height() / 10.0);
        let mut button = |ui: &mut egui::Ui, what: CardButton, hint: &str| {
            let place = Rect::from_min_size(at, vec2(size, size));
            at.y += size + 4.0;
            let response = ui
                // It takes drags too, so a press on it is never the card's (a hand card's
                // press is kept as a click on the card).
                .interact(
                    place,
                    ui.id().with(("card-button", card.id, what)),
                    Sense::click_and_drag(),
                )
                .on_hover_text(hint);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, what.label())
            });
            let centre = place.center();
            let radius = size / 2.0;
            let fill = if response.hovered() {
                theme::HOVER
            } else {
                Color32::from_black_alpha(190)
            };
            painter.circle(centre, radius, fill, Stroke::new(1.0_f32, theme::MUTED));
            let glyph = radius * 0.55;
            match what {
                CardButton::Day => {
                    painter.circle_filled(centre, glyph * 0.6, theme::WARNING);
                    for ray in 0..8 {
                        let angle = ray as f32 * std::f32::consts::FRAC_PI_4;
                        let along = vec2(angle.cos(), angle.sin());
                        painter.line_segment(
                            [centre + along * glyph * 0.8, centre + along * glyph * 1.1],
                            Stroke::new(1.2_f32, theme::WARNING),
                        );
                    }
                }
                CardButton::Night => {
                    painter.circle_filled(centre, glyph, theme::TEXT);
                    painter.circle_filled(centre + vec2(glyph * 0.5, -glyph * 0.3), glyph, fill);
                }
                CardButton::Copy => {
                    let leaf = vec2(glyph * 1.1, glyph * 1.4);
                    for shift in [
                        vec2(-glyph * 0.3, -glyph * 0.3),
                        vec2(glyph * 0.3, glyph * 0.3),
                    ] {
                        painter.rect_stroke(
                            Rect::from_center_size(centre + shift, leaf),
                            1.0,
                            Stroke::new(1.2_f32, theme::TEXT),
                            StrokeKind::Middle,
                        );
                    }
                }
                CardButton::Mutate => {
                    for row in [-1.0, 0.0, 1.0] {
                        let y = centre.y + row * glyph * 0.6;
                        painter.line_segment(
                            [pos2(centre.x - glyph, y), pos2(centre.x + glyph, y)],
                            Stroke::new(1.5_f32, theme::TEXT),
                        );
                    }
                }
            }
            response.clicked()
        };
        if card.other_face.is_some() && !card.face_down {
            let showing_back = card.transformed != turned;
            let what = if showing_back {
                CardButton::Night
            } else {
                CardButton::Day
            };
            if button(
                ui,
                what,
                "A double-faced card: click to turn it to its other face here, or turn the \
                 mouse wheel down over it to see that face.",
            ) {
                ui.ctx().data_mut(|data| {
                    let turned_faces =
                        data.get_temp_mut_or_default::<HashSet<Uuid>>(egui::Id::new(TURNED_FACES));
                    if !turned_faces.remove(&card.id) {
                        turned_faces.insert(card.id);
                    }
                });
            }
        }
        if card.copy_of.is_some()
            && button(
                ui,
                CardButton::Copy,
                "A copy: click to see the card itself, or turn the mouse wheel down over it.",
            )
        {
            self.positions.inspected = Some(card.id);
        }
        if !card.mutated_with.is_empty()
            && button(
                ui,
                CardButton::Mutate,
                "Mutated: click to see the cards of its mutate stack, or turn the mouse wheel \
                 down over it.",
            )
        {
            self.positions.inspected = Some(card.id);
        }
    }

    fn sensed_card_at(
        &mut self,
        ui: &mut egui::Ui,
        target: Rect,
        card: &GameCard,
        look: Look,
        sense: Sense,
    ) -> (bool, egui::Response) {
        let tapped = look.battlefield && card.tapped;
        // A double-faced card turned to its other face by its face button shows that face on
        // the table, a view of this client only, as the stock client's day and night button.
        let turnable = card.other_face.is_some() && !card.face_down;
        let turned = turnable
            && ui.ctx().data_mut(|data| {
                data.get_temp_mut_or_default::<HashSet<Uuid>>(egui::Id::new(TURNED_FACES))
                    .contains(&card.id)
            });
        let turned_face = card
            .other_face
            .as_deref()
            .filter(|_| turned)
            .map(|face| GameCard {
                id: card.id,
                tapped: card.tapped,
                damage: card.damage,
                counters: card.counters.clone(),
                attached_to: card.attached_to,
                entered: card.entered,
                ..face.clone()
            });
        let viewed = turned_face.as_ref().unwrap_or(card);
        let placed = self.motion.place(card.id, target, tapped);
        let rect = popped(placed.rect, look.pop);
        let gliding = (placed.rect.min - target.min).length() > 0.5
            || (placed.rect.max - target.max).length() > 0.5;
        let free = look.table && ((look.battlefield && !look.kept) || gliding || look.pop > 0.0);
        let clip = if free {
            ui.ctx().content_rect()
        } else {
            ui.clip_rect()
        };
        // Every card takes clicks: a left click chooses a legal choice, and a right-click opens
        // the inspector.
        let id = ui.id().with(("card", card.id));
        // A popped hand card still holds the place it rose from: the pointer left at its foot
        // is on it, not on the card before it that the rise uncovered, which then showed its
        // preview and took the click while this one looked chosen (seen on Windows, 2026-12-09).
        // Its own part of that place is a widget of its own: a rectangle holding both the
        // popped card and that part would also hold the foot of the next card, which is drawn
        // there (the review of 2026-12-10).
        let response = ui.interact(rect, id, sense);
        let response = match look.own_place {
            Some(place) if look.pop > 0.0 => {
                let foot = ui.interact(place, id.with("foot"), sense);
                // A drag begun at the foot is the card's, so it carries on as the card pops in
                // and out and the foot goes.
                if foot.drag_started() {
                    ui.ctx().set_dragged_id(id);
                }
                response.union(foot)
            }
            _ => response,
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, look.selectable, &card.name)
        });
        let visible = ui.is_visible() && clip.intersects(rect.expand(12.0));
        let table_pixels = copy_width(rect, tapped, compact(look)) * ui.ctx().pixels_per_point();
        let texture = if visible {
            self.positions.cards.insert(card.id, rect);
            self.images.texture_for(viewed, table_pixels)
        } else {
            None
        };
        let hovered = response.hovered();
        if hovered {
            self.positions.hovered = Some(card.id);
        }
        if visible {
            let context = ui.ctx().clone();
            // Pictures turn smoothly; text tiles snap, since egui can't turn text.
            // Both follow the Animations setting: no movement leaves a card upright or turned
            // at once, and unlifted.
            let moves = crate::effects::moves();
            let turn = if moves && texture.is_some() {
                context.animate_bool_with_time(
                    id.with("tap"),
                    tapped,
                    crate::effects::seconds_f32(0.22),
                )
            } else {
                f32::from(u8::from(tapped))
            };
            let lift = if moves {
                context.animate_bool_with_time(
                    id.with("lift"),
                    hovered,
                    crate::effects::seconds_f32(0.12),
                )
            } else {
                0.0
            };
            let mut pose = Pose::new(rect, tapped, turn).translate(vec2(0.0, -6.0 * lift));
            if look.battlefield && texture.is_some() {
                let seconds = |base| {
                    if moves {
                        crate::effects::seconds_f32(base)
                    } else {
                        0.0
                    }
                };
                pose.spin =
                    context.animate_bool_with_time(id.with("flip"), card.flipped, seconds(0.3));
                // The picture narrows to nothing and widens again with the face it turned to.
                let over = context.animate_bool_with_time(
                    id.with("transform"),
                    card.transformed != turned,
                    seconds(0.4),
                );
                pose.squash = (1.0 - 2.0 * over).abs();
            }
            let mut painter = ui.painter().clone();
            painter.set_clip_rect(clip);
            painter.multiply_opacity(placed.opacity * if look.ghost { 0.3 } else { 1.0 });
            let time = context.input(|input| input.time);
            paint_card(&painter, &pose, viewed, look, texture.as_ref(), lift, time);
            if look.table && rect.width().min(rect.height()) >= 50.0 {
                self.card_buttons(ui, &painter, rect, card, turned);
            }
        }
        // Asked on every frame, so it sees the Escape or other press while the button is held.
        let cancelled = press_cancelled(ui.ctx());
        let chosen = look.selectable && response.clicked() && !cancelled;
        // Only a right-click opens the inspector (the operator, 2026-11-28): a left click is
        // for playing, so a click that XMage doesn't take does nothing rather than open a window.
        if response.secondary_clicked() {
            self.positions.inspected = Some(card.id);
        }
        // After the pointer rests on a card a moment, its picture shows enlarged beside its
        // text, as MTG Arena's hover does and the stock client's Alt+E and mouse wheel do.
        // The wheel's page goes when the pointer leaves the card, so it opens on the card
        // itself next time, as the stock client's wheel starts from the card on each hover.
        let page_id = egui::Id::new("preview-page");
        if !hovered {
            ui.ctx().data_mut(|data| {
                if data
                    .get_temp::<(Uuid, usize)>(page_id)
                    .is_some_and(|(shown, _)| shown == card.id)
                {
                    data.remove::<(Uuid, usize)>(page_id);
                }
            });
        }
        // Alt+E and Alt+S let go, the wait starts again, as the stock client hides the
        // enlarged card on the keys' release: the time since then counts as the pointer's
        // rest. Followed on every card, so a release off the cards counts too.
        let (enlarge, alternate) = enlarge_keys(ui);
        let held_id = egui::Id::new("enlarge-keys-held");
        let now = ui.input(|input| input.time);
        let (was_held, released_at) = ui
            .ctx()
            .data(|data| data.get_temp::<(bool, f64)>(held_id))
            .unwrap_or((false, f64::NEG_INFINITY));
        let held = enlarge || alternate;
        let released_at = if was_held && !held { now } else { released_at };
        ui.ctx()
            .data_mut(|data| data.insert_temp(held_id, (held, released_at)));
        if hovered && !self.positions.no_preview {
            // None while card pop-ups are off; Alt+E and Alt+S still show the card.
            let delay = crate::theme::card_delay();
            let still = ui.input(|input| input.pointer.time_since_last_movement());
            // The enlarged picture has a copy of its own, made for its pixels and asked for
            // from the moment the pointer is on the card, so it is ready when it shows: the
            // card's own copy, stretched, was blurred (0.2.0-rc.4, seen by the owner).
            // The mouse wheel over a permanent turns to what goes with it, as the stock
            // client's wheel does: down to a double-faced card's other face, a face-down
            // card's real card, the card a copy is, the cards a mutated creature is merged
            // with; up back to the card.
            // A card turned by its face button shows that face enlarged and its own face one
            // turn of the wheel down (or with Alt+S), as the stock client's day and night
            // button changes the card its pop-up reads (`CardPanel.toggleTransformed`).
            let mut related = card.related();
            if turned_face.is_some()
                && let Some(first) = related.first_mut()
            {
                *first = ("Other face", card);
            }
            let mut page = ui
                .ctx()
                .data(|data| data.get_temp::<(Uuid, usize)>(page_id))
                .filter(|(shown, _)| *shown == card.id)
                .map_or(0, |(_, page)| page);
            if look.battlefield && !related.is_empty() {
                let wheel = ui.input(|input| input.raw_scroll_delta.y);
                if wheel < 0.0 {
                    page = (page + 1).min(related.len());
                } else if wheel > 0.0 {
                    page = page.saturating_sub(1);
                }
            }
            ui.ctx()
                .data_mut(|data| data.insert_temp(page_id, (card.id, page)));
            // Holding Alt+E shows the card enlarged at once, and Alt+S what goes with it (the
            // other face, the real card, the copied card), as the stock client's keys do; let
            // go, the preview is as before.
            let still = still.min((now - released_at) as f32);
            let page = if alternate && !related.is_empty() {
                1
            } else if enlarge {
                0
            } else {
                page
            };
            let (what, shown) = match page.checked_sub(1).and_then(|index| related.get(index)) {
                Some((what, other)) => (Some(*what), *other),
                None => (None, viewed),
            };
            // Your own face-down card shows the card it really is; another's, the card back.
            let picture = if texture.is_some() {
                let pixels = enlarged_width() * ui.ctx().pixels_per_point();
                let pictured = shown
                    .other_face
                    .as_deref()
                    .filter(|_| shown.face_down)
                    .unwrap_or(shown);
                self.images.texture_fixed(pictured, pixels)
            } else {
                None
            };
            if delay.is_some_and(|delay| still >= delay) || enlarge || alternate {
                // Missing at the enlarged size or, when the table's own copy couldn't be had
                // (so no enlarged copy was asked for), at the table's.
                let pictured = shown
                    .other_face
                    .as_deref()
                    .filter(|_| shown.face_down)
                    .unwrap_or(shown);
                let missing = picture.is_none()
                    && (self
                        .images
                        .missing(pictured, enlarged_width() * ui.ctx().pixels_per_point())
                        || self.images.missing(pictured, table_pixels));
                show_preview(
                    ui.ctx(),
                    id,
                    rect,
                    Preview {
                        card: shown,
                        what,
                        picture: picture.as_ref(),
                        missing,
                    },
                    &mut self.images.icons,
                );
            } else if let Some(delay) = delay {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f32(delay - still));
            }
        }
        (chosen, response)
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
            let look = look(card);
            let rect = rect.translate(area.min.to_vec2());
            if self.card_at(ui, rect, card, look) {
                clicked = Some(card.id);
            }
        }
        clicked
    }
}

/// The range card sizes are fitted from, in points. The small end keeps crowded boards fully
/// visible; the board never scrolls.
pub const FIT_WIDTHS: std::ops::RangeInclusive<f32> = 24.0..=240.0;
/// Space inside a seat's region around its content.
pub const SEAT_MARGIN: f32 = 12.0;
/// Spacing after each row of permanents.
const ROW_CHROME: f32 = 12.0;
/// The title over an opened zone and the spacing after it.
const ZONE_CHROME: f32 = 26.0;
/// Opened zones show their cards at this share of the battlefield size.
pub const ZONE_SCALE: f32 = 0.7;
pub const ROW_GAP: Vec2 = Vec2::new(10.0, 10.0);

/// Fixed regions for the seats: two players split the table into halves, more players sit two
/// to a line, and an odd last seat (the local player) spans its line. Seats keep their regions
/// whatever happens on the stack, so boards never shift.
pub fn seat_regions(area: Rect, seats: usize, gap: f32) -> Vec<Rect> {
    if seats <= 2 {
        let count = seats.max(1) as f32;
        let height = (area.height() - gap * (count - 1.0)) / count;
        return (0..seats)
            .map(|index| {
                Rect::from_min_size(
                    pos2(area.left(), area.top() + index as f32 * (height + gap)),
                    vec2(area.width(), height),
                )
            })
            .collect();
    }
    let lines = seats.div_ceil(2);
    let height = (area.height() - gap * (lines as f32 - 1.0)) / lines as f32;
    let half = (area.width() - gap) / 2.0;
    (0..seats)
        .map(|index| {
            let (line, column) = (index / 2, index % 2);
            let top = area.top() + line as f32 * (height + gap);
            if index == seats - 1 && column == 0 {
                Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), height))
            } else {
                Rect::from_min_size(
                    pos2(area.left() + column as f32 * (half + gap), top),
                    vec2(half, height),
                )
            }
        })
        .collect()
}

/// The height a seat's battlefield needs at a card width: its permanent rows and the cards of
/// any opened zone. The player's name, life and counts sit in the seat's sidebar.
pub fn seat_height(
    width: f32,
    inner: f32,
    seat: &GamePlayer,
    top: bool,
    open_zones: &[usize],
    role: &impl Fn(Uuid) -> PileRole,
) -> f32 {
    let mut too_wide = false;
    let permanents: f32 = rows(seat, top, role)
        .iter()
        .map(|row| {
            let sizes: Vec<_> = row.iter().map(|slot| slot_rects(slot, width).0).collect();
            // A pile or a tapped card wider than the seat would run out of it at the side,
            // as one did in a tall window whose height let the cards grow.
            too_wide |= sizes.iter().any(|size| size.x > inner + 0.5);
            let sections: Vec<u8> = row.iter().map(|slot| slot.section).collect();
            section_flow_rects(inner, &sizes, &sections, ROW_GAP).1 + ROW_CHROME
        })
        .sum();
    if too_wide || slot_size(width * zone_scale(), false).x > inner + 0.5 {
        return f32::INFINITY;
    }
    let zones: f32 = open_zones
        .iter()
        .map(|count| {
            let sizes = vec![slot_size(width * zone_scale(), false); *count];
            ZONE_CHROME + flow_rects(inner, &sizes, Vec2::new(8.0, 10.0)).1
        })
        .sum();
    permanents.max(18.0) + zones
}

/// The largest card width, in steps of two points, whose content fits `available`.
pub fn fit_width(available: Vec2, measure: impl Fn(f32, f32) -> f32) -> f32 {
    fit_width_within(available, FIT_WIDTHS, measure)
}

/// The largest card width within `widths`, in steps of two points, whose content fits
/// `available`.
pub fn fit_width_within(
    available: Vec2,
    widths: std::ops::RangeInclusive<f32>,
    measure: impl Fn(f32, f32) -> f32,
) -> f32 {
    let mut width = *widths.end();
    while width > *widths.start() && measure(width, available.x) > available.y {
        width -= 2.0;
    }
    width
}

/// The widths permanents fit within, with the battlefield size applied: stock's slider sets
/// the size its cards grow to and shrink from.
pub fn battlefield_widths() -> std::ops::RangeInclusive<f32> {
    let factor = crate::sizes::factor(crate::sizes::Area::Battlefield);
    (*FIT_WIDTHS.start() * factor).max(16.0)..=*FIT_WIDTHS.end() * factor
}

/// How large an opened graveyard or exile shows beside the permanents, with the other zones'
/// size applied.
pub fn zone_scale() -> f32 {
    ZONE_SCALE * crate::sizes::factor(crate::sizes::Area::OtherZones)
}

/// The stack as a pile of `count` cards in an area: the cards' width and how far each older card
/// shows above the next. The top card is as wide as fits, up to a readable size; older cards
/// show their name strip, closer together when the pile is tall.
pub fn pile_layout(area: Vec2, count: usize) -> (f32, f32) {
    let behind = count.saturating_sub(1) as f32;
    let width_for = |peek: f32| area.y / (CARD_ASPECT * (1.0 + peek * behind));
    let mut peek = STACK_PEEK;
    let largest = STACK_TOP_WIDTH * crate::sizes::factor(crate::sizes::Area::HandAndStack);
    let mut width = width_for(peek).min(area.x).min(largest);
    if width < STACK_MIN_PILE_WIDTH && behind > 0.0 {
        peek = STACK_PEEK_TIGHT;
        width = width_for(peek).min(area.x).min(largest);
    }
    let width = width.max(STACK_MIN_PILE_WIDTH.min(area.x));
    (width, width * CARD_ASPECT * peek)
}

/// The largest upright card width, up to `largest`, at which titled sections holding these
/// numbers of cards all fit `area`, each section taking `title` points above its cards.
pub fn fit_sections(area: Vec2, counts: &[usize], title: f32, largest: f32) -> f32 {
    fit_width(area, |width, area_width| {
        if width > largest {
            return f32::INFINITY;
        }
        counts
            .iter()
            .map(|count| {
                let sizes = vec![slot_size(width, false); *count];
                title + flow_rects(area_width, &sizes, Vec2::new(8.0, 10.0)).1
            })
            .sum()
    })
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

/// The extra room between two sections of a battlefield row (creatures; commanders,
/// planeswalkers and battles; artifacts, enchantments and the rest), on top of the usual gap.
pub const SECTION_GAP: f32 = 22.0;

/// [`flow_rects`] for a row in sections: each item names its section, and where one section
/// follows another on a line there is [`SECTION_GAP`] more room between them, so the sections
/// read as zones one after another from the left (the owner, 2026-12-01: pinning one to the right
/// edge left a gap in a wide window). Lines wrap as `flow_rects` wraps.
pub fn section_flow_rects(
    width: f32,
    sizes: &[Vec2],
    sections: &[u8],
    gap: Vec2,
) -> (Vec<Rect>, f32) {
    let mut rects: Vec<Rect> = Vec::with_capacity(sizes.len());
    let (mut x, mut top, mut line_height, mut line_start) = (0.0_f32, 0.0_f32, 0.0_f32, 0);
    let settle = |rects: &mut [Rect], height: f32| {
        for rect in rects {
            *rect = rect.translate(Vec2::new(0.0, height - rect.height()));
        }
    };
    for (index, size) in sizes.iter().enumerate() {
        let new_section = index > 0 && sections.get(index) != sections.get(index - 1);
        let extra = if x > 0.0 && new_section {
            SECTION_GAP
        } else {
            0.0
        };
        if x > 0.0 && x + extra + size.x > width {
            settle(&mut rects[line_start..], line_height);
            top += line_height + gap.y;
            (x, line_height, line_start) = (0.0, 0.0, rects.len());
        } else {
            x += extra;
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

/// Allocates the space [`section_flow_rects`] needs and returns screen rectangles.
pub fn section_flow(ui: &mut egui::Ui, sizes: &[Vec2], sections: &[u8], gap: Vec2) -> Vec<Rect> {
    let width = ui.available_width().max(1.0);
    let (rects, height) = section_flow_rects(width, sizes, sections, gap);
    let (_, area) = ui.allocate_space(Vec2::new(width, height));
    rects
        .into_iter()
        .map(|rect| rect.translate(area.min.to_vec2()))
        .collect()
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
    painter: &egui::Painter,
    pose: &Pose,
    card: &GameCard,
    look: Look,
    texture: Option<&TextureHandle>,
    lift: f32,
    time: f64,
) {
    let bounds = pose.bounds();
    let width = pose.upright.width();
    painter.add(
        Shadow {
            offset: [0, (3.0 + 7.0 * lift) as i8],
            blur: (10.0 + 16.0 * lift) as u8,
            spread: 0,
            color: Color32::from_black_alpha((95.0 + 60.0 * lift) as u8),
        }
        .as_shape(bounds, 7),
    );
    // A face-down card's picture is the Magic card back (see `CardImages::card_back`); the
    // drawn back stands in until it is at hand.
    if card.face_down && texture.is_none() {
        paint_back(painter, bounds);
    } else if let Some(texture) = texture {
        // Compact battlefield cards show the art, the name over it, as XMage Nexus offers.
        let compact = compact(look);
        let pixels = painter.pixels_per_point();
        let mut mesh = if compact {
            // On whole pixels, so the copy's pixels match the screen's one for one.
            let upright = Rect::from_min_size(
                pose.upright.min,
                (pose.upright.size() * pixels).round() / pixels,
            );
            let part = art_cover(upright);
            let part = on_texels(part, texture.size(), upright.size() * pixels);
            picture_part_mesh(texture.id(), upright, part)
        } else {
            picture_mesh(texture.id(), fitted(pose.upright, texture.size(), pixels))
        };
        // A flip card flipped lies turned over, and a transforming card narrows and widens,
        // each about the card's centre, before it turns with tapping.
        let centre = pose.upright.center();
        if pose.squash < 1.0 {
            for vertex in &mut mesh.vertices {
                vertex.pos.x = centre.x + (vertex.pos.x - centre.x) * pose.squash;
            }
        }
        if pose.spin > 0.0 {
            mesh.rotate(Rot2::from_angle(pose.spin * PI), centre);
        }
        mesh.rotate(Rot2::from_angle(pose.angle), pose.pivot);
        // Upright or tapped, the copy lies on whole pixels; turning, it can't.
        let settled = (pose.spin == 0.0 || pose.spin == 1.0) && pose.squash == 1.0;
        if settled && (pose.angle == 0.0 || pose.angle == FRAC_PI_2) {
            on_pixels(&mut mesh, pixels);
        }
        painter.add(Shape::mesh(mesh));
        // The name reads level on a card upright or turned, and waits while it turns.
        if compact && pose.square() {
            name_bar(
                painter,
                if pose.angle == 0.0 {
                    pose.upright
                } else {
                    bounds
                },
                pose.upright.width() * CORNER_RADIUS,
                &card.name,
            );
        }
    } else {
        paint_text_card(painter, bounds, card);
    }
    // An ability, as MTG Arena shows one on the stack: its source's picture, with "Ability"
    // and the ability's own text over the lower part.
    if card.ability && !card.face_down && texture.is_some() && pose.angle == 0.0 {
        ability_panel(painter, pose.upright, card);
    }

    // Overlays stay above the bottom strip, which carries the artist and copyright lines
    // that Scryfall's image guidelines say must not be covered.
    let point = |u, v| pose.point(u, v);
    let font = (width * 0.115).clamp(9.0, 15.0);
    if look.battlefield && card.summoning_sickness && card.is_creature() {
        for (start, end) in [((0.16, 0.14), (0.84, 0.54)), ((0.84, 0.14), (0.16, 0.54))] {
            let line = [point(start.0, start.1), point(end.0, end.1)];
            painter.line_segment(
                line,
                Stroke::new(width * 0.07, Color32::from_black_alpha(140)),
            );
            painter.line_segment(
                line,
                Stroke::new(width * 0.03, Color32::from_white_alpha(200)),
            );
        }
    }
    if look.battlefield {
        keyword_row(painter, pose, &keywords::of_card(card));
    }
    // Tags on the top edge: came onto the battlefield this turn, as XMage Nexus marks it, and
    // XMage's own icons for the card, as the stock client draws them over it.
    let mut tags: Vec<(String, Color32)> = Vec::new();
    if look.battlefield && card.entered {
        tags.push(("New".into(), theme::ACCENT.gamma_multiply(0.9)));
    }
    tags.extend(icon_tags(card));
    tag_row(painter, point(0.5, 0.0), &tags, font * 0.85);
    let loyalty = card.stats.ends_with("loyalty");
    // A card without power and toughness, loyalty or defense shows its counter's number in
    // that corner, as Chalice of the Void's charge counters; the name is in its text.
    let corner = corner_counter(card);
    for (index, (name, count)) in card
        .counters
        .iter()
        .filter(|(name, _)| !(loyalty && name.eq_ignore_ascii_case("loyalty")))
        .filter(|(name, _)| corner.is_none_or(|(corner, _)| corner != name))
        .take(4)
        .enumerate()
    {
        badge(
            painter,
            point(0.08, 0.2 + 0.1 * index as f32),
            Align2::LEFT_CENTER,
            &format!("{name} ×{count}"),
            Color32::from_rgba_unmultiplied(20, 26, 36, 235),
            font,
        );
    }
    // Damage counts against toughness on the stats badge (below); a badge of its own only
    // where the stats aren't plain numbers.
    let damaged = damaged_stats(card);
    if card.damage > 0 && damaged.is_none() {
        badge(
            painter,
            point(0.6, 0.885),
            Align2::CENTER_CENTER,
            &format!("{} dmg", card.damage),
            Color32::from_rgb(185, 38, 38),
            font,
        );
    }
    if let Some((_, count)) = corner {
        badge(
            painter,
            point(0.85, 0.885),
            Align2::CENTER_CENTER,
            &count.to_string(),
            Color32::from_rgb(24, 24, 24),
            font,
        );
    }
    if let Some((text, fill)) = stats_badge(&card.stats) {
        // Power and toughness above the printed card's are green and below it red, as XMage
        // Nexus marks them, each with a small triangle up or down; the printed values show on
        // hover. Damage lowers the toughness shown, in red, until XMage clears it at the end of
        // the turn.
        match (damaged, stat_changes(card), text.split_once('/')) {
            (Some((power, toughness, power_change)), _, _) => {
                marked_stats_badge(
                    painter,
                    point(0.85, 0.885),
                    (&power, &toughness),
                    (power_change, std::cmp::Ordering::Less),
                    fill,
                    font,
                );
            }
            (None, Some(changes), Some(numbers)) => {
                marked_stats_badge(painter, point(0.85, 0.885), numbers, changes, fill, font);
            }
            _ => badge(
                painter,
                point(0.85, 0.885),
                Align2::CENTER_CENTER,
                &text,
                fill,
                font,
            ),
        }
    }

    // Attackers glow red and blockers blue; legal choices breathe in the accent colour.
    let role = if look.attacking {
        Some(ATTACK)
    } else if look.blocking {
        Some(BLOCK)
    } else {
        None
    };
    let ring = |margin: f32, thickness: f32, color: Color32| {
        if pose.square() {
            painter.rect_stroke(
                bounds.expand(margin),
                6.0_f32 + margin,
                Stroke::new(thickness, color),
                StrokeKind::Outside,
            );
        } else {
            painter.add(Shape::closed_line(
                pose.corners(margin),
                Stroke::new(thickness, color),
            ));
        }
    };
    if let Some(color) = role {
        ring(5.0, 7.0, color.gamma_multiply(0.25));
        ring(2.0, 2.5, color);
    } else if look.fresh && !look.chosen && !look.selectable {
        // New since your last turn: a soft gold halo, as MTG Arena marks what just arrived.
        ring(5.0, 7.0, theme::WARNING.gamma_multiply(0.18));
        ring(2.0, 2.0, theme::WARNING.gamma_multiply(0.8));
    }
    if look.chosen {
        // A steady double ring and a check mark: picked, and still clickable to unpick.
        let margin = if role.is_some() { 7.0 } else { 3.0 };
        ring(margin + 3.0, 6.0, theme::ACCENT.gamma_multiply(0.35));
        ring(margin, 3.0, theme::ACCENT);
        let badge = pose.point(0.84, 0.12);
        let radius = (pose.upright.width() * 0.11).clamp(7.0, 14.0);
        painter.circle_filled(badge, radius, theme::ACCENT);
        // A check mark drawn as two strokes, since the bundled fonts have no check glyph.
        let r = radius;
        painter.line(
            vec![
                badge + vec2(-0.5 * r, 0.0),
                badge + vec2(-0.12 * r, 0.42 * r),
                badge + vec2(0.52 * r, -0.4 * r),
            ],
            Stroke::new((r * 0.28).max(1.5), theme::BACKGROUND),
        );
    } else if look.selectable {
        let breath = 0.55 + 0.45 * (0.5 + 0.5 * (time * 4.0).sin() as f32);
        let margin = if role.is_some() { 7.0 } else { 3.0 };
        let colour = mark_colour(look.mark);
        ring(margin + 3.0, 6.0, colour.gamma_multiply(0.22 * breath));
        ring(
            margin,
            2.0 + lift,
            theme::mix(colour, Color32::WHITE, 0.35 * lift).gamma_multiply(breath),
        );
    }
    // Landed on the battlefield just now, as MTG Arena marks a permanent resolving onto its
    // spot: a flash of light over the card and a gold ring that grows and fades. Drawn last,
    // over the rings of a choice.
    if let Some(age) = look
        .landed
        .filter(|age| crate::effects::moves() && *age < landing_seconds())
    {
        let t = age / landing_seconds();
        let fade = (1.0 - t) * (1.0 - t);
        painter.add(Shape::convex_polygon(
            pose.corners(0.0),
            Color32::WHITE.gamma_multiply(0.45 * fade),
            Stroke::NONE,
        ));
        ring(
            3.0 + 14.0 * t,
            8.0 * (1.0 - t) + 1.0,
            theme::WARNING.gamma_multiply(0.35 * fade),
        );
        ring(
            2.0 + 8.0 * t,
            2.5,
            theme::WARNING.gamma_multiply(0.95 * fade),
        );
    }
}

/// A permanent's keywords as round icons along the lower frame, above the artist strip and
/// left of the power and toughness. Gained keywords are ringed in blue, as in MTG Arena; an
/// ellipsis stands for those that don't fit.
fn keyword_row(painter: &egui::Painter, pose: &Pose, found: &[keywords::Found]) {
    if found.is_empty() {
        return;
    }
    let width = pose.upright.width();
    let size = (width * 0.17).clamp(11.0, 24.0);
    let step = size + 2.0;
    let room = ((width * 0.62 / step).floor() as usize).max(1);
    let shown = if found.len() > room {
        room - 1
    } else {
        found.len()
    };
    let center = |index: usize| {
        pose.point(
            (width * 0.06 + size / 2.0 + index as f32 * step) / width,
            0.80,
        )
    };
    let font = FontId::proportional(size * 0.62);
    let disc = |index: usize, glyph: &str, color: Color32, ring: Stroke| {
        let at = center(index);
        painter.circle_filled(at, size / 2.0 + 1.0, Color32::from_black_alpha(90));
        painter.circle_filled(
            at,
            size / 2.0,
            Color32::from_rgba_unmultiplied(18, 24, 33, 235),
        );
        painter.circle_stroke(at, size / 2.0 - ring.width / 2.0, ring);
        painter.text(at, Align2::CENTER_CENTER, glyph, font.clone(), color);
    };
    for (index, found) in found.iter().take(shown).enumerate() {
        let ring = if found.gained {
            Stroke::new(2.0_f32, theme::INFO)
        } else {
            Stroke::new(1.0_f32, found.keyword.color.gamma_multiply(0.6))
        };
        disc(index, found.keyword.glyph, found.keyword.color, ring);
    }
    // The rest folded into one, counted, as the stock client combines icons past its room.
    if found.len() > shown {
        disc(
            shown,
            &format!("+{}", found.len() - shown),
            theme::TEXT,
            Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
        );
    }
}

/// The colour of a selectable card's ring.
pub fn mark_colour(mark: Mark) -> Color32 {
    match mark {
        Mark::Choose => theme::ACCENT,
        Mark::Play => PLAYABLE,
        Mark::Attack => ATTACK,
        Mark::Block => BLOCK,
    }
}

/// The stock client's border for a card you can play (`CardRenderer`'s playable colour).
pub const PLAYABLE: Color32 = Color32::from_rgb(153, 102, 204);

/// A card's picture over `rect`, upright, as the table draws one: rounded, at its copy's own
/// size and on whole pixels (see [`fitted`]).
pub fn paint_picture(painter: &egui::Painter, rect: Rect, texture: &TextureHandle) {
    let pixels = painter.pixels_per_point();
    let mut mesh = picture_mesh(texture.id(), fitted(rect, texture.size(), pixels));
    on_pixels(&mut mesh, pixels);
    painter.add(Shape::mesh(mesh));
}

/// A card picture turned a quarter clockwise to fill the landscape `rect`, as the stock
/// client's enlarged view shows a card XMage marks to rotate (`BigCard.setCard`, its picture
/// turned 90°): a split card or a plane.
pub fn paint_picture_sideways(painter: &egui::Painter, rect: Rect, texture: &TextureHandle) {
    let pixels = painter.pixels_per_point();
    let upright = Rect::from_center_size(rect.center(), vec2(rect.height(), rect.width()));
    let upright = Rect::from_center_size(
        upright.center(),
        fitted(upright, texture.size(), pixels).size(),
    );
    let mut mesh = picture_mesh(texture.id(), upright);
    mesh.rotate(Rot2::from_angle(FRAC_PI_2), upright.center());
    on_pixels(&mut mesh, pixels);
    painter.add(Shape::mesh(mesh));
}

/// `rect` at the size of a copy `size` pixels big when the copy was made for it (within a
/// pixel either way; the height also within half a point, as a view may round it to whole
/// points), so each of its pixels covers one of the screen's; else, as for a copy shown while
/// the right one is made, `rect` as it is.
fn fitted(rect: Rect, size: [usize; 2], pixels_per_point: f32) -> Rect {
    let (width, height) = (size[0] as f32, size[1] as f32);
    if (rect.width() * pixels_per_point - width).abs() < 1.0
        && (rect.height() * pixels_per_point - height).abs() < 1.5 + pixels_per_point / 2.0
    {
        Rect::from_min_size(rect.min, vec2(width, height) / pixels_per_point)
    } else {
        rect
    }
}

/// Moves a picture's mesh, upright or turned a quarter, so its edges fall on whole pixels:
/// between them, every pixel of the picture would blend two of the screen's.
fn on_pixels(mesh: &mut Mesh, pixels_per_point: f32) {
    let corner = mesh.calc_bounds().min;
    let snapped = (corner.to_vec2() * pixels_per_point).round() / pixels_per_point;
    mesh.translate(snapped - corner.to_vec2());
}

/// A card picture as a rounded rectangle, so the corners of the scanned card don't show. The
/// mesh turns with the card, which egui's rounded image shapes can't.
fn picture_mesh(texture: egui::TextureId, rect: Rect) -> Mesh {
    picture_part_mesh(
        texture,
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
    )
}

/// The part of a card picture (`part`, in the picture's 0 to 1 coordinates) stretched over
/// `rect` with rounded corners.
fn picture_part_mesh(texture: egui::TextureId, rect: Rect, part: Rect) -> Mesh {
    const STEPS: usize = 5;
    let radius = rect.width() * CORNER_RADIUS;
    let uv = |point: Pos2| {
        pos2(
            part.left() + part.width() * (point.x - rect.left()) / rect.width(),
            part.top() + part.height() * (point.y - rect.top()) / rect.height(),
        )
    };
    let mut mesh = Mesh::with_texture(texture);
    let vertex = |point: Pos2| egui::epaint::Vertex {
        pos: point,
        uv: uv(point),
        color: Color32::WHITE,
    };
    mesh.vertices.push(vertex(rect.center()));
    // Corners clockwise from the top right, each a quarter circle.
    let corners = [
        (rect.right_top() + vec2(-radius, radius), -FRAC_PI_2),
        (rect.right_bottom() + vec2(-radius, -radius), 0.0),
        (rect.left_bottom() + vec2(radius, -radius), FRAC_PI_2),
        (rect.left_top() + vec2(radius, radius), std::f32::consts::PI),
    ];
    for (center, start) in corners {
        for step in 0..=STEPS {
            let angle = start + FRAC_PI_2 * step as f32 / STEPS as f32;
            mesh.vertices
                .push(vertex(center + radius * vec2(angle.cos(), angle.sin())));
        }
    }
    let rim = mesh.vertices.len() as u32 - 1;
    for index in 1..=rim {
        mesh.add_triangle(0, index, index % rim + 1);
    }
    mesh
}

/// The counter a card shows in its stats corner: its first, when it has no stats there.
fn corner_counter(card: &GameCard) -> Option<(&str, i64)> {
    if !card.stats.is_empty() {
        return None;
    }
    card.counters
        .first()
        .map(|(name, count)| (name.as_str(), *count))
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

/// A card enlarged beside its text while the pointer rests on it. It takes no clicks: egui's
/// own hover pop-ups sense the pointer, and a click that arrives with the move onto a button
/// (as from a quick hand) landed on the pop-up still drawn there and was lost.
/// What the hover shows: the card, what it is to the hovered one when the wheel turned to it
/// ("Other face"), its picture, and whether the picture can't be had.
struct Preview<'a> {
    card: &'a GameCard,
    what: Option<&'a str>,
    picture: Option<&'a TextureHandle>,
    missing: bool,
}

fn show_preview(
    context: &egui::Context,
    id: egui::Id,
    card_rect: Rect,
    preview: Preview<'_>,
    icons: &mut SetIcons,
) {
    let Preview {
        card,
        what,
        picture,
        missing,
    } = preview;
    // Over the text of a card the wheel turned to: what it is ("Other face").
    let mut text = |ui: &mut egui::Ui| {
        if let Some(what) = what {
            ui.label(egui::RichText::new(what).small().color(theme::MUTED));
        }
        card_text(ui, card, icons);
        missing_image(ui, card, missing);
    };
    // Your own face-down card shows the card it really is, turned as that card is.
    let turned = card
        .other_face
        .as_deref()
        .filter(|_| card.face_down)
        .map_or(card.rotate, |real| real.rotate);
    let width = if picture.is_some() {
        enlarged_width() * if turned { CARD_ASPECT } else { 1.0 } + 300.0
    } else {
        320.0
    };
    // Its height as last shown, or as its picture makes it before it first shows.
    let area_id = id.with("preview");
    let height = context
        .memory(|memory| memory.area_rect(area_id))
        .map_or_else(
            || match picture {
                Some(_) if turned => enlarged_width() + 16.0,
                Some(_) => enlarged_width() * CARD_ASPECT + 16.0,
                None => 200.0,
            },
            |rect| rect.height(),
        );
    let (at, scale) = preview_place(card_rect, vec2(width, height), context.content_rect());
    // Shrunk about its top left corner, where it is placed.
    let transform = egui::emath::TSTransform::new(at.to_vec2() * (1.0 - scale), scale);
    context.set_transform_layer(egui::LayerId::new(egui::Order::Tooltip, area_id), transform);
    // The window in the preview's own points: egui clips an area to the screen in those, and
    // the scale would shrink that clip with the rest, cutting off the preview's far edges.
    let clip = transform.inverse() * context.content_rect();
    egui::Area::new(area_id)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(at)
        // Kept on the window as placed; shrunk, its own size would push it off its place.
        .constrain(scale >= 1.0)
        .show(context, |ui| {
            ui.set_clip_rect(clip);
            egui::Frame::popup(ui.style()).show(ui, |ui| match picture {
                Some(texture) => {
                    ui.horizontal_top(|ui| {
                        let width = enlarged_width();
                        if turned {
                            let size = vec2(width * CARD_ASPECT, width);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            paint_picture_sideways(ui.painter(), rect, texture);
                        } else {
                            let size = vec2(width, width * CARD_ASPECT);
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            paint_picture(ui.painter(), rect, texture);
                        }
                        ui.vertical(|ui| {
                            ui.set_max_width(280.0);
                            text(ui);
                        });
                    });
                }
                None => {
                    ui.set_max_width(300.0);
                    text(ui);
                }
            });
        });
}

/// The room left between a card and its preview.
const PREVIEW_GAP: f32 = 10.0;

/// Where a card's enlarged preview of `size` goes, and the scale it is drawn at: beside the
/// card at its top, right or left; when neither side has room (a sideways card's wide preview
/// in a narrow window), above the card or below it; when none has, shrunk to fit where it can
/// be largest. Never over the card: over it, the preview took the pointer's hover from the card
/// and so came and went every frame (Fire // Ice in the hand of a 1120-point window, seen on
/// macOS), whatever it holds, as egui looks no further than a layer covering the pointer.
fn preview_place(card: Rect, size: Vec2, screen: Rect) -> (Pos2, f32) {
    if let Some(at) = preview_room(card, size, screen) {
        return (at, 1.0);
    }
    // The largest scale that fits beside the card, or above or below it, a point short of it.
    let beside =
        ((screen.right() - card.right()).max(card.left() - screen.left()) - PREVIEW_GAP - 1.0)
            / size.x;
    let beside = beside.min(screen.height() / size.y);
    let over_under =
        ((card.top() - screen.top()).max(screen.bottom() - card.bottom()) - PREVIEW_GAP - 1.0)
            / size.y;
    let over_under = over_under.min((screen.width() - 1.0) / size.x);
    let scale = beside.max(over_under).clamp(0.1, 1.0);
    if let Some(at) = preview_room(card, size * scale, screen) {
        return (at, scale);
    }
    // A window too small even for that: on the side with more room.
    let small = size * scale;
    let x = if screen.right() - card.right() >= card.left() - screen.left() {
        (card.right() + PREVIEW_GAP).min(screen.right() - small.x)
    } else {
        card.left() - PREVIEW_GAP - small.x
    };
    let top = card.top().min(screen.bottom() - small.y).max(screen.top());
    (pos2(x.max(screen.left()), top), scale)
}

/// Where a preview of `size` fits beside a card at its top, right or left, else above or
/// below it; `None` when it fits nowhere.
fn preview_room(card: Rect, size: Vec2, screen: Rect) -> Option<Pos2> {
    const GAP: f32 = PREVIEW_GAP;
    let top = card.top().min(screen.bottom() - size.y).max(screen.top());
    if card.right() + GAP + size.x <= screen.right() {
        return Some(pos2(card.right() + GAP, top));
    }
    if card.left() - GAP - size.x >= screen.left() {
        return Some(pos2(card.left() - GAP - size.x, top));
    }
    let x = (card.center().x - size.x / 2.0)
        .min(screen.right() - size.x)
        .max(screen.left());
    if card.top() - GAP - size.y >= screen.top() {
        return Some(pos2(x, card.top() - GAP - size.y));
    }
    if card.bottom() + GAP + size.y <= screen.bottom() {
        return Some(pos2(x, card.bottom() + GAP));
    }
    None
}

/// "M20 #12", or "M20" alone for a card without a collector number, as a token can be.
fn printing_text(card: &GameCard) -> String {
    if card.number.is_empty() {
        card.set.clone()
    } else {
        format!("{} #{}", card.set, card.number)
    }
}

/// The stock tooltip's "Missing image" line, for a card whose picture can't be had.
pub fn missing_image(ui: &mut egui::Ui, card: &GameCard, missing: bool) {
    if missing {
        let printing = if card.set.is_empty() {
            String::new()
        } else {
            format!(": {}", printing_text(card))
        };
        ui.weak(format!("Missing image{printing}"));
    }
}

/// The printed card's rules lines a permanent no longer has, as after "loses all abilities" or
/// "loses flying"; a long line is cut short.
pub fn lost_rules(card: &GameCard) -> Vec<String> {
    let Some(printed) = &card.original_rules else {
        return Vec::new();
    };
    let now: Vec<&str> = card.rules.lines().map(str::trim).collect();
    printed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !now.contains(line))
        .map(|line| {
            if line.chars().count() > 70 {
                format!("{}…", line.chars().take(69).collect::<String>())
            } else {
                line.to_owned()
            }
        })
        .collect()
}

/// How a permanent's power and toughness compare with their values before boosts (see
/// [`GameCard::base_stats`]), else with the printed card's, each Greater, Less or Equal; none
/// when either isn't a plain number (such as */*) or nothing to compare came.
pub fn stat_changes(card: &GameCard) -> Option<(std::cmp::Ordering, std::cmp::Ordering)> {
    let numbers = |stats: &str| {
        let (power, toughness) = stats.split_once('/')?;
        Some((
            power.trim().parse::<i64>().ok()?,
            toughness.trim().parse::<i64>().ok()?,
        ))
    };
    let now = numbers(&card.stats)?;
    // As the stock client compares: with the values before boosts, after effects that set
    // them; else with the printed card.
    let base = match card.base_stats {
        Some(base) => base,
        None => numbers(card.original_stats.as_deref()?)?,
    };
    Some((now.0.cmp(&base.0), now.1.cmp(&base.1)))
}

/// A damaged creature's power and toughness as the badge shows them: the toughness less its
/// damage, and how the power compares with the printed card's (the same when nothing printed
/// came). None without damage, or when the stats aren't plain numbers.
pub fn damaged_stats(card: &GameCard) -> Option<(String, String, std::cmp::Ordering)> {
    if card.damage <= 0 {
        return None;
    }
    let (power, toughness) = card.stats.split_once('/')?;
    let toughness = toughness.trim().parse::<i64>().ok()?;
    let power_change = stat_changes(card).map_or(std::cmp::Ordering::Equal, |(power, _)| power);
    Some((
        power.trim().to_owned(),
        (toughness - card.damage).to_string(),
        power_change,
    ))
}

/// Green above the printed value, red below it, white the same.
fn stat_colour(change: std::cmp::Ordering) -> Color32 {
    match change {
        std::cmp::Ordering::Greater => Color32::from_rgb(120, 230, 140),
        std::cmp::Ordering::Less => Color32::from_rgb(255, 125, 115),
        std::cmp::Ordering::Equal => Color32::WHITE,
    }
}

/// Power and toughness on a badge centred on `centre`. A number above the printed one is green
/// with a small triangle pointing up after it, one below is red with a triangle pointing down,
/// so a change reads without telling green from red.
fn marked_stats_badge(
    painter: &egui::Painter,
    centre: Pos2,
    (power, toughness): (&str, &str),
    (power_change, toughness_change): (std::cmp::Ordering, std::cmp::Ordering),
    fill: Color32,
    size: f32,
) {
    use std::cmp::Ordering;
    let mark = size * 0.5;
    let gap = size * 0.1;
    let parts: Vec<_> = [
        (power, Some(power_change)),
        ("/", None),
        (toughness, Some(toughness_change)),
    ]
    .into_iter()
    .map(|(text, change)| {
        let colour = change.map_or(Color32::WHITE, stat_colour);
        let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), colour);
        let direction = change.filter(|change| *change != Ordering::Equal);
        (galley, colour, direction)
    })
    .collect();
    let width: f32 = parts
        .iter()
        .map(|(galley, _, direction)| {
            galley.size().x + if direction.is_some() { gap + mark } else { 0.0 }
        })
        .sum();
    let height = parts
        .iter()
        .map(|(galley, _, _)| galley.size().y)
        .fold(0.0, f32::max);
    let padding = Vec2::new(size * 0.35, size * 0.12);
    let rect = Rect::from_center_size(centre, vec2(width, height) + padding * 2.0);
    painter.rect_filled(rect, size * 0.3, fill);
    painter.rect_stroke(
        rect,
        size * 0.3,
        Stroke::new(1.0_f32, Color32::from_white_alpha(80)),
        StrokeKind::Inside,
    );
    let mut x = rect.left() + padding.x;
    let middle = rect.center().y;
    let half = mark / 2.0;
    for (galley, colour, direction) in parts {
        let advance = galley.size().x;
        painter.galley(pos2(x, rect.top() + padding.y), galley, Color32::WHITE);
        x += advance;
        if let Some(direction) = direction {
            x += gap;
            let points = if direction == Ordering::Greater {
                vec![
                    pos2(x + half, middle - half),
                    pos2(x + mark, middle + half * 0.8),
                    pos2(x, middle + half * 0.8),
                ]
            } else {
                vec![
                    pos2(x, middle - half * 0.8),
                    pos2(x + mark, middle - half * 0.8),
                    pos2(x + half, middle + half),
                ]
            };
            painter.add(Shape::convex_polygon(points, colour, Stroke::NONE));
            x += mark;
        }
    }
}

/// The tags XMage's icons for the card show (`CardView.cardIcons`), the commander's crown, and
/// a copy's and a mutated creature's marks. Ability icons are left to the keyword row, and the
/// face-down icon to the card back.
pub fn icon_tags(card: &GameCard) -> Vec<(String, Color32)> {
    let gold = Color32::from_rgb(150, 112, 30);
    let dark = Color32::from_rgba_unmultiplied(20, 26, 36, 235);
    let mut tags = Vec::new();
    if card.commander {
        tags.push(("👑".to_owned(), gold));
    }
    // The stock client's copy and mutate buttons on a permanent.
    if card.copy {
        tags.push(("Copy".to_owned(), dark));
    }
    if !card.mutated_with.is_empty() {
        // XMage's list holds every card of the mutate stack, this one included.
        tags.push((format!("Mutated {}", card.mutated_with.len()), dark));
    }
    for icon in &card.icons {
        let tag = match icon.kind.as_str() {
            "RINGBEARER" => ("💍".to_owned(), gold),
            "OTHER_COST_X" => (icon.text.to_uppercase(), dark),
            "OTHER_HAS_TARGETS" => (format!("➡{}", icon.text.trim_start_matches("T-")), dark),
            "OTHER_HAS_RESTRICTIONS" => ("⛔".to_owned(), Color32::from_rgb(150, 40, 40)),
            "ABILITY_CLASS_LEVEL" | "DRAFT_PICK_SUGGEST" | "PLAYABLE_COUNT"
                if !icon.text.is_empty() =>
            {
                (icon.text.clone(), dark)
            }
            _ => continue,
        };
        tags.push(tag);
    }
    tags
}

/// The hints of XMage's icons that [`icon_tags`] draws, for the card's text: what its tags mean.
fn icon_hints(card: &GameCard) -> Vec<String> {
    card.icons
        .iter()
        .filter(|icon| !icon.hint.is_empty() && TAGGED_ICONS.contains(&icon.kind.as_str()))
        .map(|icon| icon.hint.clone())
        .collect()
}

/// XMage's icons drawn as tags; the commander's is the crown, from [`GameCard::commander`].
const TAGGED_ICONS: [&str; 7] = [
    "RINGBEARER",
    "OTHER_COST_X",
    "OTHER_HAS_TARGETS",
    "OTHER_HAS_RESTRICTIONS",
    "ABILITY_CLASS_LEVEL",
    "DRAFT_PICK_SUGGEST",
    "PLAYABLE_COUNT",
];

/// Tags side by side, centred on `anchor`.
fn tag_row(painter: &egui::Painter, anchor: Pos2, tags: &[(String, Color32)], size: f32) {
    if tags.is_empty() {
        return;
    }
    let padding = Vec2::new(size * 0.35, size * 0.12);
    let gap = size * 0.25;
    let galleys: Vec<_> = tags
        .iter()
        .map(|(text, _)| {
            painter.layout_no_wrap(text.clone(), FontId::proportional(size), Color32::WHITE)
        })
        .collect();
    let total: f32 = galleys
        .iter()
        .map(|galley| galley.size().x + padding.x * 2.0)
        .sum::<f32>()
        + gap * (galleys.len() - 1) as f32;
    let mut left = anchor.x - total / 2.0;
    for (galley, (_, fill)) in galleys.into_iter().zip(tags) {
        let size_with = galley.size() + padding * 2.0;
        badge_job_galley(
            painter,
            pos2(left, anchor.y - size_with.y / 2.0),
            galley,
            *fill,
            size,
        );
        left += size_with.x + gap;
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
    badge_job(
        painter,
        anchor,
        align,
        LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), Color32::WHITE),
        fill,
        size,
    );
}

fn badge_job(
    painter: &egui::Painter,
    anchor: Pos2,
    align: Align2,
    job: LayoutJob,
    fill: Color32,
    size: f32,
) {
    let galley = painter.layout_job(job);
    let padding = Vec2::new(size * 0.35, size * 0.12);
    let rect = align.anchor_size(anchor, galley.size() + padding * 2.0);
    badge_job_galley(painter, rect.min, galley, fill, size);
}

/// A laid-out badge with its top-left corner at `min`.
fn badge_job_galley(
    painter: &egui::Painter,
    min: Pos2,
    galley: std::sync::Arc<egui::Galley>,
    fill: Color32,
    size: f32,
) {
    let padding = Vec2::new(size * 0.35, size * 0.12);
    let rect = Rect::from_min_size(min, galley.size() + padding * 2.0);
    painter.rect_filled(rect, size * 0.3, fill);
    painter.rect_stroke(
        rect,
        size * 0.3,
        Stroke::new(1.0_f32, Color32::from_white_alpha(80)),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + padding, galley, Color32::WHITE);
}

/// Whether battlefield cards show as their art with the name (a setting under Preferences → Main).
static COMPACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The art of a modern card picture, in the picture's 0 to 1 coordinates.
const ART_WINDOW: Rect = Rect {
    min: pos2(0.08, 0.105),
    max: pos2(0.92, 0.56),
};

/// The middle of the art window with the shape of `rect`, so the art fills a compact card
/// without being stretched: on an upright card a slice of the art's width, as the art is wider
/// than a card.
fn art_cover(rect: Rect) -> Rect {
    // The art's width over its height, in the picture's own proportions.
    let art = ART_WINDOW.width() / (ART_WINDOW.height() * CARD_ASPECT);
    let wanted = rect.width() / rect.height().max(1.0);
    let centre = ART_WINDOW.center();
    if wanted < art {
        let width = ART_WINDOW.width() * wanted / art;
        Rect::from_center_size(centre, vec2(width, ART_WINDOW.height()))
    } else {
        let height = ART_WINDOW.height() * art / wanted;
        Rect::from_center_size(centre, vec2(ART_WINDOW.width(), height))
    }
}

/// Whether a card with `look` is drawn compact: on the battlefield, with compact cards on.
fn compact(look: Look) -> bool {
    look.battlefield && COMPACT.load(std::sync::atomic::Ordering::Relaxed)
}

/// How wide a copy of the picture a card drawn in `slot` (its footprint, landscape when
/// `tapped`) is made from, in points: the shorter side, the card's width upright or sideways;
/// for a compact card, the width at which the part of the art it shows covers the card point
/// for point, as a copy only as wide as the card would show that part enlarged and blurred.
fn copy_width(slot: Rect, tapped: bool, compact: bool) -> f32 {
    if !compact {
        return slot.width().min(slot.height());
    }
    let upright = if tapped {
        vec2(slot.height(), slot.width())
    } else {
        slot.size()
    };
    upright.x / art_cover(Rect::from_min_size(Pos2::ZERO, upright)).width()
}

/// `part` of a copy `size` pixels big moved to start on a whole pixel of it, when the copy was
/// made for the `drawn` pixels (see [`copy_width`]), so each of its pixels covers one of the
/// screen's; between them, every pixel of the screen would blend two of the copy's.
fn on_texels(part: Rect, size: [usize; 2], drawn: Vec2) -> Rect {
    let size = vec2(size[0] as f32, size[1] as f32);
    if (part.width() * size.x - drawn.x).abs() >= 1.5 {
        return part;
    }
    let start = (part.min.to_vec2() * size).round();
    Rect::from_min_size((start / size).to_pos2(), drawn.round() / size)
}

/// Sets whether battlefield cards are drawn compact, as their art with the name.
/// How seats show their players and permanents, from Preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatLook {
    pub nonland_same_row: bool,
    pub names_always: bool,
    pub life_on_avatar: bool,
}

static NONLAND_SAME_ROW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static NAMES_ALWAYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static LIFE_ON_AVATAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_seat_look(look: SeatLook) {
    use std::sync::atomic::Ordering::Relaxed;
    NONLAND_SAME_ROW.store(look.nonland_same_row, Relaxed);
    NAMES_ALWAYS.store(look.names_always, Relaxed);
    LIFE_ON_AVATAR.store(look.life_on_avatar, Relaxed);
}

/// The seat look in use.
pub fn seat_look() -> SeatLook {
    use std::sync::atomic::Ordering::Relaxed;
    SeatLook {
        nonland_same_row: NONLAND_SAME_ROW.load(Relaxed),
        names_always: NAMES_ALWAYS.load(Relaxed),
        life_on_avatar: LIFE_ON_AVATAR.load(Relaxed),
    }
}

pub fn set_compact(on: bool) {
    COMPACT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The card's name on a dark bar across the top of a compact card.
fn name_bar(painter: &egui::Painter, rect: Rect, radius: f32, name: &str) {
    let size = (rect.width() * 0.13).clamp(8.0, 14.0);
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), size * 1.6));
    painter.rect_filled(
        bar,
        egui::CornerRadius {
            nw: radius as u8,
            ne: radius as u8,
            sw: 0,
            se: 0,
        },
        Color32::from_black_alpha(185),
    );
    let mut job =
        LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(size), Color32::WHITE);
    job.wrap.max_width = bar.width() - 6.0;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(bar.left() + 3.0, bar.center().y - galley.size().y / 2.0),
        galley,
        Color32::WHITE,
    );
}

fn paint_back(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, 4.0_f32, Color32::from_rgb(74, 50, 32));
    painter.rect_stroke(
        rect.shrink(rect.width().min(rect.height()) * 0.08),
        6.0_f32,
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
/// "Ability" and the ability's text on a light panel over a card's lower part, above the strip
/// with the artist and copyright lines; on a small card only the word.
fn ability_panel(painter: &egui::Painter, rect: Rect, card: &GameCard) {
    let width = rect.width();
    let ink = Color32::from_rgb(34, 32, 30);
    let paper = Color32::from_rgba_unmultiplied(246, 242, 232, 240);
    let point = |u: f32, v: f32| pos2(rect.left() + width * u, rect.top() + rect.height() * v);
    if width < 110.0 {
        let tag = painter.layout_no_wrap(
            "Ability".to_owned(),
            FontId::proportional((width * 0.11).clamp(8.0, 11.0)),
            ink,
        );
        let at = point(0.07, 0.58);
        painter.rect_filled(
            Rect::from_min_size(at, tag.size() + vec2(8.0, 4.0)),
            4.0,
            paper,
        );
        painter.galley(at + vec2(4.0, 2.0), tag, ink);
        return;
    }
    let panel = Rect::from_min_max(point(0.06, 0.55), point(0.94, 0.885));
    painter.rect_filled(panel, width * 0.03, paper);
    let size = (width * 0.062).clamp(8.0, 14.0);
    let inner = panel.shrink(width * 0.035);
    let heading = painter.layout_no_wrap(
        "Ability".to_owned(),
        FontId::proportional(size * 1.1),
        Color32::from_rgb(120, 80, 20),
    );
    let heading_height = heading.size().y;
    painter.galley(inner.min, heading, ink);
    let text = if card.rules.trim().is_empty() {
        card.first_rule.trim()
    } else {
        card.rules.trim()
    };
    let body = painter.layout(
        text.replace('\n', " "),
        FontId::proportional(size),
        ink,
        inner.width(),
    );
    painter
        .with_clip_rect(inner)
        .galley(inner.min + vec2(0.0, heading_height + 3.0), body, ink);
}

/// A thin, quiet line from an ability on the stack to the permanent it comes from, as MTG
/// Arena links them; under the arrows to targets.
pub fn paint_link(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    const SAMPLES: usize = 32;
    let curve = arrow_curve(from, to);
    let path: Vec<Pos2> = (0..=SAMPLES)
        .map(|index| bezier(&curve, index as f32 / SAMPLES as f32))
        .collect();
    painter.add(Shape::line(
        path.clone(),
        Stroke::new(7.0_f32, color.gamma_multiply(0.12)),
    ));
    painter.add(Shape::line(
        path,
        Stroke::new(1.8_f32, color.gamma_multiply(0.85)),
    ));
    for end in [from, to] {
        painter.circle_filled(end, 4.0, color.gamma_multiply(0.3));
        painter.circle_filled(end, 2.0, color);
    }
}

fn paint_text_card(painter: &egui::Painter, rect: Rect, card: &GameCard) {
    painter.rect_filled(rect, 7.0_f32, theme::RAISED);
    painter.rect_stroke(
        rect,
        7.0_f32,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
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
    // The cost as symbols under the name, as far as they fit.
    let cost: Vec<&str> = mana::pieces(&card.mana)
        .into_iter()
        .filter_map(|piece| match piece {
            mana::Piece::Symbol(content) => Some(content),
            mana::Piece::Text(_) => None,
        })
        .collect();
    if !cost.is_empty() && y + size <= inner.max.y - size * 1.6 {
        let diameter = size;
        for (index, content) in cost.iter().enumerate() {
            let x = inner.min.x + diameter / 2.0 + index as f32 * (diameter + 1.0);
            if x + diameter / 2.0 > inner.max.x {
                break;
            }
            mana::paint(
                painter,
                egui::pos2(x, y + diameter / 2.0),
                diameter,
                content,
            );
        }
        y += diameter + 3.0;
    }
    for line in [types.as_str()] {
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

/// A printing's picture from the image cache, or its name on a tile while the picture loads,
/// for screens outside a game such as the deck view and the draft.
pub fn printing_picture(
    ui: &egui::Ui,
    rect: Rect,
    name: &str,
    printing: (&str, &str, bool),
    images: &mut CardImages,
) {
    printing_picture_turned(ui, rect, name, printing, images, false);
}

/// [`printing_picture`], turned a quarter clockwise into a landscape `rect` when `sideways`: a
/// split card's enlarged view.
pub fn printing_picture_turned(
    ui: &egui::Ui,
    rect: Rect,
    name: &str,
    (set, number, token): (&str, &str, bool),
    images: &mut CardImages,
    sideways: bool,
) {
    let palette = crate::theme::palette();
    let card = GameCard {
        name: name.to_owned(),
        art_name: name.to_owned(),
        set: set.to_owned(),
        number: number.to_owned(),
        token,
        ..GameCard::default()
    };
    let painter = ui.painter();
    let radius = rect.width().min(rect.height()) * 0.045;
    painter.rect_filled(rect, radius, egui::Color32::from_black_alpha(90));
    let pixels = rect.width().min(rect.height()) * ui.ctx().pixels_per_point();
    match images.texture_for(&card, pixels) {
        Some(texture) if sideways => paint_picture_sideways(painter, rect, &texture),
        Some(texture) => paint_picture(painter, rect, &texture),
        None => {
            painter.rect(
                rect,
                radius,
                palette.raised,
                Stroke::new(1.0_f32, palette.border),
                egui::StrokeKind::Inside,
            );
            // The name wrapped to the tile, as many whole lines as it holds, the last ending
            // in "…" when there is more: a long name's lines cut in half at the tile's foot
            // read as broken (the layout sweep, 2026-12-12).
            let font = egui::FontId::proportional(11.5);
            let line = ui.fonts_mut(|fonts| fonts.row_height(&font));
            // A tile too small for a readable word, as cards far off in a crowded view, shows
            // no name.
            if rect.width() < 40.0 || rect.height() < 16.0 + line {
                return;
            }
            let mut job = egui::text::LayoutJob::simple(
                name.to_owned(),
                font,
                palette.text,
                (rect.width() - 16.0).max(1.0),
            );
            job.wrap.max_rows = (((rect.height() - 16.0) / line).floor() as usize).max(1);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            painter
                .with_clip_rect(rect.shrink(4.0).intersect(painter.clip_rect()))
                .galley(rect.left_top() + vec2(8.0, 8.0), galley, palette.text);
        }
    }
}

/// A card's text: name, types, cost, rules, its keywords explained, and its state. The tooltip
/// and the inspector both show it.
pub fn card_text(ui: &mut egui::Ui, card: &GameCard, icons: &mut SetIcons) {
    card_text_with(ui, card, true, icons);
}

/// The card's text; `face_hint` points to the right-click inspector for a double-faced card's
/// other face, which the inspector itself shows beside it, so it passes false.
pub fn card_text_with(ui: &mut egui::Ui, card: &GameCard, face_hint: bool, icons: &mut SetIcons) {
    ui.strong(&card.name);
    let types = if card.type_line.is_empty() {
        &card.types
    } else {
        &card.type_line
    };
    // The card's colours as dots before its types, as the stock tooltip's colour indicators.
    let colours: Vec<(&str, Color32)> = card
        .colour
        .split_whitespace()
        .filter_map(|name| {
            let letter = match name {
                "White" => "W",
                "Blue" => "U",
                "Black" => "B",
                "Red" => "R",
                "Green" => "G",
                _ => return None,
            };
            Some((name, mana::colour(letter)?))
        })
        .collect();
    if (card.halves.is_empty() && !types.is_empty()) || !colours.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (name, colour) in &colours {
                let (rect, response) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle(
                    rect.center(),
                    4.5,
                    *colour,
                    Stroke::new(1.0_f32, Color32::BLACK),
                );
                response.on_hover_text(*name);
            }
            if !colours.is_empty() {
                ui.add_space(3.0);
            }
            if card.halves.is_empty() && !types.is_empty() {
                ui.label(types);
            }
        });
    }
    if card.halves.is_empty() {
        // Costs and rules show their mana and tap symbols drawn.
        let cost: String = card.mana.split_whitespace().collect();
        for line in [&cost, &card.rules] {
            if !line.is_empty() {
                mana::label(ui, line, |text| egui::RichText::new(text));
            }
        }
    } else {
        // A split card's halves, or a creature and its adventure, each with its own cost,
        // type and rules, as the stock client draws the two halves.
        for half in &card.halves {
            ui.add_space(3.0);
            mana::label(ui, &format!("{}  {}", half.name, half.cost), |text| {
                egui::RichText::new(text).strong()
            });
            if !half.type_line.is_empty() {
                ui.label(&half.type_line);
            }
            if !half.rules.is_empty() {
                mana::label(ui, &half.rules, |text| egui::RichText::new(text));
            }
        }
    }
    // XMage's notes, such as the type chosen for Cavern of Souls, in the info colour as the
    // stock client's blue.
    for note in &card.notes {
        mana::label(ui, note, |text| {
            egui::RichText::new(text).color(theme::INFO)
        });
    }
    let found = keywords::of_card(card);
    if !found.is_empty() {
        ui.add_space(2.0);
        for found in &found {
            let title = egui::RichText::new(format!("{}  ", found.text)).strong();
            let meaning = if found.gained {
                format!("{} Gained.", found.keyword.meaning)
            } else {
                found.keyword.meaning.to_owned()
            };
            let weak = ui.visuals().weak_text_color();
            theme::joined_label(
                ui,
                [
                    egui::RichText::new(format!("{}  ", found.keyword.glyph))
                        .color(found.keyword.color)
                        .size(15.0),
                    if found.gained {
                        title.color(theme::INFO)
                    } else {
                        title
                    },
                    egui::RichText::new(meaning).color(weak),
                ],
            );
        }
    }
    // The printing, its set's symbol in the rarity's colour as the stock tooltip draws it.
    if !card.set.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            icons.show_rarity(ui, &card.set, &card.rarity, 14.0);
            let rarity = if card.rarity.is_empty() {
                String::new()
            } else {
                format!(" · {}", card.rarity)
            };
            ui.weak(format!("{}{rarity}", printing_text(card)));
        });
    }
    let mut facts = Vec::new();
    // What the object is ("Token", "Triggered ability on the stack"), as the stock tooltip
    // names it.
    match (card.ability_kind.as_str(), card.object_kind.as_str()) {
        ("", "") => {}
        ("", kind) => facts.push(kind.to_owned()),
        (ability, "Ability on the Stack") => {
            facts.push(format!("{ability} ability on the stack"));
        }
        (ability, _) => facts.push(format!("{ability} ability")),
    }
    match card.owner.as_str() {
        "" => {}
        "only controlled" => facts.push("Controlled by a player who doesn't own it".into()),
        owner => facts.push(format!("Owned by {owner}")),
    }
    if !card.attached_controller.is_empty() {
        facts.push(format!("Controlled by {}", card.attached_controller));
    }
    let damaged = damaged_stats(card);
    // The printed values, where they differ from the card's now.
    let printed = card
        .original_stats
        .as_deref()
        .filter(|printed| printed.replace(' ', "") != card.stats.replace(' ', ""));
    if let Some((power, toughness, _)) = &damaged {
        let printed = printed.map_or_else(String::new, |printed| format!("; printed {printed}"));
        facts.push(format!(
            "{power}/{toughness} ({} with {} damage marked{printed})",
            card.stats, card.damage
        ));
    } else if !card.stats.is_empty() {
        match printed {
            Some(printed) => facts.push(format!("{} (printed {printed})", card.stats)),
            None => facts.push(card.stats.clone()),
        }
    }
    if let Some(face) = card.other_face.as_ref().filter(|_| card.face_down) {
        facts.push(if face_hint {
            format!("Face down; it is {} (right-click to see it)", face.name)
        } else {
            format!("Face down; it is {}", face.name)
        });
    } else if card.face_down {
        facts.push("Face down".into());
    } else if let Some(face) = card.other_face.as_ref().filter(|_| face_hint) {
        facts.push(if card.transformed {
            format!(
                "Transformed; front face {} (right-click to see it)",
                face.name
            )
        } else {
            format!("Other face: {} (right-click to see it)", face.name)
        });
    } else if card.transformed {
        facts.push("Transformed".into());
    }
    if card.flipped {
        facts.push("Flipped".into());
    }
    let see = if face_hint {
        " (right-click to see it, or turn the mouse wheel down)"
    } else {
        ""
    };
    match card.copy_of.as_deref() {
        Some(copied) => facts.push(format!("A copy; the card is {}{see}", copied.name)),
        None if card.copy => facts.push("A copy".into()),
        None => {}
    }
    if !card.mutated_with.is_empty() {
        let names: Vec<&str> = card
            .mutated_with
            .iter()
            .map(|card| card.name.as_str())
            .collect();
        facts.push(format!(
            "Mutated; its cards, top first: {}{see}",
            names.join(", ")
        ));
    }
    if card.entered {
        facts.push("Entered this turn".into());
    }
    if card.commander {
        facts.push("Commander".into());
    }
    facts.extend(icon_hints(card));
    // What the permanent lost from its printed card, as XMage Nexus's inspector shows changes.
    for line in lost_rules(card) {
        facts.push(format!("Lost: {line}"));
    }
    if card.tapped {
        facts.push("Tapped".into());
    }
    if card.damage > 0 && damaged.is_none() {
        facts.push(format!("{} damage marked", card.damage));
    }
    for (name, count) in &card.counters {
        let noun = if *count == 1 { "counter" } else { "counters" };
        facts.push(format!("{count} {name} {noun}"));
    }
    if card.attached_to.is_some() {
        facts.push("Attached".into());
    }
    match card.targets.len() {
        0 => {}
        1 => facts.push("1 target".into()),
        count => facts.push(format!("{count} targets")),
    }
    if !card.zone.is_empty() {
        facts.push(format!("Zone: {}", card.zone));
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
    /// The slot's section of its row, laid out one after another from the left with room
    /// between: 0 creatures (and lands), 1 commanders, planeswalkers and battles, 2 artifacts,
    /// enchantments and the rest.
    pub section: u8,
}

/// Only permanents with the same role may share a pile. A target needs its own
/// click area, including after selection so it can be unpicked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PileRole {
    Normal,
    Attacker,
    Blocker,
    Target(Uuid),
}

/// Arranges a seat's permanents in two rows, with lands at the edge nearest the player. The other
/// row holds three sections from the left: creatures, then commanders, planeswalkers and
/// battles, then artifacts, enchantments and the rest (the owner's layout, 2026-11-30/12-01). Seats drawn above the
/// local player are mirrored. `role` separates combatants and individual targets.
pub fn rows<'a>(
    seat: &'a GamePlayer,
    top: bool,
    role: impl Fn(Uuid) -> PileRole,
) -> Vec<Vec<Slot<'a>>> {
    rows_with(seat, top, role, seat_look().nonland_same_row)
}

/// The rows with non-land permanents in the creatures' row (`same_row`), or in their own: as
/// stock lays them, creatures, lands, then the others for the bottom seat, and lands, the
/// others, then creatures for a top one. Planeswalkers and battles go with the others then; a
/// creature commander stays with the creatures.
pub fn rows_with<'a>(
    seat: &'a GamePlayer,
    top: bool,
    role: impl Fn(Uuid) -> PileRole,
    same_row: bool,
) -> Vec<Vec<Slot<'a>>> {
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
    let (mut creatures, mut lands, mut leaders, mut others) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for card in seat
        .battlefield
        .iter()
        .filter(|card| !tucked.contains(&card.id))
    {
        let row = if (card.commander || card.is_attackable()) && (same_row || !card.is_creature()) {
            &mut leaders
        } else if card.is_creature() {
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
    for slot in &mut leaders {
        slot.section = 1;
    }
    for slot in &mut others {
        slot.section = 2;
    }
    if !same_row {
        let mut own = leaders;
        own.extend(others);
        let rows = if top {
            [lands, own, creatures]
        } else {
            [creatures, lands, own]
        };
        return rows.into_iter().filter(|row| !row.is_empty()).collect();
    }
    creatures.extend(leaders);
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
    role: &impl Fn(Uuid) -> PileRole,
) {
    if attachments.is_empty()
        && let Some(slot) = row.iter_mut().find(|slot| {
            slot.attachments.is_empty()
                && slot.pile.len() < PILE_LIMIT
                && same_pile(slot.pile[0], card, role)
        })
    {
        // One that came this turn goes on top, where its New tag shows; an older one under it.
        let at = if card.entered {
            slot.pile.len()
        } else {
            slot.pile
                .iter()
                .position(|piled| piled.entered)
                .unwrap_or(slot.pile.len())
        };
        slot.pile.insert(at, card);
        return;
    }
    row.push(Slot {
        pile: vec![card],
        attachments,
        section: 0,
    });
}

fn same_pile(first: &GameCard, card: &GameCard, role: &impl Fn(Uuid) -> PileRole) -> bool {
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
        // XMage marks every permanent that came this turn as sick, lands too; it matters (and
        // shows) only on a creature, so a land played this turn joins its twins.
        && (!card.is_creature() || first.summoning_sickness == card.summoning_sickness)
        && first.targets.is_empty()
        && card.targets.is_empty()
        && role(first.id) == role(card.id)
}

/// The slot's size and each card's rectangle from its top-left corner, back to front:
/// attachments first, then the pile, so the last card drawn is on top.
pub fn slot_rects(slot: &Slot<'_>, width: f32) -> (Vec2, Vec<Rect>) {
    let height = (width * battlefield_aspect()).round();
    let mut rects = Vec::new();
    for (index, card) in slot.attachments.iter().enumerate() {
        let top = index as f32 * ATTACHMENT_STEP * height;
        rects.push(Rect::from_min_size(
            egui::pos2(0.0, top),
            permanent_size(width, card.tapped),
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
            permanent_size(width, card.tapped),
        ));
    }
    let size = rects
        .iter()
        .fold(Vec2::ZERO, |size, rect| size.max(rect.max.to_vec2()));
    (size, rects)
}

/// One arrow, from the acting object to the object or player it affects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    pub from_id: Uuid,
    pub to_id: Uuid,
    pub from: Pos2,
    pub to: Pos2,
    pub color: Color32,
}

/// Arrows to draw this frame: combat always, and the hovered card's targets, source,
/// pairing, banding and enchanted player, each from the acting card.
pub fn arrows(view: &GameView, positions: &Positions) -> Vec<Arrow> {
    let point = |id: &Uuid| {
        positions
            .cards
            .get(id)
            .or_else(|| positions.players.get(id))
            .map(Rect::center)
    };
    let mut arrows = Vec::new();
    let mut add = |from_id: Uuid, to_id: Uuid, color: Color32| {
        if let (Some(from), Some(to)) = (point(&from_id), point(&to_id)) {
            arrows.push(Arrow {
                from_id,
                to_id,
                from,
                to,
                color,
            });
        }
    };
    for group in &view.combat {
        for attacker in &group.attackers {
            if let Some(defender) = group.defender_id {
                add(
                    attacker.id,
                    defender,
                    if group.blocked { BLOCKED } else { ATTACK },
                );
            }
        }
        for blocker in &group.blockers {
            for attacker in &group.attackers {
                add(blocker.id, attacker.id, BLOCK);
            }
        }
    }
    if let Some(card) = positions.hovered.and_then(|id| find_card(view, id)) {
        for target in &card.targets {
            // A card in a graveyard that isn't on screen is shown by its owner's seat.
            let shown =
                positions.cards.contains_key(target) || positions.players.contains_key(target);
            let to = if shown {
                Some(*target)
            } else {
                view.players
                    .iter()
                    .find(|seat| seat.graveyard.iter().any(|entry| entry.id == *target))
                    .map(|seat| seat.id)
            };
            if let Some(to) = to {
                add(card.id, to, ATTACK);
            }
        }
        if let Some(source) = card.source {
            add(source, card.id, SOURCE);
        }
        if let Some(paired) = card.paired {
            add(card.id, paired, PAIRED);
        }
        for banded in &card.banded {
            add(card.id, *banded, BANDED);
        }
        if let Some(player) = card
            .attached_to
            .filter(|id| positions.players.contains_key(id))
        {
            add(card.id, player, ENCHANTED_PLAYER);
        }
    }
    arrows.retain(|arrow| arrow.from.distance(arrow.to) > 12.0);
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

fn bezier(curve: &[Pos2; 3], t: f32) -> Pos2 {
    let [start, control, end] = *curve;
    let u = 1.0 - t;
    pos2(
        u * u * start.x + 2.0 * u * t * control.x + t * t * end.x,
        u * u * start.y + 2.0 * u * t * control.y + t * t * end.y,
    )
}

/// How far along its curve an arrow has drawn itself `age` seconds after appearing.
pub fn arrow_reach(age: f64) -> f32 {
    egui::emath::easing::cubic_out((age / 0.38).clamp(0.0, 1.0) as f32)
}

/// Draws an arrow as light: a layered glow under a bright core that draws itself out from the
/// acting card, pulses of light flowing toward the target, a breathing head and a ripple
/// where it lands. `flow`, 0 to 1, is how lively the pulses, head and ripple are: at 0 the
/// arrow is still and looks the same at any `time`.
pub fn paint_arrow(painter: &egui::Painter, arrow: &Arrow, time: f64, age: f64, flow: f32) {
    const SAMPLES: usize = 48;
    const PULSES: usize = 5;
    let curve = arrow_curve(arrow.from, arrow.to);
    let reach = arrow_reach(age);
    if reach <= 0.0 {
        return;
    }
    let path: Vec<Pos2> = (0..=SAMPLES)
        .map(|index| bezier(&curve, reach * index as f32 / SAMPLES as f32))
        .collect();
    let color = arrow.color;
    let core = theme::mix(color, Color32::WHITE, 0.45);
    for (thickness, strength) in [(24.0_f32, 0.08), (14.0, 0.16), (7.5, 0.34)] {
        painter.add(Shape::line(
            path.clone(),
            Stroke::new(thickness, color.gamma_multiply(strength)),
        ));
    }
    painter.add(Shape::line(path.clone(), Stroke::new(2.8_f32, core)));

    // Pulses travel from source to target and fade in and out at the ends.
    for index in (0..PULSES).filter(|_| flow > 0.0) {
        let along = (time * 0.55 + index as f64 / PULSES as f64).fract() as f32;
        if along > reach {
            continue;
        }
        let fade = (along * 6.0).min((1.0 - along) * 6.0).clamp(0.0, 1.0) * flow;
        let at = bezier(&curve, along);
        painter.circle_filled(at, 9.0, color.gamma_multiply(0.24 * fade));
        painter.circle_filled(
            at,
            3.6,
            theme::mix(color, Color32::WHITE, 0.75).gamma_multiply(fade),
        );
    }

    let tip = *path.last().unwrap_or(&arrow.to);
    let behind = bezier(&curve, (reach - 0.05).max(0.0));
    let breath = 1.0 + 0.1 * flow * (time * 5.0).sin() as f32;
    painter.add(Shape::convex_polygon(
        arrow_head(behind, tip, 26.0 * breath).to_vec(),
        color.gamma_multiply(0.25),
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        arrow_head(behind, tip, 17.0 * breath).to_vec(),
        core,
        Stroke::new(1.5_f32, Color32::from_black_alpha(150)),
    ));
    if reach >= 1.0 && flow > 0.0 {
        let ripple = (time * 0.9).fract() as f32;
        painter.circle_stroke(
            arrow.to,
            9.0 + 20.0 * ripple,
            Stroke::new(2.0_f32, color.gamma_multiply(0.7 * (1.0 - ripple) * flow)),
        );
    }
    painter.circle_filled(arrow.from, 7.0, color.gamma_multiply(0.3));
    painter.circle_filled(arrow.from, 3.0, core);
}

/// Whether Alt+E (enlarge the card) and Alt+S (enlarge what goes with it) are held, the stock
/// client's keys; Option on a Mac.
fn enlarge_keys(ui: &egui::Ui) -> (bool, bool) {
    ui.input(|input| {
        let alt = input.modifiers.alt && !input.modifiers.command;
        (
            alt && input.key_down(egui::Key::E),
            alt && input.key_down(egui::Key::S),
        )
    })
}
#[cfg(test)]
mod tests {
    #[test]
    fn a_preview_too_wide_for_either_side_goes_above_the_card_not_over_it() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1120.0, 790.0));
        // Fire // Ice lifted in the hand, its sideways preview 720 wide.
        let card = Rect::from_min_size(pos2(575.0, 615.0), vec2(75.0, 110.0));
        let size = vec2(720.0, 320.0);
        let (at, scale) = preview_place(card, size, screen);
        assert_eq!(scale, 1.0);
        let shown = Rect::from_min_size(at, size);
        assert!(!shown.intersects(card), "{shown:?} over {card:?}");
        assert!(screen.contains_rect(shown), "{shown:?} on the window");
        assert!(shown.bottom() <= card.top(), "above the card: {shown:?}");
        // An upright preview with room beside the card stays beside it, at its top.
        let narrow = vec2(600.0, 420.0);
        let card = Rect::from_min_size(pos2(330.0, 300.0), vec2(75.0, 110.0));
        assert_eq!(
            preview_place(card, narrow, screen),
            (pos2(415.0, 300.0), 1.0)
        );
        let card = Rect::from_min_size(pos2(1000.0, 300.0), vec2(75.0, 110.0));
        assert_eq!(
            preview_place(card, narrow, screen),
            (pos2(390.0, 300.0), 1.0)
        );
        // Room on no side: shrunk to fit beside the card, where it is largest, not over it.
        let card = Rect::from_min_size(pos2(500.0, 300.0), vec2(75.0, 110.0));
        let large = vec2(720.0, 700.0);
        let (at, scale) = preview_place(card, large, screen);
        let shown = Rect::from_min_size(at, large * scale);
        assert!(scale < 1.0 && scale > 0.6, "{scale}");
        assert!(!shown.intersects(card), "{shown:?} over {card:?}");
        assert!(screen.contains_rect(shown), "{shown:?} on the window");
    }

    /// Where no side of the card has room for its preview, the preview is shrunk to fit beside
    /// it, not laid over it: the card stays hovered, so the preview stays (the review of
    /// 2026-12-10; over the card it took the card's hover, every frame).
    #[test]
    fn a_preview_over_its_card_leaves_the_card_hovered() {
        let context = egui::Context::default();
        let card = GameCard {
            name: "Fire // Ice".into(),
            rules: "A sentence that wraps the rules onto many lines. ".repeat(10),
            ..GameCard::default()
        };
        let card_rect = Rect::from_min_size(pos2(100.0, 100.0), vec2(100.0, 140.0));
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0));
        let mut icons = SetIcons::new(std::path::PathBuf::new());
        let mut hovered = Vec::new();
        let mut shown = None;
        let mut clips = Vec::new();
        for frame in 0..6 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(f64::from(frame) * 0.05),
                events: vec![egui::Event::PointerMoved(pos2(150.0, 170.0))],
                ..Default::default()
            };
            let output = context.run(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    let response = ui.interact(card_rect, egui::Id::new("card"), Sense::click());
                    hovered.push(response.hovered());
                });
                let preview = Preview {
                    card: &card,
                    what: None,
                    picture: None,
                    missing: false,
                };
                show_preview(
                    context,
                    egui::Id::new("card"),
                    card_rect,
                    preview,
                    &mut icons,
                );
            });
            let layer =
                egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("card").with("preview"));
            shown = context
                .memory(|memory| memory.area_rect(layer.id))
                .map(|rect| context.layer_transform_to_global(layer).unwrap_or_default() * rect);
            clips = output
                .shapes
                .iter()
                .map(|shape| (shape.clip_rect, shape.shape.visual_bounding_rect()))
                .collect();
        }
        let shown = shown.expect("the preview shown");
        assert!(!shown.intersects(card_rect), "{shown:?} over the card");
        assert!(screen.contains_rect(shown), "{shown:?} on the window");
        // Shrunk, none of it is cut off: the clip of all it paints holds the whole of it (the
        // review of 2026-12-10: egui clips an area to the screen in the layer's own points,
        // which the scale shrank too).
        for (clip, bounds) in clips {
            if bounds.intersects(shown.shrink(1.0)) {
                assert!(
                    clip.expand(0.5).contains_rect(shown),
                    "{shown:?} cut by {clip:?}"
                );
            }
        }
        // egui finds what is under the pointer among the last frame's widgets: from the second.
        assert_eq!(hovered[1..], [true; 5], "the card hovered in every frame");
    }

    #[test]
    fn a_printing_without_a_number_shows_its_set_alone() {
        let card = |number: &str| GameCard {
            set: "M20".into(),
            number: number.into(),
            ..GameCard::default()
        };
        assert_eq!(printing_text(&card("12")), "M20 #12");
        assert_eq!(printing_text(&card("")), "M20", "a token: no bare #");
    }

    #[test]
    fn xmage_icons_become_tags_with_their_hints_in_the_text() {
        let icon = |kind: &str, text: &str, hint: &str| crate::game::CardIcon {
            kind: kind.into(),
            text: text.into(),
            hint: hint.into(),
        };
        let card = GameCard {
            commander: true,
            icons: vec![
                icon("ABILITY_FLYING", "", "Flying"),
                icon("OTHER_FACEDOWN", "", "Card is face down"),
                icon("OTHER_COST_X", "x=3", "Announced X = 3"),
                icon("OTHER_HAS_TARGETS", "T-2", "Has 2 target(s)."),
                icon("RINGBEARER", "", "Ring-bearer"),
                icon("OTHER_HAS_RESTRICTIONS", "", "Can't attack."),
            ],
            ..GameCard::default()
        };
        let tags: Vec<String> = icon_tags(&card).into_iter().map(|(text, _)| text).collect();
        // Flying is the keyword row's, face down the card back's.
        assert_eq!(tags, ["👑", "X=3", "➡2", "💍", "⛔"]);
        assert_eq!(
            icon_hints(&card),
            [
                "Announced X = 3",
                "Has 2 target(s).",
                "Ring-bearer",
                "Can't attack."
            ]
        );
    }

    #[test]
    fn a_picture_lies_on_whole_pixels_at_its_copys_size() {
        let mesh_of = |rect: Rect, size: [usize; 2], pixels: f32, angle: f32| {
            let upright = fitted(rect, size, pixels);
            let mut mesh = picture_mesh(egui::TextureId::default(), upright);
            mesh.rotate(Rot2::from_angle(angle), rect.center());
            on_pixels(&mut mesh, pixels);
            mesh.calc_bounds()
        };
        let whole = |value: f32| (value - value.round()).abs() < 0.01;
        // A card 89.6 pixels wide at 1.25 pixels a point, drawn from its 90-pixel copy.
        for (pixels, angle) in [(1.25, 0.0), (1.25, FRAC_PI_2), (1.0, 0.0), (1.5, FRAC_PI_2)] {
            let rect =
                Rect::from_min_size(pos2(10.37, 20.81), vec2(89.6, 89.6 * CARD_ASPECT) / pixels);
            let bounds = mesh_of(rect, [90, 125], pixels, angle);
            let (left, top) = (bounds.left() * pixels, bounds.top() * pixels);
            let (width, height) = (bounds.width() * pixels, bounds.height() * pixels);
            assert!(whole(left) && whole(top), "{pixels} {angle}: {bounds:?}");
            let size = if angle == 0.0 {
                (90.0, 125.0)
            } else {
                (125.0, 90.0)
            };
            assert!(
                (width - size.0).abs() < 0.01 && (height - size.1).abs() < 0.01,
                "{bounds:?}"
            );
        }
        // A copy of another size, shown while the right one is made, fills the card.
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(120.0, 120.0 * CARD_ASPECT));
        assert_eq!(fitted(rect, [90, 125], 1.0), rect);
    }

    #[test]
    fn a_picture_with_its_height_in_whole_points_is_drawn_at_its_copys_size() {
        // The inspector rounds its pictures' height to whole points: at 1.25 pixels a point, a
        // picture 174 points wide is 243 points high (303.75 pixels); its copy is 218 by 304.
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(174.0, 243.0));
        let width = crate::card_images::width_for_test(174.0 * 1.25);
        let height = (width as f32 * CARD_ASPECT).round() as usize;
        let drawn = fitted(rect, [width as usize, height], 1.25);
        assert!(
            (drawn.width() * 1.25 - width as f32).abs() < 0.001,
            "{drawn:?}"
        );
        assert!(
            (drawn.height() * 1.25 - height as f32).abs() < 0.001,
            "{drawn:?}"
        );
        // Every card-shaped view, its height rounded or not, at the usual scales.
        for pixels in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5] {
            for quarter in 4 * 40..4 * 330 {
                let width = quarter as f32 / 4.0;
                let copy = crate::card_images::width_for_test(width * pixels);
                let size = [copy as usize, (copy as f32 * CARD_ASPECT).round() as usize];
                for height in [width * CARD_ASPECT, (width * CARD_ASPECT).round()] {
                    let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
                    let drawn = fitted(rect, size, pixels).size() * pixels;
                    let wanted = vec2(size[0] as f32, size[1] as f32);
                    assert!(
                        (drawn - wanted).length() < 0.01,
                        "{pixels} {width} {height}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_compact_card_at_a_fraction_of_a_pixel_maps_its_copy_one_for_one() {
        // A compact card 90 points wide at 1.25 pixels a point: 112.5 by 84.375 pixels.
        let slot = Rect::from_min_size(pos2(3.3, 7.7), vec2(90.0, 90.0 * COMPACT_ASPECT));
        let pixels = 1.25;
        let copy = crate::card_images::width_for_test(copy_width(slot, false, true) * pixels);
        let size = [copy as usize, (copy as f32 * CARD_ASPECT).round() as usize];
        let upright = Rect::from_min_size(slot.min, (slot.size() * pixels).round() / pixels);
        let part = on_texels(art_cover(upright), size, upright.size() * pixels);
        // As many of the copy's pixels as the screen's it covers, both ways.
        let texels = part.size() * vec2(size[0] as f32, size[1] as f32);
        let drawn = upright.size() * pixels;
        assert!((texels - drawn).length() < 0.001, "{texels:?} {drawn:?}");
    }
    use super::*;

    #[test]
    fn a_compact_card_has_a_copy_its_art_covers_point_for_point() {
        let tile = Rect::from_min_size(pos2(10.0, 20.0), vec2(160.0, 160.0 * COMPACT_ASPECT));
        let width = copy_width(tile, false, true);
        // The part of a copy that wide which the tile shows is as wide and high as the tile.
        let part = art_cover(tile);
        assert!(
            (part.width() * width - tile.width()).abs() < 0.01,
            "{width}"
        );
        let height = width * CARD_ASPECT;
        assert!((part.height() * height - tile.height()).abs() < 0.5);
        // Tapped, the footprint lies sideways and the copy is the same.
        let sideways = Rect::from_min_size(tile.min, vec2(tile.height(), tile.width()));
        assert!((copy_width(sideways, true, true) - width).abs() < 0.01);
        // A full card's copy is its width, upright or sideways.
        let card = Rect::from_min_size(tile.min, vec2(100.0, 100.0 * CARD_ASPECT));
        assert_eq!(copy_width(card, false, false), 100.0);
        let tapped = Rect::from_min_size(tile.min, vec2(card.height(), card.width()));
        assert_eq!(copy_width(tapped, true, false), 100.0);
    }

    #[test]
    fn a_compact_card_s_art_starts_on_a_whole_pixel_of_its_copy() {
        let part = Rect::from_min_size(pos2(0.08, 0.1068), vec2(0.84, 0.4514));
        let drawn = vec2(240.0, 180.0);
        let size = [286, 399];
        let placed = on_texels(part, size, drawn);
        let start = placed.min.to_vec2() * vec2(286.0, 399.0);
        assert!((start - start.round()).length() < 0.001, "{start:?}");
        assert!((placed.width() * 286.0 - 240.0).abs() < 0.001);
        assert!((placed.height() * 399.0 - 180.0).abs() < 0.001);
        // A copy made for another size, shown while the right one is made, is left as it is.
        assert_eq!(on_texels(part, [146, 204], drawn), part);
    }

    #[test]
    fn a_compact_tile_shows_the_whole_art() {
        let tile = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0 * COMPACT_ASPECT));
        let part = art_cover(tile);
        // Nearly the whole art window, not a zoomed slice of it.
        assert!(part.width() / ART_WINDOW.width() > 0.98, "{part:?}");
        assert!(part.height() / ART_WINDOW.height() > 0.98, "{part:?}");
    }

    #[test]
    fn a_card_without_stats_shows_its_counter_in_the_corner() {
        let chalice = GameCard {
            counters: vec![("charge".into(), 1)],
            ..GameCard::default()
        };
        assert_eq!(corner_counter(&chalice), Some(("charge", 1)));
        // Cards with stats keep them there, and their counters as tags.
        let walker = GameCard {
            stats: "3 loyalty".into(),
            ..chalice.clone()
        };
        assert_eq!(corner_counter(&walker), None);
        assert_eq!(corner_counter(&GameCard::default()), None);
    }

    #[test]
    fn damage_lowers_the_toughness_shown() {
        let card = |stats: &str, printed: Option<&str>, damage: i64| GameCard {
            stats: stats.into(),
            original_stats: printed.map(str::to_owned),
            damage,
            ..GameCard::default()
        };
        use std::cmp::Ordering::{Equal, Greater};
        assert_eq!(
            damaged_stats(&card("0/2", Some("0/2"), 1)),
            Some(("0".into(), "1".into(), Equal))
        );
        assert_eq!(
            damaged_stats(&card("3/3", Some("2/2"), 2)),
            Some(("3".into(), "1".into(), Greater))
        );
        assert_eq!(
            damaged_stats(&card("2/2", None, 1)),
            Some(("2".into(), "1".into(), Equal))
        );
        assert_eq!(damaged_stats(&card("2/2", None, 0)), None, "undamaged");
        // Lethal damage shows below zero, as on an indestructible creature or one about to die.
        assert_eq!(
            damaged_stats(&card("0/2", Some("0/2"), 3)),
            Some(("0".into(), "-1".into(), Equal))
        );
        assert_eq!(
            damaged_stats(&card("*/3", None, 1)).map(|(_, t, _)| t),
            Some("2".into())
        );
        assert_eq!(
            damaged_stats(&card("4 loyalty", None, 1)),
            None,
            "not a creature's stats"
        );
    }

    #[test]
    fn compact_art_keeps_its_proportions() {
        for (width, height) in [(100.0, 100.0 * CARD_ASPECT), (100.0 * CARD_ASPECT, 100.0)] {
            let card = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
            let part = art_cover(card);
            // Drawn into the card, the part of the picture has the card's own shape.
            let shape = part.width() / (part.height() * CARD_ASPECT);
            assert!(
                (shape - width / height).abs() < 1e-4,
                "{shape} vs {}",
                width / height
            );
            assert!(
                ART_WINDOW.expand(1e-5).contains_rect(part),
                "{part:?} inside the art"
            );
        }
    }

    #[test]
    fn lost_abilities_are_listed() {
        let card = GameCard {
            rules: "Vigilance".into(),
            original_rules: Some("Flying\nVigilance".into()),
            ..GameCard::default()
        };
        assert_eq!(lost_rules(&card), ["Flying"]);
        let unchanged = GameCard {
            rules: "Flying".into(),
            original_rules: Some("Flying".into()),
            ..GameCard::default()
        };
        assert!(lost_rules(&unchanged).is_empty());
        assert!(
            lost_rules(&GameCard::default()).is_empty(),
            "no printed card came"
        );
    }

    #[test]
    fn power_and_toughness_compare_with_their_base_or_the_printed_card() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let card = |stats: &str, printed: Option<&str>| GameCard {
            stats: stats.into(),
            original_stats: printed.map(str::to_owned),
            ..GameCard::default()
        };
        assert_eq!(
            stat_changes(&card("3/3", Some("2/2"))),
            Some((Greater, Greater))
        );
        assert_eq!(
            stat_changes(&card("1/4", Some("2/2"))),
            Some((Less, Greater))
        );
        assert_eq!(
            stat_changes(&card("2/2", Some("2/2"))),
            Some((Equal, Equal))
        );
        assert_eq!(
            stat_changes(&card("4/4", Some("*/*"))),
            None,
            "not a number"
        );
        assert_eq!(
            stat_changes(&card("2/2", None)),
            None,
            "nothing printed came"
        );
        assert_eq!(stat_changes(&card("3 loyalty", Some("3/3"))), None);
        // A 4/4 turned into a 1/1 Frog and given +1/+0: green power against the Frog's base, as
        // the stock client colours it, though both are below the printed card's.
        let frog = GameCard {
            base_stats: Some((1, 1)),
            ..card("2/1", Some("4/4"))
        };
        assert_eq!(stat_changes(&frog), Some((Greater, Equal)));
        assert_eq!(stat_colour(Greater), Color32::from_rgb(120, 230, 140));
        assert_eq!(stat_colour(Equal), Color32::WHITE);
    }

    #[test]
    fn the_stack_pile_keeps_its_top_card_readable() {
        let (width, peek) = pile_layout(vec2(240.0, 600.0), 1);
        assert_eq!(width, 240.0, "one object as wide as the column allows");
        assert!(peek > 0.0);
        let (width, peek) = pile_layout(vec2(240.0, 500.0), 6);
        let height = width * CARD_ASPECT + peek * 5.0;
        assert!(
            width > 190.0 && height <= 500.5,
            "six fit: {width} wide, {height} tall"
        );
        assert!((peek / (width * CARD_ASPECT) - STACK_PEEK).abs() < 1e-4);
        let (width, peek) = pile_layout(vec2(240.0, 400.0), 12);
        assert!(
            width >= STACK_MIN_PILE_WIDTH,
            "a tall pile packs closer before it shrinks"
        );
        assert!((peek / (width * CARD_ASPECT) - STACK_PEEK_TIGHT).abs() < 1e-4);
        let (width, _) = pile_layout(vec2(240.0, 400.0), 30);
        assert_eq!(width, STACK_MIN_PILE_WIDTH, "past that the column scrolls");
        assert_eq!(
            pile_layout(vec2(90.0, 400.0), 1).0,
            90.0,
            "never wider than the column"
        );
    }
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
        let pose = Pose::new(tapped, true, 1.0);
        // The upright card's top centre moves to the right edge's centre.
        let top = pose.point(0.5, 0.0);
        assert!(
            (top.x - 139.0).abs() < 0.01 && (top.y - 50.0).abs() < 0.01,
            "{top:?}"
        );
        // Its P/T box (bottom right) ends up at the bottom left, as in the stock client.
        let pt = pose.point(0.85, 0.885);
        assert!(pt.x < 30.0 && pt.y > 75.0, "{pt:?}");
        // Fully turned, the card fills its landscape slot exactly.
        let bounds = pose.bounds();
        assert!((bounds.min - tapped.min).length() < 0.01);
        assert!((bounds.max - tapped.max).length() < 0.01);
        // The turn pivots on the centre of the shared bottom-left square at every step.
        let halfway = Pose::new(tapped, true, 0.5);
        assert_eq!(halfway.pivot, pose.pivot);
        assert_eq!(pose.pivot, Pos2::new(50.0, 50.0));
        let upright = Rect::from_min_size(Pos2::ZERO, slot_size(100.0, false));
        assert_eq!(
            Pose::new(upright, false, 0.0).point(0.5, 0.5),
            Pos2::new(50.0, 69.5)
        );
    }

    #[test]
    fn creatures_go_left_and_walkers_then_artifacts_right() {
        let mut commander = card(4, "Atraxa", "CREATURE");
        commander.commander = true;
        let seat = GamePlayer {
            battlefield: vec![
                card(1, "Signet", "ARTIFACT"),
                card(2, "Bear", "CREATURE"),
                card(3, "Jace", "PLANESWALKER"),
                commander,
                card(5, "Anthem", "ENCHANTMENT"),
                card(6, "Elf", "CREATURE"),
                card(7, "Forest", "LAND"),
            ],
            ..GamePlayer::default()
        };
        let row: Vec<(&str, u8)> = rows(&seat, false, |_| PileRole::Normal)[0]
            .iter()
            .map(|slot| (slot.pile[0].name.as_str(), slot.section))
            .collect();
        assert_eq!(
            row,
            [
                ("Bear", 0),
                ("Elf", 0),
                ("Jace", 1),
                ("Atraxa", 1),
                ("Signet", 2),
                ("Anthem", 2),
            ]
        );
    }

    #[test]
    fn sections_follow_one_another_with_room_between() {
        let size = Vec2::new(100.0, 140.0);
        let gap = Vec2::new(10.0, 10.0);
        // Two creatures, a planeswalker and an artifact in a wide row: they follow from the
        // left, with more room where a section starts, and nothing pinned to the right edge.
        let (rects, height) = section_flow_rects(1000.0, &[size; 4], &[0, 0, 1, 2], gap);
        let lefts: Vec<f32> = rects.iter().map(|rect| rect.min.x).collect();
        assert_eq!(
            lefts,
            [0.0, 110.0, 220.0 + SECTION_GAP, 330.0 + 2.0 * SECTION_GAP]
        );
        assert_eq!(height, 140.0);
        // A section that doesn't fit wraps to the next line, starting at the left edge without
        // the extra room.
        let (rects, height) = section_flow_rects(330.0, &[size; 4], &[0, 0, 0, 2], gap);
        assert_eq!(rects[2].min.x, 220.0);
        assert_eq!((rects[3].min.x, rects[3].min.y), (0.0, 150.0));
        assert_eq!(height, 290.0);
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
        let bottom = rows(&seat, false, |_| PileRole::Normal);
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
        assert!(
            bottom[0][3].section == 0 && bottom[0][4].section == 2,
            "the Relic goes in a section of its own"
        );
        let top = rows(&seat, true, |_| PileRole::Normal);
        assert_eq!(top[0][0].pile[0].name, "Forest");
        // With stock's box off, the others take a row of their own, in stock's order:
        // creatures, lands, others at the bottom; lands, others, creatures at the top.
        let own = rows_with(&seat, false, |_| PileRole::Normal, false);
        assert_eq!(
            names(&own),
            vec![
                vec![
                    vec!["Bear", "Bear"],
                    vec!["Bear"],
                    vec!["Aura", "Bear"],
                    vec!["Dryad Arbor"],
                ],
                vec![vec!["Forest", "Forest"]],
                vec![vec!["Relic"]],
            ]
        );
        let own_top = rows_with(&seat, true, |_| PileRole::Normal, false);
        assert_eq!(own_top[1][0].pile[0].name, "Relic");
        assert_eq!(own_top[2][0].pile[0].name, "Bear");
        // Attackers never share a pile with creatures that stay home.
        let split = rows(&seat, false, |id| {
            if id == Uuid::from_u64_pair(0, 2) {
                PileRole::Attacker
            } else {
                PileRole::Normal
            }
        });
        assert_eq!(split[0][0].pile.len(), 1);
    }

    #[test]
    fn selectable_islands_get_separate_click_areas_only_while_targeting() {
        let seat = GamePlayer {
            battlefield: (1..=4)
                .map(|id| GameCard {
                    tapped: true,
                    ..card(id, "Island", "LAND")
                })
                .collect(),
            ..GamePlayer::default()
        };
        let targets = [seat.battlefield[0].id, seat.battlefield[1].id];
        for top in [true, false] {
            let split = rows(&seat, top, |id| {
                if targets.contains(&id) {
                    PileRole::Target(id)
                } else {
                    PileRole::Normal
                }
            });
            assert_eq!(
                split[0]
                    .iter()
                    .map(|slot| slot.pile.len())
                    .collect::<Vec<_>>(),
                [1, 1, 2]
            );
            assert_eq!(rows(&seat, top, |_| PileRole::Normal)[0][0].pile.len(), 4);
        }
    }

    #[test]
    fn a_land_played_this_turn_joins_its_twins_on_top() {
        let land = |id: u64, entered: bool| GameCard {
            id: Uuid::from_u64_pair(0, id),
            name: "Urza's Tower".into(),
            types: "LAND".into(),
            entered,
            // As XMage sends a land played this turn.
            summoning_sickness: entered,
            ..GameCard::default()
        };
        // XMage may list the new one first; it still goes on top of the pile.
        let seat = GamePlayer {
            battlefield: vec![land(3, true), land(1, false), land(2, false)],
            ..GamePlayer::default()
        };
        let rows = rows(&seat, false, |_| PileRole::Normal);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 1, "one pile");
        let ids: Vec<u64> = rows[0][0]
            .pile
            .iter()
            .map(|card| card.id.as_u64_pair().1)
            .collect();
        assert_eq!(ids, [1, 2, 3]);
    }

    #[test]
    fn piles_and_attachments_share_one_bottom_aligned_footprint() {
        let (one, two) = (card(1, "Spawn", "CREATURE"), card(2, "Spawn", "CREATURE"));
        let pile = Slot {
            pile: vec![&one, &two],
            attachments: Vec::new(),
            section: 0,
        };
        let (size, rects) = slot_rects(&pile, 100.0);
        assert!((rects[1].min - Pos2::new(7.0, 13.9)).length() < 0.01);
        assert_eq!(size, rects[1].max.to_vec2());
        let host = Slot {
            pile: vec![&one],
            attachments: vec![&two],
            section: 0,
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
        let ends = |arrows: &[Arrow]| -> Vec<(Pos2, Pos2, Color32)> {
            arrows
                .iter()
                .map(|arrow| (arrow.from, arrow.to, arrow.color))
                .collect()
        };
        let combat = arrows(&view, &positions);
        assert_eq!(
            ends(&combat),
            vec![
                (rect(0.0).center(), rect(600.0).center(), BLOCKED),
                (rect(200.0).center(), rect(0.0).center(), BLOCK),
            ]
        );
        assert_eq!(
            (combat[0].from_id, combat[0].to_id),
            (attacker.id, defender)
        );
        positions.hovered = Some(spell.id);
        let all = ends(&arrows(&view, &positions));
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
    fn seats_fit_their_fixed_region_including_opened_zones() {
        let seat = GamePlayer {
            battlefield: (0..12)
                .map(|id| card(id, &format!("Card {id}"), "CREATURE"))
                .collect(),
            ..GamePlayer::default()
        };
        let measure = |zones: &'static [usize]| {
            let seat = &seat;
            move |width, area| seat_height(width, area, seat, true, zones, &|_| PileRole::Normal)
        };
        let roomy = fit_width(Vec2::new(2400.0, 400.0), measure(&[]));
        let tight = fit_width(Vec2::new(1200.0, 350.0), measure(&[]));
        assert!(roomy > tight, "{roomy} > {tight}");
        assert!(measure(&[])(roomy, 2400.0) <= 400.0);
        assert!(roomy == *FIT_WIDTHS.end() || measure(&[])(roomy + 2.0, 2400.0) > 400.0);
        // Opening a graveyard of ten cards shrinks the board's cards to keep it all visible.
        let with_graveyard = fit_width(Vec2::new(2400.0, 400.0), measure(&[10]));
        assert!(measure(&[10])(with_graveyard, 2400.0) <= 400.0);
        assert!(with_graveyard < roomy, "{with_graveyard} < {roomy}");
        assert_eq!(
            fit_width(Vec2::new(300.0, 50.0), measure(&[])),
            *FIT_WIDTHS.start()
        );
    }

    #[test]
    fn two_players_split_the_table_and_more_sit_two_to_a_line() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 810.0));
        let two = seat_regions(area, 2, 10.0);
        assert_eq!(
            two[0],
            Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 400.0))
        );
        assert_eq!(two[1].min, Pos2::new(0.0, 410.0));
        let three = seat_regions(area, 3, 10.0);
        assert_eq!(three[0].width(), 495.0);
        assert_eq!(three[1].min.x, 505.0);
        // The odd last seat, the local player, spans the bottom line.
        assert_eq!((three[2].width(), three[2].min.y), (1000.0, 410.0));
        let four = seat_regions(area, 4, 10.0);
        assert_eq!(four[3].min, Pos2::new(505.0, 410.0));
        // The stack column's cards shrink until every section fits its box.
        let stack = fit_sections(Vec2::new(260.0, 400.0), &[9, 2], 30.0, 150.0);
        let height = |count| {
            30.0 + flow_rects(
                260.0,
                &vec![slot_size(stack, false); count],
                Vec2::new(8.0, 10.0),
            )
            .1
        };
        assert!(height(9) + height(2) <= 400.0);
        assert_eq!(
            fit_sections(Vec2::new(260.0, 4000.0), &[1], 30.0, 150.0),
            150.0
        );
    }

    #[test]
    fn arrows_draw_in_from_the_source_then_hold() {
        assert_eq!(arrow_reach(0.0), 0.0);
        assert!(arrow_reach(0.1) > 0.0 && arrow_reach(0.1) < 1.0);
        assert_eq!(arrow_reach(1.0), 1.0);
        let curve = arrow_curve(Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0));
        assert_eq!(bezier(&curve, 0.0), Pos2::new(0.0, 0.0));
        assert_eq!(bezier(&curve, 1.0), Pos2::new(100.0, 0.0));
    }

    #[test]
    fn pictures_keep_their_rectangle_with_rounded_corners() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 139.0));
        let mesh = picture_mesh(egui::TextureId::default(), rect);
        let bounds = mesh.calc_bounds();
        assert!((bounds.min - rect.min).length() < 0.01 && (bounds.max - rect.max).length() < 0.01);
        // Every rim point maps to its own place in the picture, and none sits in a corner.
        for vertex in &mesh.vertices {
            let expected = pos2(
                (vertex.pos.x - rect.left()) / rect.width(),
                (vertex.pos.y - rect.top()) / rect.height(),
            );
            assert!((vertex.uv - expected).length() < 1e-5);
            assert!(vertex.pos.distance(rect.left_top()) > 1.0);
        }
        assert_eq!(mesh.indices.len() % 3, 0);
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
