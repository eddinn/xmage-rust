//! The stock client's GUI size sliders: the text of dialogs and menus, of logs and chats, and
//! the cards of each area, each apart from the interface size, which scales everything. Stock
//! keeps them as font sizes around 14 (17 for the card pop-up); here each is a percentage of
//! this client's own size for the area, 100 % being as before.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU16, Ordering};

use eframe::egui::{FontFamily, FontId, TextStyle};
use serde::{Deserialize, Serialize};

/// The percentages offered: half to twice the client's own size.
pub const RANGE: std::ops::RangeInclusive<u16> = 50..=200;

/// One slider's area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// Text in dialogs, menus and the rest of the client (stock "Font in dialogs and menu").
    Text,
    /// The game log and every chat.
    Chat,
    /// Cards in the deck editor, the Limited editor and drafts.
    EditorCards,
    /// The enlarged card shown when the pointer rests on one.
    Popup,
    /// A player's panel beside the battlefield: avatar, life and counters.
    PlayerPanel,
    /// Permanents, fitted to the room as before, within this size.
    Battlefield,
    /// Cards in hand and on the stack.
    HandAndStack,
    /// Cards in the graveyard, exile and the other zones, and cards shown in a choice.
    OtherZones,
}

impl Area {
    pub const ALL: [Area; 8] = [
        Area::Text,
        Area::Chat,
        Area::EditorCards,
        Area::Popup,
        Area::PlayerPanel,
        Area::Battlefield,
        Area::HandAndStack,
        Area::OtherZones,
    ];

    /// Its label in Preferences, after the stock slider's.
    pub fn label(self) -> &'static str {
        match self {
            Area::Text => "Font in dialogs and menus",
            Area::Chat => "Font in logs and chats",
            Area::EditorCards => "Cards in the deck editor and drafts",
            Area::Popup => "Card pop-up",
            Area::PlayerPanel => "Player panel",
            Area::Battlefield => "Permanents on the battlefield",
            Area::HandAndStack => "Cards in hand and on the stack",
            Area::OtherZones => "Cards in other zones",
        }
    }

    /// What it sizes, for its tooltip.
    pub fn detail(self) -> &'static str {
        match self {
            Area::Text => "The text of the screens, dialogs, buttons and menus.",
            Area::Chat => "The game log, the game chat and the lobby chat.",
            Area::EditorCards => {
                "The card grids of the deck editor and the Limited editor, and the cards of a \
                 draft pack and your picks. Each grid's own slider applies on top."
            }
            Area::Popup => {
                "The enlarged card shown when the pointer rests on a card, anywhere in the \
                 client."
            }
            Area::PlayerPanel => {
                "The panel beside each battlefield: the avatar, life, library, hand, graveyard \
                 and counters."
            }
            Area::Battlefield => {
                "Permanents still fit the room they have, as before; this sets how large they \
                 may grow and how small they go before rows scroll."
            }
            Area::HandAndStack => {
                "The cards in your hand and the spells and abilities on the stack."
            }
            Area::OtherZones => {
                "Graveyards, exile, revealed and looked-at cards, and the cards a choice shows."
            }
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Every slider's percentage, saved with the appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    pub text: u16,
    pub chat: u16,
    pub editor_cards: u16,
    pub popup: u16,
    pub player_panel: u16,
    pub battlefield: u16,
    pub hand_and_stack: u16,
    pub other_zones: u16,
}

impl Default for Sizes {
    fn default() -> Self {
        Self {
            text: 100,
            chat: 100,
            editor_cards: 100,
            popup: 100,
            player_panel: 100,
            battlefield: 100,
            hand_and_stack: 100,
            other_zones: 100,
        }
    }
}

impl Sizes {
    pub fn get(&self, area: Area) -> u16 {
        *self.slot(area)
    }

    pub fn slot_mut(&mut self, area: Area) -> &mut u16 {
        match area {
            Area::Text => &mut self.text,
            Area::Chat => &mut self.chat,
            Area::EditorCards => &mut self.editor_cards,
            Area::Popup => &mut self.popup,
            Area::PlayerPanel => &mut self.player_panel,
            Area::Battlefield => &mut self.battlefield,
            Area::HandAndStack => &mut self.hand_and_stack,
            Area::OtherZones => &mut self.other_zones,
        }
    }

    fn slot(&self, area: Area) -> &u16 {
        match area {
            Area::Text => &self.text,
            Area::Chat => &self.chat,
            Area::EditorCards => &self.editor_cards,
            Area::Popup => &self.popup,
            Area::PlayerPanel => &self.player_panel,
            Area::Battlefield => &self.battlefield,
            Area::HandAndStack => &self.hand_and_stack,
            Area::OtherZones => &self.other_zones,
        }
    }
}

static CURRENT: [AtomicU16; 8] = [const { AtomicU16::new(100) }; 8];

/// Makes `sizes` the ones in use.
pub fn set(sizes: &Sizes) {
    for area in Area::ALL {
        CURRENT[area.index()].store(sizes.get(area), Ordering::Relaxed);
    }
}

/// An area's size as a factor of the client's own: 1.0 at 100 %.
pub fn factor(area: Area) -> f32 {
    percent_factor(CURRENT[area.index()].load(Ordering::Relaxed))
}

/// A percentage as a factor, kept within [`RANGE`].
fn percent_factor(percent: u16) -> f32 {
    f32::from(percent.clamp(*RANGE.start(), *RANGE.end())) / 100.0
}

/// The client's text styles at `factor` of their own sizes.
pub fn text_styles(factor: f32) -> BTreeMap<TextStyle, FontId> {
    BTreeMap::from([
        (
            TextStyle::Heading,
            FontId::new(24.0 * factor, FontFamily::Proportional),
        ),
        (
            TextStyle::Body,
            FontId::new(14.5 * factor, FontFamily::Proportional),
        ),
        (
            TextStyle::Button,
            FontId::new(14.5 * factor, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(12.0 * factor, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.0 * factor, FontFamily::Monospace),
        ),
    ])
}

/// Gives `ui` the chat font: the logs' and chats' own size in place of the dialogs'.
pub fn use_chat_font(ui: &mut eframe::egui::Ui) {
    ui.style_mut().text_styles = text_styles(factor(Area::Chat));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slider_sets_its_own_area_and_old_settings_read_as_before() {
        let old: Sizes = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Sizes::default());
        let mut sizes = Sizes::default();
        *sizes.slot_mut(Area::Popup) = 150;
        *sizes.slot_mut(Area::Chat) = 900;
        assert_eq!(sizes.get(Area::Popup), 150);
        assert_eq!(sizes.get(Area::Text), 100);
        assert_eq!(percent_factor(sizes.get(Area::Popup)), 1.5);
        assert_eq!(
            percent_factor(sizes.get(Area::Chat)),
            2.0,
            "kept within the range"
        );
        assert_eq!(percent_factor(10), 0.5);
        assert_eq!(text_styles(2.0)[&TextStyle::Body].size, 29.0);
    }
}
