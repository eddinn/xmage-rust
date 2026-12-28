use crate::theme::CardPopup;
use crate::theme::ShowScroll;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use eframe::egui::{self, RichText};

use crate::card_images::CardImages;
use crate::catalogue::{DeckSummary, Face, MissingPrinting, Printing, Store};
use crate::commander_power::{BracketCards, PowerLevel};
use crate::deck::{Deck, Entry, Zone};
use crate::deck_generator;
use crate::deck_grid::{self, DeckGrids, GridAction, GridCard, GridPainter, Outcome, Role};
use crate::deck_list::{self, ExportFormat, Format};
use crate::deck_stats::{self, CURVE_STEPS, StatCard, Stats, TYPES};
use crate::land_dialog::{Asked, LandDialog};
use crate::lands::{self, LandCard};
use crate::legality::{self, Check, FORMATS, Verdict};
use crate::mana;
use crate::native_file::{self, Answer, Filter, Pending};
use crate::popular_decks::{self, PopularDeck};
use crate::theme;

/// Every deck list format the editor imports, as the stock client does.
const DECK_LISTS: Filter = ("Deck lists", deck_list::EXTENSIONS);
const EXPORTS: [Filter; 3] = [
    ("XMage deck", &["dck"]),
    ("MTGO text", &["txt"]),
    ("MTG Arena", &["mtga"]),
];
/// Arena names a deck from the clipboard this way, numbering repeats.
const IMPORTED: &str = "Imported Deck";
/// Each deck's chosen format, by deck ID, in the settings table.
const DECK_FORMATS: &str = "deck-formats";
/// The setting key of each deck's deck box: the printing it shows on the deck wall.
const DECK_COVERS: &str = "deck-covers";
/// The setting key of the deck's view, cards or list.
const DECK_VIEW: &str = "deck-view";

/// A deck box's printing: set code, collector number and name.
type Cover = (String, String, String);

/// One deck on the deck wall, as MTG Arena's Decks page shows it.
struct WallTile {
    id: String,
    name: String,
    cover: Option<Cover>,
    cards: u32,
    format: Option<&'static str>,
    /// The deck's standing in its chosen format, and the problems when it isn't legal there.
    verdict: Option<(Verdict, Vec<String>)>,
    /// Your games with the deck on this device.
    record: Option<crate::catalogue::Tally>,
}

enum Switch {
    New,
    Open(String),
    /// A deck read from a list, with what the import says about it.
    Imported(Deck, (String, bool), Vec<String>),
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAction {
    Import,
    Export,
    /// Save the deck as a file of its own choosing.
    SaveAs,
}

enum Dialog {
    Unsaved(Switch),
    /// A deck list pasted or typed in, as the stock clipboard import takes it.
    List(String),
    Lands(LandDialog),
    Generate(Box<GenerateDialog>),
    TestHand(Box<TestHand>),
    /// A saved deck to delete once asked, by its id and name.
    Delete {
        id: String,
        name: String,
    },
    /// The stock Mana Analyser's charts.
    Analyse(Box<crate::mana_analyser::Analysis>),
    /// Stock's question before blinging the grid's cards, or switching them to their oldest
    /// printings.
    Bling(Role),
    OldVersion(Role),
    /// What a grid tool did, as stock's message says it.
    Message(String),
    /// Stock's "Export to clipboard": the format chosen and the text, which may be edited
    /// before it is copied.
    Export(ExportFormat, String),
}

/// The height the test hand's dialog takes besides its cards: the frame, the heading, the
/// status line and the buttons.
const TEST_HAND_FRAME: f32 = 200.0;

/// A sample opening hand from the main deck, as deck-building sites deal one: seven cards
/// from a shuffled deck, more on request, and the London mulligan, which deals seven again and
/// puts one card per mulligan on the bottom.
struct TestHand {
    library: Vec<Entry>,
    hand: Vec<Entry>,
    mulligans: usize,
    /// Cards still to put on the bottom for this mulligan.
    to_bottom: usize,
    random: deck_generator::Random,
}

impl TestHand {
    fn new(deck: &Deck) -> Self {
        let mut hand = Self {
            library: Vec::new(),
            hand: Vec::new(),
            mulligans: 0,
            to_bottom: 0,
            random: deck_generator::Random::from_clock(),
        };
        hand.deal(deck, 0);
        hand
    }

    /// Shuffles the whole main deck and deals seven, with `mulligans` to put back.
    fn deal(&mut self, deck: &Deck, mulligans: usize) {
        let mut library: Vec<Entry> = deck
            .section(Zone::Main)
            .entries
            .iter()
            .flat_map(|entry| {
                std::iter::repeat_n(
                    Entry {
                        quantity: 1,
                        ..entry.clone()
                    },
                    usize::from(entry.quantity),
                )
            })
            .collect();
        for index in (1..library.len()).rev() {
            let other = self.random.below(index + 1);
            library.swap(index, other);
        }
        let seven = library.len().min(7);
        self.hand = library.drain(..seven).collect();
        self.library = library;
        self.mulligans = mulligans;
        self.to_bottom = mulligans.min(self.hand.len());
    }

    fn draw(&mut self) {
        if !self.library.is_empty() {
            self.hand.push(self.library.remove(0));
        }
    }
}

/// The stock deck generator's choices: colours, size, format, and its options.
struct GenerateDialog {
    /// Whether the dialog shows the popular decks (the first choice) or the random generator.
    popular: bool,
    /// The popular deck shown, by its place in `popular_decks::all`.
    chosen: usize,
    /// The format the popular decks are narrowed to; none for all.
    format_filter: Option<String>,
    options: deck_generator::Options,
    /// The format the cards must be legal in, by its place in [`FORMATS`]; none for any.
    format: Option<usize>,
    /// Stock's "Choose format/set for your deck": the set groups, blocks and sets, and the one
    /// chosen; none for all sets.
    set_entries: Vec<crate::set_groups::SetEntry>,
    set_pick: Option<usize>,
    /// The share the linked sliders take from next, as stock keeps it.
    share_turn: usize,
    error: Option<String>,
}

/// The generator's choices as remembered between dialogs, as stock keeps them.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct GeneratorChoices {
    options: deck_generator::Options,
    /// The format's name and the set choice's words.
    format: Option<String>,
    sets: Option<String>,
}

const GENERATOR_CHOICES: &str = "deck-generator-choices";

impl GenerateDialog {
    /// The dialog with the choices last used to generate a deck.
    fn remembered(store: &Store) -> Self {
        let choices: GeneratorChoices = store
            .setting(GENERATOR_CHOICES)
            .ok()
            .flatten()
            .unwrap_or_default();
        let set_entries = store
            .sets_newest_first()
            .map(|sets| crate::set_groups::set_entries(&sets))
            .unwrap_or_default();
        let set_pick = choices
            .sets
            .as_ref()
            .and_then(|label| set_entries.iter().position(|entry| entry.label == *label));
        Self {
            popular: true,
            chosen: 0,
            format_filter: None,
            format: choices.format.as_ref().and_then(|name| {
                FORMATS
                    .iter()
                    .position(|format| format.name == *name && format.searchable())
            }),
            options: choices.options,
            set_entries,
            set_pick,
            share_turn: 0,
            error: None,
        }
    }

    fn remember(&self, store: &Store) -> Result<()> {
        store.save_setting(
            GENERATOR_CHOICES,
            &GeneratorChoices {
                options: self.options.clone(),
                format: self.format.map(|index| FORMATS[index].name.to_owned()),
                sets: self
                    .set_pick
                    .map(|index| self.set_entries[index].label.clone()),
            },
        )
    }
}

pub struct Editor {
    deck: Deck,
    revision: Option<i64>,
    saved_decks: Vec<DeckSummary>,
    missing_printings: HashSet<(String, String, String)>,
    copies: u16,
    dirty: bool,
    notice: crate::notice::Held<(String, bool)>,
    dialog: Option<Dialog>,
    /// An import or export waiting for the system file dialog.
    file: Option<(FileAction, Pending)>,
    /// When a one-click clipboard import asked the system for the clipboard.
    paste_requested: Option<f64>,
    /// The last import's problems, such as cards the catalogue doesn't know.
    problems: Vec<String>,
    /// The deck's legality in each format of the badge row, kept until the deck changes.
    checks: Vec<Check>,
    checked: Option<u64>,
    /// The deck's EDH power level and bracket findings, as of `checked`.
    commander: Option<Box<(PowerLevel, BracketCards)>>,
    /// The deck's printings XMage's card list lacks, for the deck as it was when checked.
    xmage: Option<(u64, Option<Vec<MissingPrinting>>)>,
    /// The format the deck is built for, as an MTG Arena deck has one: its badge is chosen and
    /// its problems mark the cards.
    format: Option<String>,
    /// The deck's numbers and each main-deck entry's mana value, kept until the deck changes.
    numbers: Option<Numbers>,
    view: DeckView,
    /// The stock editor's grids of the main deck and the sideboard.
    grids: DeckGrids,
    list_sort: ListSort,
    /// Whether the deck wall shows instead of the open deck.
    wall: bool,
    /// Where the sideboard showed last frame, so a printing dropped there goes to it.
    sideboard_zone: Option<egui::Rect>,
    /// A deck deleted since the lobby last asked (its id and name), so the lobby's choices can
    /// follow.
    deleted: Option<(String, String)>,
    /// The deck wall's tiles, read again when the saved decks or their boxes change.
    wall_tiles: Option<Vec<WallTile>>,
}

/// The list's order: as the cards were added, or as MTG Arena and the stock list sort them.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ListSort {
    #[default]
    Added,
    ManaValue,
    Name,
    Colour,
}

impl ListSort {
    const ALL: [Self; 4] = [Self::Added, Self::ManaValue, Self::Name, Self::Colour];

    fn label(self) -> &'static str {
        match self {
            Self::Added => "As added",
            Self::ManaValue => "Mana value",
            Self::Name => "Name",
            Self::Colour => "Colour",
        }
    }
}

/// Stock's Bling sets (`DragCardGrid.blingDeck`): promo printings it adds to a deck.
const BLING_SETS: [&str; 79] = [
    "PCMP", "MPS", "MP2", "EXP", "CP1", "CP2", "CP3", "JGP", "G99", "G00", "G01", "G02", "G03",
    "G04", "G05", "G06", "G07", "G08", "G09", "G10", "G11", "J12", "J13", "J14", "J15", "J16",
    "J17", "J18", "J19", "J20", "PARL", "PAL99", "PAL00", "PAL01", "PAL02", "PAL03", "PAL04",
    "PAL05", "PAL06", "UGIN", "PALP", "PELP", "FNM", "F01", "F02", "F03", "F04", "F05", "F06",
    "F07", "F08", "F09", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17", "F18", "MPR",
    "P03", "P04", "P05", "P06", "P07", "P08", "P09", "P10", "P11", "OVNT", "PJSE", "P2HG", "PGTW",
    "PJAS", "PGPX", "PMEI", "PLS",
];

/// The grids' pictures and hover text, from the catalogue.
pub(crate) struct EditorPainter<'a> {
    pub(crate) store: &'a Store,
    pub(crate) images: &'a mut CardImages,
}

impl GridPainter for EditorPainter<'_> {
    fn picture(&mut self, ui: &egui::Ui, rect: egui::Rect, card: &GridCard) {
        crate::board::printing_picture(
            ui,
            rect,
            &card.name,
            (&card.set, &card.number, false),
            self.images,
        );
    }

    fn preview(&mut self, ui: &mut egui::Ui, card: &GridCard) {
        let entry = Entry {
            set_code: card.set.clone(),
            number: card.number.clone(),
            name: card.name.clone(),
            quantity: 1,
        };
        entry_preview(ui, &entry, self.store, self.images);
    }
}

/// The deck as card pictures in columns by mana value, as in MTG Arena's deck builder (the
/// first choice, his word: decks show their cards), or as a list with quantities and small
/// pictures. The choice is kept on this device.
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum DeckView {
    List,
    #[default]
    Cards,
}

struct Numbers {
    fingerprint: u64,
    stats: Stats,
    /// Each entry's mana cost by printing, in both sections, for the list.
    costs: HashMap<(String, String), String>,
}

impl Editor {
    pub fn new(store: &Store) -> Result<Self> {
        let (deck, revision) = match store.active_deck()? {
            Some((deck, revision)) => (deck, Some(revision)),
            None => (new_deck(), None),
        };
        let missing_printings = missing_printings(store, &deck)?;
        let format = deck_format(store, &deck);
        Ok(Self {
            deck,
            revision,
            saved_decks: store.decks()?,
            missing_printings,
            copies: 1,
            dirty: false,
            notice: Default::default(),
            dialog: None,
            file: None,
            paste_requested: None,
            problems: Vec::new(),
            checks: Vec::new(),
            checked: None,
            commander: None,
            xmage: None,
            format,
            numbers: None,
            view: store.setting(DECK_VIEW).ok().flatten().unwrap_or_default(),
            grids: DeckGrids::remembered(store),
            list_sort: ListSort::Added,
            wall: false,
            sideboard_zone: None,
            deleted: None,
            wall_tiles: None,
        })
    }

    /// The open deck's id while it is saved, for the lobby's Play vs computer.
    pub fn saved_deck_id(&self) -> Option<&str> {
        self.revision.map(|_| self.deck.id.as_str())
    }

    /// The deck deleted since the last call, by its id and name, once.
    pub fn take_deleted(&mut self) -> Option<(String, String)> {
        self.deleted.take()
    }

    /// Reads the decks folder again, as after it changed.
    pub fn reload_decks(&mut self, store: &Store) -> Result<()> {
        self.saved_decks = store.decks()?;
        self.wall_tiles = None;
        Ok(())
    }

    pub fn has_saved_deck(&self) -> bool {
        self.revision.is_some()
    }

    /// The grids were re-sorted, rearranged or resized: what a save writes in the layout
    /// lines changed, so a deck with cards asks before its changes are lost.
    fn layout_changed(&mut self) {
        if self.deck.section(Zone::Main).total() + self.deck.section(Zone::Sideboard).total() > 0 {
            self.dirty = true;
        }
    }

    /// After a catalogue refresh: what was read from the old catalogue is read again, the
    /// missing printings, the grids' sort facts, and (next frame) the format checks and the
    /// Commander badges.
    pub fn refresh_catalogue_matches(&mut self, store: &Store) -> Result<()> {
        self.missing_printings = missing_printings(store, &self.deck)?;
        self.grids.facts.clear();
        self.grids.read_facts(&self.deck, store);
        self.checked = None;
        self.commander = None;
        Ok(())
    }

    fn save(&mut self, store: &Store) -> Result<()> {
        // Saved with the stock editor's layout of the Cards view, as an export is.
        let deck = self.deck_for_export(store);
        let (id, revision) = store.save_deck(&deck, self.revision)?;
        // The deck is in its file now: the editor follows it there whatever comes after, so
        // the next save updates that file rather than making another.
        let old = std::mem::replace(&mut self.deck.id, id.clone());
        self.revision = Some(revision);
        self.dirty = false;
        self.wall_tiles = None;
        self.saved_decks = store.decks()?;
        // A new deck's first save gives it its file: what was kept by its old id follows.
        if old != id {
            store
                .rename_deck_settings(&old, &id)
                .context("the deck is saved, but its format and cover card didn't follow it")?;
        }
        self.notice.set(("Deck saved locally.".into(), false));
        Ok(())
    }

    fn report(&mut self, error: anyhow::Error) {
        self.notice.set((format!("{error:#}"), true));
    }

    /// The notice for the page's own strip: none while a question that shows it in its own
    /// strip is open, so it isn't shown twice.
    fn page_notice(&self, ui: &egui::Ui) -> Option<crate::notice::Shown<'_>> {
        if matches!(
            self.dialog,
            Some(Dialog::Unsaved(_) | Dialog::Delete { .. })
        ) {
            return None;
        }
        self.notice_shown(ui)
    }

    /// The notice for a notice strip: an error in the error colour, information in the
    /// accent.
    fn notice_shown(&self, ui: &egui::Ui) -> Option<crate::notice::Shown<'_>> {
        self.notice.shown(
            ui.visuals().error_fg_color,
            ui.visuals().selection.stroke.color,
        )
    }

    fn switch(&mut self, action: Switch, store: &Store, context: &egui::Context) {
        // A blank deck has nothing to save: what comes in takes its place (see fill_blank).
        let into_blank = matches!(action, Switch::Imported(..)) && self.is_blank();
        if self.dirty && !into_blank {
            self.dialog = Some(Dialog::Unsaved(action));
        } else if let Err(error) = self.apply_switch(action, store, context) {
            self.report(error);
        }
    }

    fn apply_switch(
        &mut self,
        action: Switch,
        store: &Store,
        context: &egui::Context,
    ) -> Result<()> {
        // A deck opened, started or imported shows in the editor.
        if !matches!(action, Switch::Close) {
            self.wall = false;
        }
        let (deck, revision, dirty) = match action {
            Switch::New => (new_deck(), None, false),
            Switch::Open(id) => {
                let (deck, revision) = store.open_deck(&id)?;
                (deck, Some(revision), false)
            }
            Switch::Imported(deck, notice, problems) => {
                let missing_printings = missing_printings(store, &deck)?;
                self.grids.reload();
                self.format = deck_format(store, &deck);
                self.deck = deck;
                self.revision = None;
                self.missing_printings = missing_printings;
                self.dirty = true;
                self.notice.set(notice);
                self.problems = problems;
                return Ok(());
            }
            Switch::Close => {
                self.dirty = false;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
                return Ok(());
            }
        };
        let missing_printings = missing_printings(store, &deck)?;
        self.grids.reload();
        self.format = deck_format(store, &deck);
        self.deck = deck;
        self.revision = revision;
        self.missing_printings = missing_printings;
        self.dirty = dirty;
        self.notice.clear();
        self.problems.clear();
        Ok(())
    }

    pub fn intercept_close(&mut self, context: &egui::Context) -> bool {
        let intercepted = self.dirty && context.input(|input| input.viewport().close_requested());
        if intercepted {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Unsaved(Switch::Close));
        }
        intercepted
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        selection: Option<(&Printing, &[Face])>,
        images: &mut CardImages,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if self.wall { "My decks" } else { "Deck editor" })
                    .size(26.0)
                    .strong(),
            );
            ui.add_space(12.0);
            ui.selectable_value(&mut self.wall, true, "My decks")
                .on_hover_text(
                    "Every saved deck as a deck box, as MTG Arena's Decks page shows them.",
                );
            ui.selectable_value(&mut self.wall, false, "Edit deck");
        });
        ui.add_space(8.0);
        if self.wall {
            self.deck_wall(ui, store, images);
            return;
        }
        // The grids take what is dropped on them; the list takes it anywhere.
        if self.view == DeckView::List {
            self.accept_drop(ui, store);
        }
        // A deck file dropped on the window imports, as in the stock editor.
        let dropped = ui.ctx().input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        if let Some(path) = dropped
            && let Err(error) = self.import_file(&path, false, store, ui.ctx())
        {
            self.report(error);
        }
        self.toolbar(ui, store);
        if ui.ctx().input(|input| !input.raw.hovered_files.is_empty()) {
            ui.weak("Drop the file to import it as a new deck.");
        }
        // The notice strip keeps its space when empty, so the deck list below never jumps
        // under the pointer when a notice comes or goes.
        let strip = crate::notice::strip(ui, "deck-editor", self.page_notice(ui));
        if let Some(label) = strip.label
            && !self.problems.is_empty()
        {
            label.on_hover_ui(|ui| {
                for problem in &self.problems {
                    ui.label(problem);
                }
            });
        }
        if strip.over {
            self.notice.clear();
        }
        ui.add_space(8.0);
        self.metadata(ui);
        ui.add_space(6.0);
        self.legality(ui, store);
        ui.add_space(4.0);
        self.statistics(ui, store);
        ui.add_space(8.0);
        ui.separator();
        self.add_printing(ui, selection);
        ui.separator();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("VIEW").small().color(theme::palette().muted));
            let before = self.view;
            ui.selectable_value(&mut self.view, DeckView::Cards, "Cards");
            ui.selectable_value(&mut self.view, DeckView::List, "List");
            if self.view != before
                && let Err(error) = store.save_setting(DECK_VIEW, &self.view)
            {
                self.report(error);
            }
            if self.view == DeckView::List {
                ui.add_space(10.0);
                crate::combo_box::ComboBox::from_id_salt("deck-list-sort")
                    .selected_text(format!("Sort: {}", self.list_sort.label()))
                    .show_ui(ui, |ui| {
                        for sort in ListSort::ALL {
                            ui.selectable_value(&mut self.list_sort, sort, sort.label());
                        }
                    });
            }
        });
        ui.add_space(4.0);
        if self.view == DeckView::Cards {
            self.card_view(ui, store, images);
            return;
        }
        if ui.available_width() >= 590.0 {
            ui.columns(2, |columns| {
                self.section(&mut columns[0], Zone::Main, store, images);
                self.section(&mut columns[1], Zone::Sideboard, store, images);
                self.sideboard_zone = Some(columns[1].max_rect());
            });
        } else {
            self.section(ui, Zone::Main, store, images);
            ui.add_space(10.0);
            let top = ui.cursor().top();
            self.section(ui, Zone::Sideboard, store, images);
            let used = ui.min_rect();
            self.sideboard_zone = Some(egui::Rect::from_min_max(
                egui::pos2(used.left(), top),
                used.right_bottom(),
            ));
        }
    }

    /// Makes a printing the open deck's deck box. A deck not yet saved has no place on the wall,
    /// so it is saved first.
    fn set_cover(&mut self, store: &Store, cover: Cover) -> Result<()> {
        if self.revision.is_none() {
            self.save(store)?;
        }
        let mut covers: HashMap<String, Cover> = store.setting(DECK_COVERS)?.unwrap_or_default();
        covers.insert(self.deck.id.clone(), cover);
        store.save_setting(DECK_COVERS, &covers)?;
        self.wall_tiles = None;
        Ok(())
    }

    /// The saved decks as deck boxes, as MTG Arena's Decks page shows them: each deck's chosen
    /// card, or its most expensive spell, with its name, size and format. A click opens the
    /// deck; the first box starts a new one.
    fn deck_wall(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        if self.wall_tiles.is_none() {
            match wall_tiles(store, &self.saved_decks) {
                Ok(tiles) => self.wall_tiles = Some(tiles),
                Err(error) => {
                    self.report(error);
                    self.wall_tiles = Some(Vec::new());
                }
            }
        }
        if crate::notice::strip(ui, "deck-wall", self.page_notice(ui)).over {
            self.notice.clear();
        }
        const WIDTH: f32 = 168.0;
        let palette = theme::palette();
        let mut action = None;
        let mut delete = None;
        let tiles = self.wall_tiles.as_deref().unwrap_or_default();
        egui::ScrollArea::vertical()
            .scroll_source(crate::theme::SCROLL)
            .id_salt("deck-wall")
            .auto_shrink([false, false])
            .show_scroll(ui, |ui| {
                // A new deck first, as Arena's first box, then each deck.
                let count = tiles.len() + 1;
                theme::tile_grid(
                    ui,
                    WIDTH,
                    14.0,
                    theme::LEAST_ACROSS,
                    count,
                    |ui, index, width| {
                        let height = width * crate::board::CARD_ASPECT;
                        let Some(tile) = index.checked_sub(1).map(|index| &tiles[index]) else {
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(width, height),
                                egui::Sense::click(),
                            );
                            let hovered = response.hovered();
                            ui.painter().rect(
                                rect,
                                rect.width() * 0.05,
                                palette.raised,
                                egui::Stroke::new(
                                    if hovered { 2.0_f32 } else { 1.0_f32 },
                                    if hovered {
                                        palette.accent
                                    } else {
                                        palette.border
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "+",
                                egui::FontId::proportional(54.0),
                                palette.muted,
                            );
                            if response.clicked() {
                                action = Some(Switch::New);
                            }
                            ui.label(RichText::new("New deck").strong());
                            ui.label(RichText::new(" ").small());
                            return;
                        };
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
                        match &tile.cover {
                            Some((set, number, name)) => crate::board::printing_picture(
                                ui,
                                rect,
                                name,
                                (set, number, false),
                                images,
                            ),
                            None => {
                                ui.painter()
                                    .rect_filled(rect, rect.width() * 0.05, palette.raised);
                            }
                        }
                        let open = tile.id == self.deck.id;
                        // The pointer anywhere on the box, its buttons included.
                        let pointed = ui.rect_contains_pointer(rect);
                        if open || pointed {
                            ui.painter().rect_stroke(
                                rect,
                                rect.width() * 0.05,
                                egui::Stroke::new(
                                    if open { 3.0_f32 } else { 1.5_f32 },
                                    palette.accent,
                                ),
                                // Inside the picture, where no scrolling edge cuts it off.
                                egui::StrokeKind::Inside,
                            );
                        }
                        // The box's deck's two actions on its picture.
                        let (edit, delete_it) = deck_box_actions(ui, rect, index, pointed);
                        if edit {
                            action = Some(Switch::Open(tile.id.clone()));
                        }
                        if delete_it {
                            delete = Some(tile.id.clone());
                        }
                        if response
                            .on_hover_text(if open {
                                "The deck you have open. Click to edit it."
                            } else {
                                "Click to open this deck."
                            })
                            .clicked()
                        {
                            action = Some(Switch::Open(tile.id.clone()));
                        }
                        ui.add(egui::Label::new(RichText::new(&tile.name).strong()).truncate());
                        ui.horizontal(|ui| {
                            let mut details = theme::counted(tile.cards as u64, "card", "cards");
                            if let Some(format) = tile.format {
                                details.push_str(&format!(" · {format}"));
                            }
                            // Your record with the deck, as XMage Nexus keeps it.
                            if let Some(record) = tile.record {
                                details.push_str(&format!(
                                    " · {} of {} won",
                                    record.wins, record.games
                                ));
                            }
                            if let Some((verdict, problems)) = &tile.verdict
                                && matches!(verdict, Verdict::NotLegal | Verdict::Incomplete)
                            {
                                let colour = if *verdict == Verdict::NotLegal {
                                    palette.danger
                                } else {
                                    palette.warning
                                };
                                ui.label(RichText::new("⚠").color(colour))
                                    .on_hover_ui(|ui| {
                                        ui.strong(if *verdict == Verdict::NotLegal {
                                            "Not legal in its format"
                                        } else {
                                            "Not the right size for its format"
                                        });
                                        for problem in problems {
                                            ui.label(problem);
                                        }
                                    });
                            }
                            // Within the column: the whole line shows on hover.
                            ui.add(
                                egui::Label::new(
                                    RichText::new(details).small().color(palette.muted),
                                )
                                .truncate(),
                            );
                        });
                    },
                );
            });
        if let Some(id) = delete {
            self.ask_delete(id);
        }
        if let Some(action) = action {
            // The open deck shows again without reloading it, keeping unsaved changes.
            match action {
                Switch::Open(id) if id == self.deck.id => self.wall = false,
                action => self.switch(action, store, ui.ctx()),
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, store: &Store) {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            // Whether its list was open before this pass, so it reads the decks folder as it
            // opens, however it was closed.
            // (ComboBox keeps its salt as an Id, and makes its own from that.)
            let combo = ui.make_persistent_id(egui::Id::new("saved-decks"));
            let was_open = crate::combo_box::ComboBox::is_open(ui.ctx(), combo);
            crate::combo_box::ComboBox::from_id_salt("saved-decks")
                .selected_text("Saved decks")
                .show_ui(ui, |ui| {
                    // The decks folder is read each time the list opens (not on every frame it
                    // shows), so a deck file copied in meanwhile is listed.
                    if !was_open && let Ok(decks) = store.decks() {
                        let same = decks.len() == self.saved_decks.len()
                            && decks.iter().zip(&self.saved_decks).all(|(read, known)| {
                                read.id == known.id && read.name == known.name
                            });
                        if !same {
                            self.saved_decks = decks;
                            self.wall_tiles = None;
                        }
                    }
                    if self.saved_decks.is_empty() {
                        ui.weak("No saved decks");
                    }
                    for saved in &self.saved_decks {
                        let selected = saved.id == self.deck.id;
                        let response = ui.selectable_label(selected, &saved.name);
                        if response.clicked() && (!selected || self.dirty) {
                            action = Some(Switch::Open(saved.id.clone()));
                        }
                    }
                });
            if ui.button("New deck").clicked() {
                action = Some(Switch::New);
            }
            if ui
                .button("Save deck")
                .on_hover_text("Saves the deck as its .dck file in the decks folder.")
                .clicked()
                && let Err(error) = self.save(store)
            {
                self.report(error);
            }
            // One system file dialog at a time.
            let idle = self.file.is_none() && self.paste_requested.is_none();
            let decks_folder = crate::locations::remembered(crate::locations::Place::Decks);
            if ui
                .add_enabled(idle, egui::Button::new("Save as…"))
                .on_hover_text(
                    "Saves the deck under another name or in another folder; in the decks \
                     folder it becomes that deck, elsewhere a copy is saved there.",
                )
                .clicked()
            {
                let name = native_file::file_name(&self.deck.name, "dck");
                let pending = match decks_folder
                    .as_deref()
                    .filter(|folder| std::fs::create_dir_all(folder).is_ok())
                {
                    Some(folder) => native_file::save_in(
                        ui.ctx(),
                        "Save the deck as",
                        &[native_file::DECK_FILES],
                        &name,
                        folder,
                    ),
                    None => native_file::save(
                        ui.ctx(),
                        "Save the deck as",
                        &[native_file::DECK_FILES],
                        &name,
                    ),
                };
                self.file = Some((FileAction::SaveAs, pending));
            }
            // Each menu whole on a row: in the area that disables it, a button would squeeze into
            // what is left of the row, a letter a line, rather than wrap.
            theme::wrap_before_button(ui, "Import");
            ui.add_enabled_ui(idle, |ui| {
                crate::theme::menu_button(ui, "Import", |ui| {
                    if ui
                        .button("From the clipboard")
                        .on_hover_text(
                            "Copy a deck list from MTG Arena, MTGO, a website or a file, then \
                             choose this to add it as a new deck.",
                        )
                        .clicked()
                    {
                        // As in MTG Arena: read the clipboard straight away. Text fields
                        // let go of the keyboard first so the paste reaches only the import.
                        ui.ctx().memory_mut(|memory| memory.stop_text_input());
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        self.paste_requested = Some(ui.ctx().input(|input| input.time));
                        ui.close();
                    }
                    if ui.button("From a file…").clicked() {
                        let pending = match decks_folder.as_deref().filter(|folder| folder.is_dir())
                        {
                            Some(folder) => native_file::open_in(
                                ui.ctx(),
                                "Import a deck",
                                &[DECK_LISTS],
                                folder,
                            ),
                            None => native_file::open(ui.ctx(), "Import a deck", &[DECK_LISTS]),
                        };
                        self.file = Some((FileAction::Import, pending));
                        ui.close();
                    }
                    if ui.button("Paste or type a list…").clicked() {
                        self.dialog = Some(Dialog::List(String::new()));
                        ui.close();
                    }
                });
            });
            theme::wrap_before_button(ui, "Export");
            ui.add_enabled_ui(idle, |ui| {
                crate::theme::menu_button(ui, "Export", |ui| {
                    for (label, format) in [
                        ("Copy for MTG Arena", ExportFormat::Arena),
                        ("Copy as MTGO text", ExportFormat::Mtgo),
                        ("Copy as XMage .dck", ExportFormat::Xmage),
                    ] {
                        if ui.button(label).clicked() {
                            let deck = self.deck_for_export(store);
                            ui.ctx().copy_text(deck_list::export(&deck, format));
                            self.notice
                                .set((format!("Copied the deck as {}.", format.label()), false));
                            self.problems.clear();
                            ui.close();
                        }
                    }
                    if ui.button("To clipboard…").clicked() {
                        let format = ExportFormat::Xmage;
                        let text = deck_list::export(&self.deck_for_export(store), format);
                        self.dialog = Some(Dialog::Export(format, text));
                        ui.close();
                    }
                    if ui.button("To a file…").clicked() {
                        let name = native_file::file_name(&self.deck.name, "dck");
                        let pending = match decks_folder.as_deref().filter(|folder| folder.is_dir())
                        {
                            Some(folder) => native_file::save_in(
                                ui.ctx(),
                                "Export the deck",
                                &EXPORTS,
                                &name,
                                folder,
                            ),
                            None => native_file::save(ui.ctx(), "Export the deck", &EXPORTS, &name),
                        };
                        self.file = Some((FileAction::Export, pending));
                        ui.close();
                    }
                });
            });
            if ui
                .button("Lands…")
                .on_hover_text(
                    "Add basic lands, or let the client suggest them by your deck's colours.",
                )
                .clicked()
            {
                match self.lands_dialog(store) {
                    Ok(dialog) => self.dialog = Some(Dialog::Lands(dialog)),
                    Err(error) => self.report(error),
                }
            }
            if ui
                .add_enabled(
                    self.deck.section(Zone::Main).total() > 0,
                    egui::Button::new("Test hand…"),
                )
                .on_hover_text("Deal a sample opening hand from the main deck.")
                .clicked()
            {
                self.dialog = Some(Dialog::TestHand(Box::new(TestHand::new(&self.deck))));
            }
            if ui
                .button("Generate…")
                .on_hover_text(
                    "A popular tournament deck to start from, or a random deck in the colours \
                     you choose, as the stock client makes one.",
                )
                .clicked()
            {
                self.dialog = Some(Dialog::Generate(Box::new(GenerateDialog::remembered(
                    store,
                ))));
            }
            theme::wrap_before_button(ui, "Delete deck");
            let saved = self.revision.is_some();
            let delete = ui
                .add_enabled(
                    saved,
                    egui::Button::new(RichText::new("Delete deck").color(theme::palette().danger)),
                )
                .on_hover_text(
                    "Deletes this deck's file from the decks folder, after asking, and returns \
                     to My decks.",
                )
                .on_disabled_hover_text("This deck isn't saved, so there is no file to delete.");
            if delete.clicked() {
                self.ask_delete(self.deck.id.clone());
            }
            if self.file.is_some() {
                ui.weak("Waiting for the file dialog…");
            }
            if self.dirty {
                ui.weak("Unsaved changes");
            }
        });
        if let Some(action) = action {
            self.switch(action, store, ui.ctx());
        }
    }

    /// Asks before deleting a saved deck, named as My decks shows it.
    fn ask_delete(&mut self, id: String) {
        let name = self
            .saved_decks
            .iter()
            .find(|saved| saved.id == id)
            .map_or_else(|| self.deck.name.clone(), |saved| saved.name.clone());
        // The dialog shows only what deleting itself reports.
        self.notice.clear();
        self.dialog = Some(Dialog::Delete { id, name });
    }

    /// The question before a deck is deleted, and the deleting: its file goes, the open deck
    /// with it gives way to a new one, and My decks shows.
    fn confirm_delete(&mut self, context: &egui::Context, store: &Store, id: String, name: String) {
        let open = id == self.deck.id;
        let modal = theme::modal(context, egui::Id::new("delete-deck-dialog"), |ui| {
            theme::dialog_heading(ui, format!("Delete \"{name}\"?"));
            ui.label(format!(
                "Its file, {id}, is removed from the decks folder. This can't be undone."
            ));
            if open && self.dirty {
                ui.label("Your unsaved changes to it are lost too.");
            }
            // Why it failed, in a strip that keeps its space so the buttons never move.
            if crate::notice::strip(ui, "delete-deck-notice", self.notice_shown(ui)).over {
                self.notice.clear();
            }
            ui.horizontal(|ui| {
                let delete = ui
                    .button(RichText::new("Delete deck").color(theme::palette().danger))
                    .clicked();
                (delete, ui.button("Cancel").clicked())
            })
            .inner
        });
        let (delete, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if !delete {
            self.dialog = Some(Dialog::Delete { id, name });
            return;
        }
        if let Err(error) = self.delete(store, context, &id, &name) {
            self.report(error);
            self.dialog = Some(Dialog::Delete { id, name });
        }
    }

    fn delete(
        &mut self,
        store: &Store,
        context: &egui::Context,
        id: &str,
        name: &str,
    ) -> Result<()> {
        let deleted = store.delete_deck(id);
        // Read again whatever happened: a file gone with its settings not forgotten (when they
        // couldn't be saved after it was removed) is gone all the same.
        self.saved_decks = store.decks()?;
        self.wall_tiles = None;
        // Gone means the file itself: a deck behind a link the store refuses isn't listed either.
        if deleted.is_err() && !store.deck_file_gone(id) {
            return deleted;
        }
        if id == self.deck.id {
            self.dirty = false;
            self.apply_switch(Switch::New, store, context)?;
        }
        self.saved_decks = store.decks()?;
        self.wall_tiles = None;
        self.wall = true;
        self.deleted = Some((id.to_owned(), name.to_owned()));
        self.notice.set(match deleted {
            Ok(()) => (format!("{name} deleted."), false),
            Err(error) => (
                format!("{name} deleted, but what was kept for it stays: {error:#}"),
                true,
            ),
        });
        Ok(())
    }

    /// The format badges, as the stock legality panel shows them: green when legal, yellow when
    /// only the size is off, red when not legal, grey before the catalogue has legality data.
    /// Hovering lists the problems; a click makes the format the deck's own, as in MTG Arena,
    /// and lists its problems here and on the cards.
    /// What the EDH power level and the brackets find in the deck, from the cards' facts.
    fn commander_findings(&self) -> (PowerLevel, BracketCards) {
        use crate::commander_power::{self, PowerCard};
        let empty = crate::card_sort::SortFacts::default();
        let facts = &self.grids.facts;
        let copies = |zone: Zone| -> Vec<PowerCard> {
            let mut cards = Vec::new();
            for entry in &self.deck.section(zone).entries {
                let card = facts
                    .get(&deck_grid::printing_key(&entry.set_code, &entry.number))
                    .unwrap_or(&empty);
                for _ in 0..entry.quantity {
                    cards.push(PowerCard {
                        name: &entry.name,
                        rules: &card.rules,
                        mana_cost: &card.mana_cost,
                        planeswalker: card.has_type("Planeswalker"),
                    });
                }
            }
            cards
        };
        let main = copies(Zone::Main);
        let side = copies(Zone::Sideboard);
        let power = commander_power::power_level(&main, &side);
        let all: Vec<PowerCard> = main.into_iter().chain(side).collect();
        let found = commander_power::bracket_cards(&all);
        (power, found)
    }

    /// Stock's EDH Power Level and Bracket 1 to 5 labels after the formats: each says what it
    /// found on hover, and a click selects those cards. The names to select, when clicked.
    fn commander_badges(&mut self, ui: &mut egui::Ui) -> Option<HashSet<String>> {
        let (power, found) = self.commander.as_deref()?;
        let palette = theme::palette();
        let badge = |ui: &mut egui::Ui, text: String, colour: egui::Color32| {
            ui.add(
                egui::Button::new(RichText::new(text).small().color(colour))
                    .fill(colour.gamma_multiply(0.14))
                    .stroke(egui::Stroke::new(1.0_f32, colour.gamma_multiply(0.6)))
                    .corner_radius(99),
            )
        };
        let mut select = None;
        let response = badge(
            ui,
            format!("EDH Power Level: {}", power.level),
            palette.warning,
        )
        .on_hover_ui(|ui| {
            ui.label(format!("EDH Power Level: {}", power.level));
            ui.strong(format!(
                "Found {} with power levels (click to select it)",
                crate::theme::counted(power.cards.len() as u64, "card", "cards")
            ));
            for line in power.info.iter().take(25) {
                ui.label(RichText::new(line).small());
            }
            if power.cards.len() > 25 {
                ui.label(
                    RichText::new(format!(
                        "and {} more",
                        crate::theme::counted(power.cards.len() as u64 - 25, "card", "cards")
                    ))
                    .small(),
                );
            }
        });
        if response.clicked() {
            select = Some(power.cards.iter().cloned().collect());
        }
        for level in 1..=5 {
            let bracket = found.bracket(level);
            let colour = if bracket.good {
                palette.accent
            } else {
                palette.danger
            };
            let response = badge(ui, format!("B{level}"), colour).on_hover_ui(|ui| {
                if bracket.good {
                    ui.strong(format!("Deck is GOOD for Bracket {level}"));
                } else {
                    ui.strong(format!("Deck is BAD for Bracket {level}"));
                    ui.label("(click here to select all bad cards)");
                }
                for ((group, count, limit), cards) in bracket.groups.iter().zip(&found.groups) {
                    let limit = limit.map_or("any".to_owned(), |limit| limit.to_string());
                    let over = limit != "any" && *count > limit.parse().unwrap_or(0);
                    let heading = RichText::new(format!("{group} ({count} of {limit})")).strong();
                    ui.add_space(4.0);
                    ui.label(if over {
                        heading.color(palette.danger)
                    } else {
                        heading
                    });
                    if cards.is_empty() {
                        ui.label(RichText::new("no cards").small());
                    }
                    for card in cards {
                        ui.label(RichText::new(card).small());
                    }
                }
            });
            if response.clicked() {
                select = Some(bracket.bad.iter().cloned().collect());
            }
        }
        select
    }

    fn legality(&mut self, ui: &mut egui::Ui, store: &Store) {
        let fingerprint = deck_fingerprint(&self.deck);
        if self.checked != Some(fingerprint) {
            self.checked = Some(fingerprint);
            let rules = legality::deck_rules(store, &self.deck);
            self.checks = FORMATS
                .iter()
                .map(|format| legality::check(&self.deck, format, rules.as_ref()))
                .collect();
            self.grids.read_facts(&self.deck, store);
            self.commander = Some(Box::new(self.commander_findings()));
        }
        let mut chosen = None;
        let mut select: Option<HashSet<String>> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.label(
                RichText::new("FORMATS")
                    .small()
                    .strong()
                    .color(theme::palette().muted),
            );
            for (format, check) in FORMATS.iter().zip(&self.checks) {
                let colour = match check.verdict {
                    Verdict::Legal => theme::palette().accent,
                    Verdict::Incomplete => theme::palette().warning,
                    Verdict::NotLegal => theme::palette().danger,
                    Verdict::Unknown => theme::palette().muted,
                };
                let selected = self.format.as_deref() == Some(format.name);
                let badge =
                    egui::Button::new(RichText::new(format.name).small().color(if selected {
                        theme::palette().background
                    } else {
                        colour
                    }))
                    .fill(if selected {
                        colour
                    } else {
                        colour.gamma_multiply(0.14)
                    })
                    .stroke(egui::Stroke::new(1.0_f32, colour.gamma_multiply(0.6)))
                    .corner_radius(99);
                let response = ui.add(badge).on_hover_ui(|ui| {
                    ui.strong(match check.verdict {
                        Verdict::Legal => format!("Legal in {}", format.name),
                        Verdict::Incomplete => format!("Incomplete for {}", format.name),
                        Verdict::NotLegal => format!("Not legal in {}", format.name),
                        Verdict::Unknown => format!("{}: unknown", format.name),
                    });
                    for detail in check.details().take(20) {
                        ui.label(detail);
                    }
                    let count = check.problems.len() + check.missing.len();
                    if count > 20 {
                        ui.weak(format!("and {} more", count - 20));
                    }
                    // Where the verdict comes from, when not the catalogue's legality data.
                    if format.local.is_some() {
                        ui.weak(
                            "Checked here by XMage's own rules (its sets, banned and points \
                             lists): the card catalogue has no data for this format.",
                        );
                    } else {
                        ui.weak(format!(
                            "XMage {} card pool. Newer cards use catalogue data.",
                            crate::client::VERSION
                        ));
                    }
                    ui.weak("Click to make it this deck's format.");
                });
                if response.clicked() {
                    chosen = Some(format.name);
                    // And, as stock's labels do, its problem cards are selected.
                    select = Some(
                        check
                            .problems
                            .iter()
                            .filter_map(|problem| problem.card.clone())
                            .collect(),
                    );
                }
            }
            if let Some(names) = self.commander_badges(ui) {
                select = Some(names);
            }
        });
        if let Some(names) = select {
            for role in [Role::Main, Role::Sideboard] {
                let grid = self.grids.grid(role);
                grid.deselect_all();
                grid.select_named(&names);
            }
        }
        // Whether the server will find every printing, as XMage Nexus checks before joining.
        if self
            .xmage
            .as_ref()
            .is_none_or(|(checked, _)| *checked != fingerprint)
        {
            self.xmage = Some((fingerprint, store.xmage_missing(&self.deck).ok().flatten()));
        }
        if let Some((_, missing)) = &self.xmage
            && xmage_line(ui, missing.as_deref())
            && let Some(missing) = missing.clone()
        {
            match fix_printings(&mut self.deck, &missing) {
                Ok(fixed) => {
                    self.dirty = true;
                    self.wall_tiles = None;
                    self.notice.set((
                        format!(
                            "Switched to {fixed} listed printing{}. Save the deck to keep your changes.",
                            if fixed == 1 { "" } else { "s" }
                        ),
                        false,
                    ));
                }
                Err(error) => self.report(error),
            }
        }
        if let Some(name) = chosen {
            self.format = (self.format.as_deref() != Some(name)).then(|| name.to_owned());
            // The deck wall shows the format and whether the deck is legal in it.
            self.wall_tiles = None;
            if let Err(error) = self.save_format(store) {
                self.report(error);
            }
        }
        // The chosen format's problems, as Arena warns of an invalid deck.
        if let Some(index) = self
            .format
            .as_ref()
            .and_then(|name| FORMATS.iter().position(|format| format.name == name))
            && let Some(check) = self.checks.get(index)
        {
            if !check.missing.is_empty() {
                ui.weak("Refresh the catalogue to check missing legality data.")
                    .on_hover_ui(|ui| {
                        for detail in check.missing.iter().take(20) {
                            ui.label(detail);
                        }
                    });
            }
            let colour = if check.verdict == Verdict::Incomplete {
                theme::palette().warning
            } else {
                theme::palette().danger
            };
            for problem in check
                .problems
                .iter()
                .filter(|problem| problem.card.is_none())
            {
                ui.label(RichText::new(format!("⚠ {}", problem.text)).color(colour));
            }
            let cards = check
                .problems
                .iter()
                .filter(|problem| problem.card.is_some())
                .count();
            if cards > 0 {
                ui.label(
                    RichText::new(format!(
                        "⚠ {cards} {} can't be played in {}; {} marked below.",
                        if cards == 1 { "card" } else { "cards" },
                        FORMATS[index].name,
                        if cards == 1 { "it's" } else { "they're" }
                    ))
                    .color(colour),
                );
            }
        }
    }

    /// Keeps the deck's chosen format in the settings table, by deck ID.
    fn save_format(&self, store: &Store) -> Result<()> {
        let mut formats: HashMap<String, String> = store.setting(DECK_FORMATS)?.unwrap_or_default();
        match &self.format {
            Some(name) => formats.insert(self.deck.id.clone(), name.clone()),
            None => formats.remove(&self.deck.id),
        };
        store.save_setting(DECK_FORMATS, &formats)
    }

    fn metadata(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let name = theme::together(ui, |ui| {
                ui.label("Deck name");
                ui.add(
                    crate::theme::singleline(ui, &mut self.deck.name)
                        .desired_width(215.0)
                        .char_limit(256),
                )
            });
            let author = theme::together(ui, |ui| {
                ui.label("Author");
                ui.add(
                    crate::theme::singleline(ui, &mut self.deck.author)
                        .hint_text("Optional")
                        .desired_width(130.0)
                        .char_limit(256),
                )
            });
            if name.changed() || author.changed() {
                self.dirty = true;
                self.notice.clear();
            }
        });
    }

    /// Adds one copy of a printing, as a double-click in the catalogue does.
    pub fn add_copy(&mut self, printing: &Printing, faces: &[Face], zone: Zone) -> Result<()> {
        self.deck.add(zone, printing, faces, 1)?;
        self.dirty = true;
        let place = match zone {
            Zone::Main => "the main deck",
            Zone::Sideboard => "the sideboard",
        };
        self.notice
            .set((format!("Added {} to {place}.", printing.name), false));
        Ok(())
    }

    /// Whether the deck's or sideboard's grid has cards chosen.
    pub fn has_grid_selection(&self, role: Role) -> bool {
        !self.grids.grid_ref(role).selected().is_empty()
    }

    /// Stock's "Remove selected cards from deck" (or sideboard) under the card selector.
    pub fn remove_grid_selection(&mut self, role: Role, store: &Store) {
        let taken = self.grids.grid(role).take_selected();
        if !taken.is_empty() {
            self.grid_actions(vec![(role, GridAction::Delete(taken))], store);
        }
    }

    fn add_printing(&mut self, ui: &mut egui::Ui, selection: Option<(&Printing, &[Face])>) {
        let Some((printing, faces)) = selection.filter(|(printing, _)| !printing.token) else {
            ui.weak("Select a card printing in the catalogue to add it to this deck.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let weak = ui.visuals().weak_text_color();
            theme::joined_label(
                ui,
                [
                    RichText::new(format!("{}  ", printing.name)).strong(),
                    RichText::new(format!(
                        "{} #{}",
                        printing.set_code.to_ascii_uppercase(),
                        printing.number
                    ))
                    .color(weak),
                ],
            );
            theme::together(ui, |ui| {
                ui.label("Copies");
                crate::stepper::number(ui, &mut self.copies, 1..=u16::MAX, |value| value);
            });
            for (label, zone) in [
                ("Add to main", Zone::Main),
                ("Add to sideboard", Zone::Sideboard),
            ] {
                if ui.button(label).clicked() {
                    match self.deck.add(zone, printing, faces, self.copies) {
                        Ok(()) => {
                            self.dirty = true;
                            self.notice.clear();
                        }
                        Err(error) => self.report(error),
                    }
                }
            }
        });
    }

    /// The deck's numbers for the statistics and the card view, worked out again only when the
    /// deck changes.
    fn numbers(&mut self, store: &Store) -> &Numbers {
        let fingerprint = deck_fingerprint(&self.deck);
        if self
            .numbers
            .as_ref()
            .is_none_or(|numbers| numbers.fingerprint != fingerprint)
        {
            let mut cards = Vec::new();
            let mut costs = HashMap::new();
            for entry in &self.deck.section(Zone::Sideboard).entries {
                let cost = store
                    .card_by_printing(&entry.set_code, &entry.number)
                    .ok()
                    .flatten()
                    .and_then(|(_, faces)| faces.first().map(|face| face.mana_cost.clone()))
                    .unwrap_or_default();
                costs.insert((entry.set_code.clone(), entry.number.clone()), cost);
            }
            for entry in &self.deck.section(Zone::Main).entries {
                let (_, faces) = store.deck_printing(&entry.set_code, &entry.number, &entry.name);
                // A split card's mana value adds its halves; other cards use the front face.
                let cost = if entry.name.contains(" // ") {
                    faces
                        .iter()
                        .map(|face| face.mana_cost.as_str())
                        .collect::<Vec<_>>()
                        .join(" // ")
                } else {
                    faces
                        .first()
                        .map(|face| face.mana_cost.clone())
                        .unwrap_or_default()
                };
                let type_line = faces
                    .first()
                    .map(|face| face.type_line.clone())
                    .unwrap_or_default();
                costs.insert((entry.set_code.clone(), entry.number.clone()), cost.clone());
                cards.push(StatCard {
                    cost,
                    type_line,
                    quantity: u32::from(entry.quantity),
                });
            }
            self.numbers = Some(Numbers {
                fingerprint,
                stats: deck_stats::stats(&cards),
                costs,
            });
        }
        self.numbers.as_ref().expect("numbers were just worked out")
    }

    /// The mana curve, with creatures and other spells apart as in MTG Arena, beside the card
    /// types, the coloured mana symbols and the average mana value.
    fn statistics(&mut self, ui: &mut egui::Ui, store: &Store) {
        if self.deck.section(Zone::Main).entries.is_empty() {
            return;
        }
        let stats = self.numbers(store).stats.clone();
        egui::CollapsingHeader::new("Mana curve and card types")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    curve_chart(ui, &stats);
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            // Each type keeps its count beside it: a label that doesn't fit
                            // moves whole to the next line rather than breaking there.
                            for (kind, count) in TYPES.iter().zip(stats.types) {
                                if count > 0 {
                                    ui.add(egui::Label::new(format!("{kind} {count}")).extend());
                                }
                            }
                            if stats.other_types > 0 {
                                ui.add(
                                    egui::Label::new(format!("Other {}", stats.other_types))
                                        .extend(),
                                );
                            }
                        });
                        let pips: Vec<String> = ['W', 'U', 'B', 'R', 'G']
                            .iter()
                            .zip(stats.pips)
                            .filter(|(_, count)| *count > 0)
                            .map(|(colour, count)| format!("{{{colour}}} {count}"))
                            .collect();
                        if !pips.is_empty() {
                            ui.horizontal(|ui| {
                                mana::label(ui, &pips.join("   "), |text| RichText::new(text));
                            })
                            .response
                            .on_hover_text("Coloured mana symbols in your spells' costs");
                        }
                        ui.label(
                            RichText::new(format!(
                                "{} · {} · average mana value {:.2}",
                                theme::counted(stats.spells as u64, "spell", "spells"),
                                theme::counted(stats.lands as u64, "land", "lands"),
                                stats.average
                            ))
                            .color(theme::palette().muted),
                        );
                    });
                });
            });
    }

    /// The main deck as card pictures in columns by mana value, lands last, as MTG Arena's deck
    /// builder shows it. Hover a card to see it whole; right-click it to add, remove or move a
    /// copy.
    /// The deck as the stock editor's two grids: the main deck's, then the sideboard's, each
    /// copy a picture in stacks, sorted, selected, dragged and arranged as there.
    fn card_view(&mut self, ui: &mut egui::Ui, store: &Store, images: &mut CardImages) {
        self.grids.sync(&self.deck, store);
        if self.grids.main.is_empty() {
            ui.weak("The main deck is empty; drag a card from the catalogue here to add it.");
        }
        let mut painter = EditorPainter { store, images };
        let actions = self.grids.show(ui, None, &mut painter);
        self.grid_actions(actions, store);
    }

    /// Does to the deck what the grids asked for.
    fn grid_actions(&mut self, actions: Vec<(Role, GridAction)>, store: &Store) {
        for (role, action) in actions {
            let zone = deck_grid::zone_of(role);
            let other = match self.grids.apply(&mut self.deck, role, action) {
                Ok(Outcome::Changed) => {
                    self.dirty = true;
                    self.notice.clear();
                    continue;
                }
                Ok(Outcome::Unchanged) => continue,
                Ok(Outcome::Other(other)) => other,
                Err(error) => {
                    self.report(error);
                    continue;
                }
            };
            match other {
                GridAction::AddPrinting { printing, at } => {
                    let added = store
                        .faces(&printing.id)
                        .and_then(|faces| self.add_copy(&printing, &faces, zone));
                    if let Err(error) = added {
                        self.report(error);
                        continue;
                    }
                    // Its notice ("Added …") stays; the copy goes where it was dropped.
                    let entry = self.deck.section(zone).entries.iter().find(|entry| {
                        entry.set_code.eq_ignore_ascii_case(&printing.set_code)
                            && entry.number == printing.number
                    });
                    if let Some(entry) = entry {
                        let card = GridCard::new(&entry.set_code, &entry.number, &entry.name);
                        self.grids.read_facts(&self.deck, store);
                        self.grids.grid(role).place(vec![card], at, false);
                    }
                }
                GridAction::Analyse => {
                    self.dialog = Some(Dialog::Analyse(Box::new(self.grids.analysis(role))));
                }
                GridAction::Bling => self.dialog = Some(Dialog::Bling(role)),
                GridAction::OldVersion => self.dialog = Some(Dialog::OldVersion(role)),
                GridAction::Cover(card) => {
                    let chosen = (card.set.clone(), card.number.clone(), card.name.clone());
                    match self.set_cover(store, chosen) {
                        Ok(()) => self
                            .notice
                            .set((format!("{} is now the deck box.", card.name), false)),
                        Err(error) => self.report(error),
                    }
                }
                GridAction::SortChosen => {
                    if let Err(error) = self.grids.remember_sort(role, store) {
                        self.report(error);
                    }
                    // The deck's layout lines carry the sort, so a saved deck has changes.
                    self.layout_changed();
                }
                GridAction::Rearranged => self.layout_changed(),
                _ => {}
            }
        }
        // The grids catch up with what was done to the deck.
        self.grids.sync(&self.deck, store);
    }

    /// A printing dragged from the catalogue: the editor outlines where it would go, the
    /// sideboard where it showed last frame or else the main deck, and adds a copy there when
    /// it is let go.
    fn accept_drop(&mut self, ui: &mut egui::Ui, store: &Store) {
        let zone = self.sideboard_zone.take();
        let Some(printing) = egui::DragAndDrop::payload::<Printing>(ui.ctx()) else {
            return;
        };
        let Some(pointer) = ui.ctx().pointer_latest_pos() else {
            return;
        };
        let panel = ui.clip_rect();
        if !panel.contains(pointer) {
            return;
        }
        let (target, rect) = match zone {
            Some(rect) if rect.contains(pointer) => (Zone::Sideboard, rect.intersect(panel)),
            _ => (Zone::Main, panel),
        };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("deck-drop"),
        ));
        let accent = theme::palette().accent;
        painter.rect_stroke(
            rect.shrink(2.0),
            8.0,
            egui::Stroke::new(2.0_f32, accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center_top() + egui::vec2(0.0, 14.0),
            egui::Align2::CENTER_TOP,
            match target {
                Zone::Main => "Drop to add a copy to the main deck",
                Zone::Sideboard => "Drop to add a copy to the sideboard",
            },
            egui::FontId::proportional(14.0),
            accent,
        );
        if ui.ctx().input(|input| input.pointer.primary_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            let added = store
                .faces(&printing.id)
                .and_then(|faces| self.add_copy(&printing, &faces, target));
            if let Err(error) = added {
                self.report(error);
            }
        }
    }

    fn section(&mut self, ui: &mut egui::Ui, zone: Zone, store: &Store, images: &mut CardImages) {
        let costs = self.numbers(store).costs.clone();
        ui.push_id(zone, |ui| {
            let section = self.deck.section(zone);
            let title = match zone {
                Zone::Main => "Main deck",
                Zone::Sideboard => "Sideboard",
            };
            // The chosen format's problems, by card, mark the cards as MTG Arena does.
            let check = self
                .format
                .as_ref()
                .and_then(|name| FORMATS.iter().position(|format| format.name == name))
                .and_then(|index| self.checks.get(index));
            let card_problem = |name: &str| {
                check.and_then(|check| {
                    check
                        .problems
                        .iter()
                        .find(|problem| problem.card.as_deref() == Some(name))
                        .map(|problem| problem.text.clone())
                })
            };
            let size_problem = check.is_some_and(|check| {
                zone == Zone::Main
                    && check
                        .problems
                        .iter()
                        .any(|problem| problem.card.is_none() && problem.text.contains("deck"))
            });
            ui.horizontal(|ui| {
                ui.heading(title);
                let count = RichText::new(theme::counted(section.total(), "card", "cards"));
                if size_problem {
                    ui.label(count.color(theme::palette().danger));
                } else {
                    ui.weak(count);
                }
            });
            if section.entries.is_empty() {
                ui.weak("Empty");
                return;
            }
            let mut edit = None;
            let mut moved = None;
            // The entries in the chosen order; edits still address each entry by its place.
            let mut order: Vec<usize> = (0..section.entries.len()).collect();
            let cost = |index: usize| {
                let entry = &section.entries[index];
                costs
                    .get(&(entry.set_code.clone(), entry.number.clone()))
                    .cloned()
                    .unwrap_or_default()
            };
            match self.list_sort {
                ListSort::Added => {}
                ListSort::ManaValue => order.sort_by_key(|index| {
                    let cost = cost(*index);
                    // Lands, without a cost, go last as in MTG Arena.
                    (
                        cost.is_empty(),
                        deck_stats::mana_value(&cost),
                        section.entries[*index].name.to_lowercase(),
                    )
                }),
                ListSort::Name => {
                    order.sort_by_key(|index| section.entries[*index].name.to_lowercase())
                }
                ListSort::Colour => order.sort_by_key(|index| {
                    let cost = cost(*index);
                    let colours: String = lands::COLOURS
                        .iter()
                        .filter(|colour| {
                            cost.contains(&format!("{{{colour}}}"))
                                || cost.contains(&format!("{colour}/"))
                                || cost.contains(&format!("/{colour}"))
                        })
                        .collect();
                    (
                        colours.is_empty(),
                        colours.len(),
                        colours,
                        deck_stats::mana_value(&cost),
                        section.entries[*index].name.to_lowercase(),
                    )
                }),
            }
            for index in order {
                let entry = &section.entries[index];
                ui.push_id(index, |ui| {
                    ui.add_space(5.0);
                    let problem = card_problem(&entry.name);
                    // A small picture of the card beside its lines, as decks show their cards.
                    ui.horizontal_top(|ui| {
                        const THUMB: f32 = 46.0;
                        let (thumb, response) = ui.allocate_exact_size(
                            egui::vec2(THUMB, THUMB * crate::board::CARD_ASPECT),
                            egui::Sense::click(),
                        );
                        crate::board::printing_picture(
                            ui,
                            thumb,
                            &entry.name,
                            (&entry.set_code, &entry.number, false),
                            images,
                        );
                        // As in the card view: hover shows the card, a click opens its menu.
                        let response =
                            response.card_popup(|ui| entry_preview(ui, entry, store, images));
                        card_menu(&response, |ui| {
                            ui.label(RichText::new(&entry.name).strong());
                            if ui.button("Add a copy").clicked() {
                                edit = Some((index, entry.quantity.saturating_add(1)));
                                ui.close();
                            }
                            if ui.button("Remove a copy").clicked() {
                                edit = Some((index, entry.quantity - 1));
                                ui.close();
                            }
                            let other = match zone {
                                Zone::Main => "Move a copy to the sideboard",
                                Zone::Sideboard => "Move a copy to the main deck",
                            };
                            if ui.button(other).clicked() {
                                moved = Some(index);
                                ui.close();
                            }
                            if ui.button("Remove every copy").clicked() {
                                edit = Some((index, 0));
                                ui.close();
                            }
                        });
                        ui.vertical(|ui| {
                            let name = RichText::new(&entry.name).strong();
                            // The name with its cost at the right, as MTG Arena's deck list
                            // shows them: the cost placed first, the name cut to the room left.
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some(cost) = costs
                                            .get(&(entry.set_code.clone(), entry.number.clone()))
                                            .filter(|cost| !cost.is_empty())
                                        {
                                            mana::label(ui, cost, |text| RichText::new(text));
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                // Hover shows the printing's picture beside its
                                                // text, as MTG Arena's deck list does.
                                                ui.add(
                                                    egui::Label::new(if problem.is_some() {
                                                        name.color(theme::palette().danger)
                                                    } else {
                                                        name
                                                    })
                                                    .truncate(),
                                                )
                                                .card_popup(|ui| {
                                                    entry_preview(ui, entry, store, images);
                                                });
                                            },
                                        );
                                    },
                                );
                            });
                            if let Some(problem) = &problem {
                                ui.label(
                                    RichText::new(problem)
                                        .small()
                                        .color(theme::palette().danger),
                                );
                            }
                            ui.horizontal(|ui| {
                                images.icons.show(
                                    ui,
                                    store,
                                    &entry.set_code,
                                    Some(&entry.number),
                                    16.0,
                                );
                                ui.weak(format!("{} #{}", entry.set_code, entry.number));
                                let mut quantity = entry.quantity;
                                if crate::stepper::number(
                                    ui,
                                    &mut quantity,
                                    1..=u16::MAX,
                                    |value| value,
                                )
                                .changed()
                                {
                                    edit = Some((index, quantity));
                                }
                                if ui.small_button("Remove").clicked() {
                                    edit = Some((index, 0));
                                }
                            });
                            if self.missing_printings.contains(&printing_key(entry)) {
                                ui.weak("Printing unavailable in catalogue");
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.separator();
                });
            }
            if let Some((index, quantity)) = edit {
                self.deck.section_mut(zone).set_quantity(index, quantity);
                self.dirty = true;
                self.notice.clear();
            }
            if let Some(index) = moved {
                match self.deck.move_copy(zone, index) {
                    Ok(()) => {
                        self.dirty = true;
                        self.notice.clear();
                    }
                    Err(error) => self.report(error),
                }
            }
        });
    }

    pub fn show_dialog(&mut self, context: &egui::Context, store: &Store, images: &mut CardImages) {
        if let Some((action, pending)) = &self.file {
            match pending.answer() {
                Answer::Waiting => {}
                Answer::Cancelled => self.file = None,
                Answer::Chosen(path) => {
                    let action = *action;
                    self.file = None;
                    if let Err(error) = self.finish_file(action, path, context, store) {
                        self.report(error);
                    }
                }
            }
        }
        if let Some(asked) = self.paste_requested {
            let pasted = context.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Paste(text) => Some(text.clone()),
                    _ => None,
                })
            });
            if let Some(text) = pasted {
                self.paste_requested = None;
                if let Err(error) = self.import_text(&text, IMPORTED, false, store, context) {
                    self.report(error);
                }
            } else if context.input(|input| input.time) - asked > 1.5 {
                // Nothing came: the clipboard holds no text.
                self.paste_requested = None;
                self.report(anyhow::anyhow!(
                    "the clipboard holds no deck list; copy one, then choose Import again"
                ));
            } else {
                context.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match dialog {
            Dialog::Unsaved(action) => self.confirm_switch(context, store, action),
            Dialog::List(text) => self.list_dialog(context, store, text),
            Dialog::Lands(lands) => self.show_lands(context, store, lands),
            Dialog::Generate(dialog) => self.show_generate(context, store, *dialog),
            Dialog::TestHand(hand) => self.show_test_hand(context, images, *hand),
            Dialog::Delete { id, name } => self.confirm_delete(context, store, id, name),
            Dialog::Analyse(analysis) => {
                let modal = theme::modal(context, egui::Id::new("mana-analyser"), |ui| {
                    theme::dialog_heading(ui, "Mana Analyser");
                    crate::mana_analyser::show(ui, &analysis);
                    ui.button("Close").clicked()
                });
                if !modal.inner && !modal.should_close() {
                    self.dialog = Some(Dialog::Analyse(analysis));
                }
            }
            Dialog::Bling(role) => self.confirm_grid_tool(context, store, role, true),
            Dialog::OldVersion(role) => self.confirm_grid_tool(context, store, role, false),
            Dialog::Export(format, text) => self.export_dialog(context, store, format, text),
            Dialog::Message(text) => {
                // Stock's plain message box, titled as Java's is: "Message".
                let modal = theme::modal(context, egui::Id::new("grid-tool-message"), |ui| {
                    theme::dialog_heading(ui, "Message");
                    ui.label(&text);
                    ui.button("OK").clicked()
                });
                if !modal.inner && !modal.should_close() {
                    self.dialog = Some(Dialog::Message(text));
                }
            }
        }
    }

    /// Stock's "Export to clipboard": choose a format, see the deck in it, and copy it.
    fn export_dialog(
        &mut self,
        context: &egui::Context,
        store: &Store,
        mut format: ExportFormat,
        mut text: String,
    ) {
        let before = format;
        let modal = theme::modal(context, egui::Id::new("deck-export-clipboard"), |ui| {
            ui.set_width(theme::dialog_width(ui, 520.0));
            theme::dialog_heading(ui, "Export to clipboard");
            ui.horizontal(|ui| {
                ui.label("Choose deck format:");
                crate::combo_box::ComboBox::from_id_salt("deck-export-format")
                    .selected_text(format.label())
                    .show_ui(ui, |ui| {
                        for choice in ExportFormat::ALL {
                            ui.selectable_value(&mut format, choice, choice.label());
                        }
                    });
            });
            theme::dialog_scroll_area(ui, "deck-export-text")
                .max_height(340.0)
                .show_scroll(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .code_editor()
                            .desired_rows(14)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.horizontal(|ui| {
                let copy_close = ui
                    .add(theme::primary("Copy"))
                    .on_hover_text("Copy the text to the clipboard and close.")
                    .clicked();
                let copy = ui
                    .button("Copy only")
                    .on_hover_text("Copy current text to clipboard")
                    .clicked();
                if copy_close || copy {
                    ui.ctx().copy_text(text.clone());
                }
                (copy_close, ui.button("Close").clicked())
            })
            .inner
        });
        let (done, close) = modal.inner;
        if done {
            self.notice
                .set((format!("Copied the deck as {}.", format.label()), false));
            self.problems.clear();
            return;
        }
        if close || modal.should_close() {
            return;
        }
        if format != before {
            text = deck_list::export(&self.deck_for_export(store), format);
        }
        self.dialog = Some(Dialog::Export(format, text));
    }

    /// Stock's question before Bling or Old versions, then the tool and its message.
    fn confirm_grid_tool(
        &mut self,
        context: &egui::Context,
        store: &Store,
        role: Role,
        bling: bool,
    ) {
        let question = if bling {
            "Are you sure you want to bling your deck?  This process will add cards!"
        } else {
            "Are you sure you want to switch your card versions to the oldest ones?"
        };
        let modal = theme::modal(context, egui::Id::new("grid-tool-question"), |ui| {
            theme::dialog_heading(ui, "WARNING");
            ui.label(question);
            ui.horizontal(|ui| (ui.button("Yes").clicked(), ui.button("No").clicked()))
                .inner
        });
        let (yes, no) = modal.inner;
        if no || modal.should_close() {
            return;
        }
        if !yes {
            self.dialog = Some(if bling {
                Dialog::Bling(role)
            } else {
                Dialog::OldVersion(role)
            });
            return;
        }
        let done = if bling {
            self.bling(store, role)
        } else {
            self.old_versions(store, role)
        };
        match done {
            Ok(Some(message)) => self.dialog = Some(Dialog::Message(message)),
            Ok(None) => {}
            Err(error) => self.report(error),
        }
    }

    /// Stock's Bling: a promo printing from stock's list of promo sets is added beside each
    /// card that isn't a basic land or already such a promo, when the card has one.
    fn bling(&mut self, store: &Store, role: Role) -> Result<Option<String>> {
        let zone = deck_grid::zone_of(role);
        let cards: Vec<GridCard> = self.grids.grid_ref(role).cards().cloned().collect();
        let mut random = deck_generator::Random::from_clock();
        let mut added = 0;
        // Cards added before a failure stay added, shown and marked unsaved.
        let done = (|| -> Result<()> {
            for card in cards {
                let basic = self
                    .grids
                    .facts
                    .get(&card.key())
                    .is_some_and(|facts| facts.is_basic());
                if basic
                    || BLING_SETS
                        .iter()
                        .any(|set| set.eq_ignore_ascii_case(&card.set))
                {
                    continue;
                }
                let promos: Vec<Printing> = store
                    .printings_oldest_first(&card.name)?
                    .into_iter()
                    .filter(|printing| {
                        BLING_SETS
                            .iter()
                            .any(|set| set.eq_ignore_ascii_case(&printing.set_code))
                    })
                    .collect();
                if promos.is_empty() {
                    continue;
                }
                let printing = &promos[random.below(promos.len())];
                let faces = store.faces(&printing.id)?;
                self.deck.add(zone, printing, &faces, 1)?;
                added += 1;
            }
            Ok(())
        })();
        if added > 0 {
            self.dirty = true;
            self.grids.sync(&self.deck, store);
        }
        done?;
        if added == 0 {
            return Ok(None);
        }
        Ok(Some(format!(
            "Added {}.  You can select {} and the originals by choosing 'Multiples'",
            crate::theme::counted(added as u64, "card", "cards"),
            crate::theme::noun(added as u64, "it", "them")
        )))
    }

    /// Stock's Old versions: each copy becomes the card's oldest printing outside the promo
    /// sets, lowest number first, in the same place.
    fn old_versions(&mut self, store: &Store, role: Role) -> Result<Option<String>> {
        let zone = deck_grid::zone_of(role);
        self.grids.grid(role).deselect_all();
        let cards: Vec<GridCard> = self.grids.grid_ref(role).cards().cloned().collect();
        let mut replaced = 0;
        // Cards replaced before a failure stay replaced, shown and marked unsaved.
        let done = (|| -> Result<()> {
            for card in cards {
                let Some(oldest) = store.printings_oldest_first(&card.name)?.into_iter().next()
                else {
                    continue;
                };
                if oldest.set_code.eq_ignore_ascii_case(&card.set) && oldest.number == card.number {
                    continue;
                }
                let faces = store.faces(&oldest.id)?;
                self.deck.add(zone, &oldest, &faces, 1)?;
                deck_grid::change_copies(&mut self.deck, zone, &card, -1);
                let Some(entry) = self.deck.section(zone).entries.iter().find(|entry| {
                    entry.set_code.eq_ignore_ascii_case(&oldest.set_code)
                        && entry.number == oldest.number
                }) else {
                    continue;
                };
                let swapped = GridCard::new(&entry.set_code, &entry.number, &entry.name);
                self.grids.grid(role).replace(card.id, swapped);
                replaced += 1;
            }
            Ok(())
        })();
        if replaced > 0 {
            self.dirty = true;
        }
        self.grids.sync(&self.deck, store);
        done?;
        Ok(Some(format!("Replaced cards: {replaced}")))
    }

    /// The sample hand as card pictures, with a new hand, a card drawn, or a mulligan.
    fn show_test_hand(
        &mut self,
        context: &egui::Context,
        images: &mut CardImages,
        mut hand: TestHand,
    ) {
        const WIDTH: f32 = 140.0;
        let mut close = false;
        let shown = crate::theme::modal(context, egui::Id::new("deck-test-hand"), |ui| {
            // Seven cards to a row where the window has room for them, else narrower; with room
            // for the scroll bar a long hand shows.
            let room = ui.ctx().content_rect().width() - 80.0;
            let bar = ui.spacing().scroll.allocated_width();
            ui.set_width(((WIDTH + 8.0) * 7.0 + bar).min(room));
            crate::theme::dialog_heading(ui, "Test hand");
            let status = if hand.to_bottom > 0 {
                format!(
                    "Mulligan {}: click {} card{} to put on the bottom.",
                    hand.mulligans,
                    hand.to_bottom,
                    if hand.to_bottom == 1 { "" } else { "s" }
                )
            } else {
                format!(
                    "{} in hand, {} left in the library{}.",
                    hand.hand.len(),
                    hand.library.len(),
                    if hand.mulligans > 0 {
                        format!(
                            ", after {} mulligan{}",
                            hand.mulligans,
                            if hand.mulligans == 1 { "" } else { "s" }
                        )
                    } else {
                        String::new()
                    }
                )
            };
            ui.weak(status);
            ui.add_space(6.0);
            let mut bottom = None;
            let count = hand.hand.len();
            // The cards scroll in what the window leaves; the buttons stay in sight under them.
            let rows = (ui.ctx().content_rect().height() - TEST_HAND_FRAME).max(160.0);
            crate::theme::dialog_scroll_area(ui, "test-hand-cards")
                .max_height(rows)
                .auto_shrink([false, true])
                .show_scroll(ui, |ui| {
                    theme::tile_grid(
                        ui,
                        WIDTH,
                        8.0,
                        theme::LEAST_ACROSS,
                        count,
                        |ui, index, width| {
                            let entry = &hand.hand[index];
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(width, width * crate::board::CARD_ASPECT),
                                if hand.to_bottom > 0 {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                },
                            );
                            crate::board::printing_picture(
                                ui,
                                rect,
                                &entry.name,
                                (&entry.set_code, &entry.number, false),
                                images,
                            );
                            if hand.to_bottom > 0 && response.hovered() {
                                ui.painter().rect_stroke(
                                    rect,
                                    width * 0.05,
                                    egui::Stroke::new(2.0_f32, theme::palette().accent),
                                    // Inside the picture, where no scrolling edge cuts it off.
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if response.on_hover_text(&entry.name).clicked() {
                                bottom = Some(index);
                            }
                        },
                    );
                });
            if let Some(index) = bottom {
                let card = hand.hand.remove(index);
                hand.library.push(card);
                hand.to_bottom -= 1;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("New hand").clicked() {
                    hand.deal(&self.deck, 0);
                }
                if ui
                    .add_enabled(hand.to_bottom == 0 && !hand.library.is_empty(), egui::Button::new("Draw a card"))
                    .clicked()
                {
                    hand.draw();
                }
                if ui
                    .add_enabled(hand.mulligans < 6, egui::Button::new("Mulligan"))
                    .on_hover_text("The London mulligan: seven new cards, then one per mulligan on the bottom.")
                    .clicked()
                {
                    let mulligans = hand.mulligans + 1;
                    hand.deal(&self.deck, mulligans);
                }
                close = ui.button("Close").clicked();
            });
        });
        if !close && !shown.should_close() {
            self.dialog = Some(Dialog::TestHand(Box::new(hand)));
        }
    }

    /// The stock deck generator: colours, size, format, the stock options and curve, and the
    /// share of creatures, other spells and lands. The deck opens as a new, unsaved deck.
    fn show_generate(
        &mut self,
        context: &egui::Context,
        store: &Store,
        mut dialog: GenerateDialog,
    ) {
        let mut generate = false;
        let mut use_popular = false;
        let modal = crate::theme::modal(context, egui::Id::new("deck-generator"), |ui| {
            ui.set_width(crate::theme::dialog_width(
                ui,
                if dialog.popular { 760.0 } else { 460.0 },
            ));
            crate::theme::dialog_heading(ui, "Generate a deck");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut dialog.popular, true, "Popular decks")
                    .on_hover_text(
                        "Whole decks that win tournaments today, to try and learn from.",
                    );
                ui.selectable_value(&mut dialog.popular, false, "Random deck")
                    .on_hover_text(
                        "Random cards in your colours, as the stock client's generator picks them.",
                    );
            });
            ui.add_space(6.0);
            if dialog.popular {
                if let Some(error) = &dialog.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let (used, cancel) =
                    popular_picker(ui, &mut dialog.chosen, &mut dialog.format_filter);
                use_popular = used;
                return cancel;
            }
            ui.weak("Random cards in your colours, as the stock client's generator picks them.");
            ui.add_space(6.0);
            let options = &mut dialog.options;
            egui::Grid::new("generator-grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Colours");
                    ui.horizontal_wrapped(|ui| {
                        for colour in lands::COLOURS {
                            let on = options.colours.contains(&colour);
                            let response = ui.add(
                                egui::Button::new("")
                                    .selected(on)
                                    .min_size(egui::vec2(30.0, 28.0)),
                            );
                            mana::paint(
                                ui.painter(),
                                response.rect.center(),
                                20.0,
                                &colour.to_string(),
                            );
                            if response.clicked() {
                                if on {
                                    options.colours.retain(|chosen| *chosen != colour);
                                } else {
                                    options.colours.push(colour);
                                }
                            }
                        }
                        // Stock's X: more colours, chosen at random from the others.
                        let most = 5 - options.colours.len().min(5) as u32;
                        options.random_colours = options.random_colours.min(most);
                        theme::together(ui, |ui| {
                            ui.label("+ random").on_hover_text(
                                "X = random color: this many more colours, chosen at random \
                                 from those not chosen.",
                            );
                            crate::stepper::number(
                                ui,
                                &mut options.random_colours,
                                0..=most,
                                |value| value,
                            );
                        });
                    });
                    ui.end_row();
                    ui.label("Deck size");
                    ui.horizontal(|ui| {
                        for size in [40, 60, 100] {
                            ui.selectable_value(&mut options.size, size, size.to_string());
                        }
                    });
                    ui.end_row();
                    ui.label("Format/set");
                    let label = dialog
                        .set_pick
                        .map_or(crate::set_groups::ALL_SETS, |index| {
                            dialog.set_entries[index].label.as_str()
                        });
                    crate::combo_box::ComboBox::from_id_salt("generator-sets")
                        .selected_text(label)
                        .height(320.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut dialog.set_pick,
                                None,
                                crate::set_groups::ALL_SETS,
                            );
                            for (index, entry) in dialog.set_entries.iter().enumerate() {
                                ui.selectable_value(
                                    &mut dialog.set_pick,
                                    Some(index),
                                    &entry.label,
                                );
                            }
                        })
                        .response
                        .on_hover_text(
                            "Choose format/set for your deck: its cards come from these sets.",
                        );
                    ui.end_row();
                    ui.label("Legal in");
                    crate::combo_box::ComboBox::from_id_salt("generator-format")
                        .selected_text(
                            dialog
                                .format
                                .map_or("Any format", |index| FORMATS[index].name),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.format, None, "Any format");
                            // The formats the catalogue's legality data covers.
                            for (index, format) in FORMATS
                                .iter()
                                .enumerate()
                                .filter(|(_, format)| format.searchable())
                            {
                                ui.selectable_value(&mut dialog.format, Some(index), format.name);
                            }
                        });
                    ui.end_row();
                });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut options.singleton, "Singleton")
                    .on_hover_text("Only one copy of each card other than basic lands.");
                ui.checkbox(&mut options.artifacts, "Artifacts")
                    .on_hover_text("Use artifacts and artifact creatures.");
                ui.checkbox(&mut options.non_basic_lands, "Non-basic lands")
                    .on_hover_text("Use lands of your colours besides basics.");
                ui.checkbox(&mut options.colourless, "Colourless cards")
                    .on_hover_text("Allow cards with no colour.");
                ui.checkbox(&mut options.commander, "Commander")
                    .on_hover_text(
                        "Add legendary creature as commander: one of all the colours chosen, in \
                         the sideboard. The deck is then singleton.",
                    );
                ui.checkbox(&mut options.advanced, "Customize distribution")
                    .on_hover_text("Customize cards distribution due mana values and types");
            });
            // Stock's advanced panel: the curve and the three linked shares, or stock's.
            ui.add_enabled_ui(options.advanced, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Mana curve");
                    for curve in deck_generator::Curve::ALL {
                        ui.selectable_value(&mut options.curve, curve, curve.label());
                    }
                });
                let mut shares = [options.creatures, options.others, options.lands];
                for (index, label) in ["Creatures", "Non-creatures", "Lands"]
                    .into_iter()
                    .enumerate()
                {
                    let before = shares[index];
                    ui.horizontal(|ui| {
                        ui.add_sized([100.0, 18.0], egui::Label::new(label));
                        let slider = ui
                            .add(egui::Slider::new(&mut shares[index], 0..=100).suffix("%"))
                            .on_hover_text(format!(
                                "Percentage of {} in the generated deck.",
                                label.to_lowercase()
                            ));
                        if slider.changed() {
                            deck_generator::link_shares(
                                &mut shares,
                                index,
                                before,
                                &mut dialog.share_turn,
                            );
                        }
                    });
                }
                [options.creatures, options.others, options.lands] = shares;
                if ui
                    .button("Reset")
                    .on_hover_text("Reset custom cards distribution to default values")
                    .clicked()
                {
                    let defaults = deck_generator::Options::default();
                    options.curve = defaults.curve;
                    options.creatures = defaults.creatures;
                    options.others = defaults.others;
                    options.lands = defaults.lands;
                }
            });
            if let Some(error) = &dialog.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                generate = ui
                    .add_enabled(
                        !options.colours.is_empty() || options.random_colours > 0,
                        theme::primary("Generate"),
                    )
                    .clicked();
                ui.button("Cancel").clicked()
            })
            .inner
        });
        if modal.inner || modal.should_close() {
            return;
        }
        if generate {
            if let Err(error) = dialog.remember(store) {
                self.report(error);
            }
            match self.generated_deck(store, &dialog) {
                Ok(deck) => {
                    self.open_generated(deck, store, context);
                    return;
                }
                Err(error) => dialog.error = Some(format!("{error:#}")),
            }
        }
        if use_popular {
            match self.open_popular(store, context, dialog.chosen) {
                Ok(()) => return,
                Err(error) => dialog.error = Some(format!("{error:#}")),
            }
        }
        self.dialog = Some(Dialog::Generate(Box::new(dialog)));
    }

    /// Opens a popular deck as a new deck, its printings from the catalogue and its format
    /// chosen, as an import does.
    fn open_popular(&mut self, store: &Store, context: &egui::Context, index: usize) -> Result<()> {
        let popular = popular_decks::all()
            .decks
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("no such popular deck"))?;
        let resolved = deck_list::resolve(
            deck_list::parse(&popular.text(), Format::Text),
            &popular.name,
            store,
        )?;
        let mut deck = resolved.deck;
        deck.name = self.unused_name(&popular.name);
        let _ = self.fill_blank(&mut deck, true);
        let mut message = format!(
            "{}: {}, {} Save it to keep it.",
            deck.name,
            popular.format,
            popular.origin(),
        );
        if !resolved.problems.is_empty() {
            message.push_str(&format!(" Not found: {}", resolved.problems.join("; ")));
        }
        let notice = (message, !resolved.problems.is_empty());
        // The deck's format, as Arena keeps one per deck, when the editor checks it: kept under
        // the new deck before it opens, so the deck open now keeps its own while the switch
        // waits on its unsaved changes.
        if FORMATS.iter().any(|format| format.name == popular.format) {
            let mut formats: HashMap<String, String> =
                store.setting(DECK_FORMATS)?.unwrap_or_default();
            formats.insert(deck.id.clone(), popular.format.clone());
            store.save_setting(DECK_FORMATS, &formats)?;
        }
        self.switch(
            Switch::Imported(deck, notice, resolved.problems),
            store,
            context,
        );
        Ok(())
    }

    /// Opens a generated deck, filling a blank deck you named under that name: a generated
    /// deck's name only describes it.
    fn open_generated(&mut self, mut deck: Deck, store: &Store, context: &egui::Context) {
        let _ = self.fill_blank(&mut deck, false);
        let notice = (
            format!(
                "Generated a {}-card deck; save it to keep it.",
                deck.section(Zone::Main).total()
            ),
            false,
        );
        self.switch(Switch::Imported(deck, notice, Vec::new()), store, context);
    }

    fn generated_deck(&self, store: &Store, dialog: &GenerateDialog) -> Result<Deck> {
        // "Any format" draws from the chosen sets alone, as stock's generator does, so a
        // joke set's cards (legal nowhere) can make a deck too.
        let legality = dialog.format.map(|index| FORMATS[index].legality);
        let mut random = deck_generator::Random::from_clock();
        let options = dialog.options.resolved(&mut random);
        let colours: String = lands::COLOURS
            .iter()
            .filter(|colour| options.colours.contains(colour))
            .collect();
        let sets = dialog
            .set_pick
            .map(|index| dialog.set_entries[index].codes.clone())
            .unwrap_or_default();
        generate_deck(
            store,
            &options,
            (legality, &sets),
            self.unused_name(&format!("Generated deck {colours}")),
            &mut random,
        )
    }

    fn lands_dialog(&self, store: &Store) -> Result<LandDialog> {
        LandDialog::new(store, &self.deck, true, 60)
    }

    /// The deck's main cards for the land suggestion, one per copy.
    fn land_cards(&self, store: &Store) -> Result<Vec<LandCard>> {
        land_cards(&self.deck, store)
    }

    fn show_lands(&mut self, context: &egui::Context, store: &Store, mut lands: LandDialog) {
        let main = self.deck.section(Zone::Main).total();
        match lands.show(context, "deck-lands-dialog", main) {
            Asked::Close => return,
            Asked::Suggest => match self.land_cards(store) {
                Ok(cards) => lands.counts = lands::suggest(lands.deck_size, &cards),
                Err(error) => self.report(error),
            },
            Asked::Add => match self.add_lands(&lands, store) {
                Ok(()) => return,
                Err(error) => self.report(error),
            },
            Asked::Nothing => {}
        }
        self.dialog = Some(Dialog::Lands(lands));
    }

    fn add_lands(&mut self, lands: &LandDialog, store: &Store) -> Result<()> {
        let mut random = deck_generator::Random::from_clock();
        let (chosen, messages) = lands.pick(store, &mut random)?;
        for (printing, faces) in &chosen {
            self.deck.add(Zone::Main, printing, faces, 1)?;
        }
        self.missing_printings = missing_printings(store, &self.deck)?;
        self.dirty = true;
        self.notice.set((
            format!(
                "Added {}.",
                crate::theme::counted(chosen.len() as u64, "basic land", "basic lands")
            ),
            false,
        ));
        self.problems.clear();
        if !messages.is_empty() {
            self.dialog = Some(Dialog::Message(messages.join("\n\n")));
        }
        Ok(())
    }

    /// A deck list to paste or type, as the stock clipboard import offers: the clipboard fills it
    /// when it opens, and the list becomes a new deck or joins this one.
    fn list_dialog(&mut self, context: &egui::Context, store: &Store, mut text: String) {
        let id = egui::Id::new("deck-list-text");
        let opening = context.memory(|memory| memory.data.get_temp::<bool>(id).is_none());
        let modal = crate::theme::modal(context, egui::Id::new("deck-list-dialog"), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 560.0));
            crate::theme::dialog_heading(ui, "Import a deck list");
            ui.label(
                RichText::new(
                    "Paste a list from MTG Arena, MTGO, Moxfield, Archidekt or a deck file. Cards \
                     after an empty line or a Sideboard heading go to the sideboard.",
                )
                .color(ui.visuals().weak_text_color()),
            );
            ui.add_space(4.0);
            let field = crate::theme::dialog_scroll_area(ui, "deck-list-text")
                .max_height(320.0)
                .show_scroll(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .id(id)
                            .code_editor()
                            .desired_rows(14)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                "Deck\n4 Lightning Bolt (M10) 146\n20 Mountain\n\nSideboard\n2 Smash to Smithereens\n\nor\n\n4 Lightning Bolt\n20 Mountain\n\n2 Smash to Smithereens",
                            ),
                    )
                })
                .inner;
            if opening {
                // The clipboard fills the box, as in the stock dialog.
                field.request_focus();
                if text.is_empty() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
            }
            // Stock's Paste: the clipboard's text in place of the box's.
            if ui
                .button("Paste")
                .on_hover_text("Paste text from clipboard")
                .clicked()
            {
                text.clear();
                field.request_focus();
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            if !text.trim().is_empty() {
                ui.weak(format!("Read as {}.", Format::guess(&text).label()));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = !text.trim().is_empty();
                (
                    ui.add_enabled(ready, crate::theme::primary("Import as a new deck"))
                        .clicked(),
                    ui.add_enabled(ready, egui::Button::new("Add to this deck"))
                        .clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        context.memory_mut(|memory| memory.data.insert_temp(id, true));
        let (new, append, cancel) = modal.inner;
        if cancel || modal.should_close() {
            context.memory_mut(|memory| memory.data.remove::<bool>(id));
            return;
        }
        if new || append {
            context.memory_mut(|memory| memory.data.remove::<bool>(id));
            if let Err(error) = self.import_text(&text, IMPORTED, append, store, context) {
                self.report(error);
                self.dialog = Some(Dialog::List(text));
            }
            return;
        }
        self.dialog = Some(Dialog::List(text));
    }

    /// Reads a deck list file in any format the editor knows, by its extension.
    fn import_file(
        &mut self,
        path: &std::path::Path,
        append: bool,
        store: &Store,
        context: &egui::Context,
    ) -> Result<()> {
        let format = Format::of_path(path).ok_or_else(|| {
            anyhow::anyhow!("{} isn't a deck list XMage Rust reads", path.display())
        })?;
        // Read no further than the limit: a huge file chosen by mistake is refused at once.
        const LIMIT: u64 = 2 * 1024 * 1024;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(std::fs::File::open(path)?, LIMIT + 1),
            &mut bytes,
        )?;
        ensure!(bytes.len() as u64 <= LIMIT, "the deck file exceeds 2 MiB");
        let text = String::from_utf8_lossy(&bytes);
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(IMPORTED)
            .to_owned();
        self.import_list(&text, format, &name, append, store, context)
    }

    fn import_text(
        &mut self,
        text: &str,
        name: &str,
        append: bool,
        store: &Store,
        context: &egui::Context,
    ) -> Result<()> {
        self.import_list(text, Format::guess(text), name, append, store, context)
    }

    /// Imports a list as a new deck, named after the list or numbered like Arena's imports, or
    /// adds its cards to this deck. Cards the catalogue lacks are reported, not added.
    fn import_list(
        &mut self,
        text: &str,
        format: Format,
        name: &str,
        append: bool,
        store: &Store,
        context: &egui::Context,
    ) -> Result<()> {
        // Whether the list names its deck, as a NAME: line does, apart from the file's name.
        let (mut deck, problems, cards, named) = if format == Format::Xmage {
            let mut deck = Deck::parse(text, "")?;
            let named = !deck.name.trim().is_empty();
            if !named {
                deck.name = name.to_owned();
            }
            let cards = deck.section(Zone::Main).total() + deck.section(Zone::Sideboard).total();
            (deck, Vec::new(), cards, named)
        } else {
            let list = deck_list::parse(text, format);
            let named = list
                .name
                .as_ref()
                .is_some_and(|name| !name.trim().is_empty());
            let resolved = deck_list::resolve(list, name, store)?;
            (resolved.deck, resolved.problems, resolved.cards, named)
        };
        if cards == 0 {
            let reason = problems.first().cloned().unwrap_or_default();
            anyhow::bail!(
                "no cards found in this list{}",
                if reason.is_empty() {
                    String::new()
                } else {
                    format!(": {reason}")
                }
            );
        }
        let report = |verb: &str| {
            let mut message = format!(
                "{verb} {} from {}.",
                crate::theme::counted(cards, "card", "cards"),
                format.label()
            );
            if !problems.is_empty() {
                message.push_str(&format!(
                    " {} problem{}: {}",
                    problems.len(),
                    if problems.len() == 1 { "" } else { "s" },
                    problems.join("; ")
                ));
            }
            (message, !problems.is_empty())
        };
        if append {
            for zone in [Zone::Main, Zone::Sideboard] {
                for entry in deck.section(zone).entries.clone() {
                    self.deck.add_printing(zone, entry)?;
                }
            }
            self.missing_printings = missing_printings(store, &self.deck)?;
            self.dirty = true;
            self.notice.set(report("Added"));
            self.problems = problems;
            return Ok(());
        }
        let given = self.fill_blank(&mut deck, named);
        // Only the name an import falls back on is numbered: a list naming itself "Imported
        // Deck", or a new deck you named so, keeps it, as any other name.
        if (!named && !given && deck.name == IMPORTED) || deck.name.trim().is_empty() {
            deck.name = self.unused_name(IMPORTED);
        }
        let notice = report("Imported");
        self.switch(Switch::Imported(deck, notice, problems), store, context);
        Ok(())
    }

    /// A new deck not yet saved and still without cards: an import, a generated or a popular
    /// deck goes into it rather than beside it.
    fn is_blank(&self) -> bool {
        self.revision.is_none()
            && self.deck.section(Zone::Main).total() == 0
            && self.deck.section(Zone::Sideboard).total() == 0
    }

    /// Makes a deck about to open the blank deck's own (the owner, 2026-12-08: asking to save
    /// the blank deck first left an empty deck beside the imported one): its id, so what is kept
    /// by it, as a format chosen, stays; its name unless `named`, the coming deck naming itself;
    /// and its author when the coming deck has none. Returns whether it kept a name you gave.
    fn fill_blank(&self, deck: &mut Deck, named: bool) -> bool {
        if !self.is_blank() {
            return false;
        }
        let given = self.deck.name.trim();
        let keep = !named && !given.is_empty() && given != new_deck().name;
        if keep {
            deck.name = given.to_owned();
        }
        if deck.author.trim().is_empty() {
            deck.author = self.deck.author.clone();
        }
        deck.id = self.deck.id.clone();
        keep
    }

    /// Groups the Cards view as a deck's stock layout sorts it, as the stock editor opens a deck
    /// sorted as it was saved.
    /// The deck to write out, with the stock editor's layout lines from the grids, as the
    /// stock editor writes them.
    fn deck_for_export(&mut self, store: &Store) -> Deck {
        let (main, side) = self.grids.layouts(&self.deck, store);
        let mut deck = self.deck.clone();
        deck.section_mut(Zone::Main).set_layout(Some(main));
        deck.section_mut(Zone::Sideboard).set_layout(Some(side));
        deck
    }

    /// The name, or the name with the first free number after it, as Arena numbers imports.
    fn unused_name(&self, name: &str) -> String {
        let taken = |candidate: &str| self.saved_decks.iter().any(|deck| deck.name == candidate);
        if !taken(name) {
            return name.to_owned();
        }
        (2..)
            .map(|number| format!("{name} ({number})"))
            .find(|candidate| !taken(candidate))
            .unwrap_or_else(|| name.to_owned())
    }

    fn finish_file(
        &mut self,
        action: FileAction,
        mut path: PathBuf,
        context: &egui::Context,
        store: &Store,
    ) -> Result<()> {
        if action == FileAction::Import {
            return self.import_file(&path, false, store, context);
        }
        if action == FileAction::SaveAs {
            return self.save_as(path, store);
        }
        // The save dialog asked before replacing a file it showed. A name typed without the
        // extension, which some dialogs leave to the program, becomes a .dck and replaces
        // nothing.
        let replace = if path.extension().is_none() {
            path.set_extension("dck");
            false
        } else {
            true
        };
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let format = ExportFormat::ALL
            .into_iter()
            .find(|format| format.extension() == extension)
            .ok_or_else(|| anyhow::anyhow!("choose a .dck, .txt or .mtga file name"))?;
        let deck = self.deck_for_export(store);
        deck.export_text(&path, &deck_list::export(&deck, format), replace)?;
        self.notice
            .set((format!("Exported {}.", path.display()), false));
        self.problems.clear();
        Ok(())
    }

    /// Saves the deck to a file the player chose: in the decks folder it becomes that deck from
    /// now on; elsewhere a copy goes there and the deck stays its own file.
    fn save_as(&mut self, mut path: PathBuf, store: &Store) -> Result<()> {
        // A deck file ends in .dck; a name typed without it ("Tron", "Tron.v2") gets it, and
        // then the dialog never asked about replacing a file of that name.
        let asked = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("dck"));
        if !asked {
            let mut name = path.file_name().unwrap_or_default().to_os_string();
            name.push(".dck");
            path.set_file_name(name);
            anyhow::ensure!(
                !path.exists(),
                "{} is there already; choose another name",
                path.display()
            );
        }
        let folder = store.folder(crate::locations::Place::Decks)?;
        let deck = self.deck_for_export(store);
        crate::deck::write_text(&path, &deck.dck_text(), true)?;
        // In the decks folder, by its real name (as the file system keeps its case), the file
        // becomes the deck from now on; elsewhere it is a copy.
        let inside = std::fs::canonicalize(&path)
            .ok()
            .zip(std::fs::canonicalize(&folder).ok())
            .and_then(|(file, folder)| {
                file.strip_prefix(&folder).ok().map(|relative| {
                    relative
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
            });
        match inside {
            Some(id) => {
                let (_, revision) = store.load_deck(&id)?;
                // The deck saved before keeps its own format and cover; the new one gets them
                // too, unless it had its own.
                if self.deck.id != id {
                    store.copy_deck_settings(&self.deck.id, &id)?;
                }
                store.open_deck(&id)?;
                self.deck.id = id;
                self.revision = Some(revision);
                self.dirty = false;
                self.saved_decks = store.decks()?;
                self.wall_tiles = None;
                self.notice
                    .set((format!("Saved {}.", path.display()), false));
            }
            None => {
                self.notice
                    .set((format!("Saved a copy to {}.", path.display()), false));
            }
        }
        self.problems.clear();
        Ok(())
    }

    fn confirm_switch(&mut self, context: &egui::Context, store: &Store, action: Switch) {
        let modal = crate::theme::modal(context, egui::Id::new("unsaved-deck-dialog"), |ui| {
            crate::theme::dialog_heading(ui, "Save changes to this deck?");
            // Why it failed, in a strip that keeps its space so the buttons never move.
            if crate::notice::strip(ui, "unsaved-deck-notice", self.notice_shown(ui)).over {
                self.notice.clear();
            }
            ui.horizontal(|ui| {
                (
                    ui.button("Save and continue").clicked(),
                    ui.button("Discard changes").clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        let (save, discard, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if save && let Err(error) = self.save(store) {
            self.report(error);
            self.dialog = Some(Dialog::Unsaved(action));
            return;
        }
        if save || discard {
            if let Err(error) = self.apply_switch(action, store, context) {
                self.report(error);
            }
        } else {
            self.dialog = Some(Dialog::Unsaved(action));
        }
    }
}

/// Edit deck and Delete deck on a deck box's picture, the lower one 10 points above its bottom:
/// always there, so Tab reaches them and a click arriving with the pointer finds them, but
/// shown only while the pointer is on the box or one of them has the keyboard's focus. Their
/// labels shorten, then shrink, to fit a narrow box. Returns which was clicked.
fn deck_box_actions(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    index: usize,
    pointed: bool,
) -> (bool, bool) {
    let palette = theme::palette();
    let focus = ui.id().with(("deck-box-focus", index));
    let shown = pointed || ui.data(|data| data.get_temp::<bool>(focus).unwrap_or(false));
    let padding = ui.spacing().button_padding;
    let measure = |ui: &egui::Ui, text: &str, style: &egui::TextStyle| {
        egui::WidgetText::from(RichText::new(text).strong())
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                style.clone(),
            )
            .size()
    };
    // Labels, their size, the room either side of them in the button, and the picture's edge
    // beside the button. The narrowest box (four to a row beside the widest catalogue, in the
    // smallest window: about 52 points) takes the last: the small labels, buttons almost the
    // picture's width.
    let choices = [
        (
            "Edit deck",
            "Delete deck",
            egui::TextStyle::Button,
            padding.x,
            8.0,
        ),
        ("Edit", "Delete", egui::TextStyle::Button, padding.x, 8.0),
        ("Edit", "Delete", egui::TextStyle::Small, padding.x, 8.0),
        ("Edit", "Delete", egui::TextStyle::Small, 2.0, 2.0),
    ];
    let fits = |(_, delete, style, across, edge): &&(&str, &str, egui::TextStyle, f32, f32)| {
        measure(ui, delete, style).x + 2.0 * across <= rect.width() - 2.0 * edge
    };
    let (edit, delete, style, across, edge) =
        choices.iter().find(fits).unwrap_or(&choices[3]).clone();
    let room = rect.width() - 2.0 * edge;
    let text = measure(ui, delete, &style);
    let size = egui::vec2(
        room.min(120.0).max(text.x + 2.0 * across).min(room),
        (text.y + 2.0 * padding.y).max(ui.spacing().interact_size.y),
    );
    let lower = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.bottom() - 10.0 - size.y / 2.0),
        size,
    );
    let upper = lower.translate(egui::vec2(0.0, -(size.y + 6.0)));
    // On the picture, outside the column's layout, so nothing below moves.
    let mut place = |area: egui::Rect, salt: &str, button: egui::Button| {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("deck-box-action", index, salt))
                .max_rect(area)
                .layout(egui::Layout::centered_and_justified(
                    egui::Direction::TopDown,
                )),
        );
        if !shown {
            child.set_opacity(0.0);
        }
        child.spacing_mut().button_padding.x = across;
        child.add(button.truncate())
    };
    let edit = place(
        upper,
        "edit",
        egui::Button::new(
            RichText::new(edit)
                .strong()
                .text_style(style.clone())
                .color(palette.on_accent),
        )
        .fill(palette.accent),
    );
    let delete = place(
        lower,
        "delete",
        egui::Button::new(
            RichText::new(delete)
                .text_style(style)
                .color(palette.danger),
        )
        .fill(palette.raised),
    );
    // Kept for the next pass, which shows them; drawn again at once, not at the next event.
    let focused = edit.has_focus() || delete.has_focus();
    if focused != shown && !pointed {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|data| data.insert_temp(focus, focused));
    (edit.clicked(), delete.clicked())
}

/// The deck wall's tiles: each saved deck with its deck box, size and format. A deck without a
/// chosen box shows its most expensive spell, or its first card.
fn wall_tiles(store: &Store, saved: &[DeckSummary]) -> Result<Vec<WallTile>> {
    let covers: HashMap<String, Cover> = store.setting(DECK_COVERS)?.unwrap_or_default();
    let formats: HashMap<String, String> = store.setting(DECK_FORMATS)?.unwrap_or_default();
    let records: HashMap<String, crate::catalogue::Tally> = store
        .game_tallies(crate::catalogue::RecordBy::Deck)?
        .into_iter()
        .collect();
    let mut tiles = Vec::new();
    for summary in saved {
        let (deck, _) = store.load_deck(&summary.id)?;
        let main = &deck.section(Zone::Main).entries;
        let cover = covers.get(&summary.id).cloned().or_else(|| {
            let mut best: Option<(u32, &Entry)> = None;
            for entry in main {
                let Ok(Some((_, faces))) = store.card_by_printing(&entry.set_code, &entry.number)
                else {
                    continue;
                };
                let Some(front) = faces.first() else {
                    continue;
                };
                if front.type_line.contains("Land") {
                    continue;
                }
                let value = deck_stats::mana_value(&front.mana_cost);
                if best.is_none_or(|(highest, _)| value > highest) {
                    best = Some((value, entry));
                }
            }
            best.map(|(_, entry)| entry)
                .or_else(|| main.first())
                .map(|entry| {
                    (
                        entry.set_code.clone(),
                        entry.number.clone(),
                        entry.name.clone(),
                    )
                })
        });
        // The deck's format is kept by its badge name.
        let chosen = formats
            .get(&summary.id)
            .and_then(|chosen| FORMATS.iter().find(|format| format.name == chosen));
        // As MTG Arena marks a deck box that can't be played in its format.
        let verdict = chosen.map(|format| {
            let check = legality::check(&deck, format, legality::deck_rules(store, &deck).as_ref());
            (check.verdict, check.details().map(str::to_owned).collect())
        });
        tiles.push(WallTile {
            id: summary.id.clone(),
            name: summary.name.clone(),
            cover,
            cards: deck.section(Zone::Main).total() as u32,
            format: chosen.map(|format| format.name),
            verdict,
            record: records.get(&summary.name).copied(),
        });
    }
    Ok(tiles)
}

/// The format chosen for a deck, from the settings table.
fn deck_format(store: &Store, deck: &Deck) -> Option<String> {
    store
        .setting::<HashMap<String, String>>(DECK_FORMATS)
        .ok()
        .flatten()
        .and_then(|formats| formats.get(&deck.id).cloned())
}

/// The popular decks: a list, most played first, beside the chosen deck's plan, source and
/// cards. Returns whether **Use this deck** and **Cancel** were pressed.
fn popular_picker(
    ui: &mut egui::Ui,
    chosen: &mut usize,
    filter: &mut Option<String>,
) -> (bool, bool) {
    let popular = popular_decks::all();
    if popular.decks.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &popular.note);
        return (false, ui.button("Cancel").clicked());
    }
    ui.weak(format!(
        "Decks to start from: the most played tournament decks across formats and Wizards' \
         Commander precons, read on {}. Every card is one XMage has. Choose one to see how it \
         plays, then open it as a new deck.",
        popular.measured
    ));
    ui.add_space(4.0);
    // The formats in their usual order, any other after them.
    const ORDER: [&str; 11] = [
        "Standard",
        "Pioneer",
        "Modern",
        "Legacy",
        "Vintage",
        "Pauper",
        "Premodern",
        "Historic",
        "Duel Commander",
        "cEDH",
        "Commander",
    ];
    let mut formats: Vec<&str> = ORDER
        .into_iter()
        .filter(|format| popular.decks.iter().any(|deck| deck.format == *format))
        .collect();
    for deck in &popular.decks {
        if !formats.contains(&deck.format.as_str()) {
            formats.push(&deck.format);
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(filter, None, "All");
        for format in formats {
            ui.selectable_value(filter, Some(format.to_owned()), format);
        }
    });
    let shown: Vec<usize> = (0..popular.decks.len())
        .filter(|index| {
            filter
                .as_deref()
                .is_none_or(|format| popular.decks[*index].format == format)
        })
        .collect();
    if !shown.contains(chosen) {
        *chosen = shown.first().copied().unwrap_or(0);
    }
    ui.add_space(6.0);
    // Heights that leave the heading and buttons in view in a short window.
    let room = ui.ctx().content_rect().height();
    let mut used = false;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(300.0);
            crate::theme::dialog_scroll_area(ui, "popular-decks")
                .max_height((room - 370.0).clamp(140.0, 400.0))
                .show_scroll(ui, |ui| {
                    let mut group = None;
                    for &index in &shown {
                        let deck = &popular.decks[index];
                        if group != Some(deck.kind) {
                            group = Some(deck.kind);
                            ui.label(
                                RichText::new(match deck.kind {
                                    popular_decks::Kind::Tournament => "Most played in tournaments",
                                    popular_decks::Kind::Precon => "Commander precons",
                                })
                                .strong(),
                            );
                        }
                        ui.horizontal(|ui| {
                            colour_pips(ui, &deck.colours, 14.0, 5);
                            let text = format!("{}\n{}", deck.name, deck.label());
                            let response = ui.selectable_label(*chosen == index, text);
                            if response.clicked() {
                                *chosen = index;
                            }
                            if response.double_clicked() {
                                used = true;
                            }
                        });
                    }
                });
        });
        ui.add_space(14.0);
        ui.vertical(|ui| {
            let deck = &popular.decks[*chosen];
            popular_details(ui, deck, room);
            ui.add_space(8.0);
            used |= ui
                .add(theme::primary("Use this deck"))
                .on_hover_text("Opens it as a new deck in the editor; save it to keep it.")
                .clicked();
        });
    });
    ui.add_space(6.0);
    let cancel = ui.button("Cancel").clicked();
    (used, cancel)
}

/// A popular deck's name, standing, plan, source and cards.
fn popular_details(ui: &mut egui::Ui, deck: &PopularDeck, room: f32) {
    ui.horizontal(|ui| {
        colour_pips(ui, &deck.colours, 20.0, deck.colours.len());
        ui.heading(&deck.name);
    });
    ui.label(deck.standing());
    ui.add_space(4.0);
    ui.label(&deck.about);
    ui.weak(popular_decks::style_hint(&deck.style));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.weak(deck.origin());
        ui.hyperlink_to(format!("The list on {}", deck.source_name), &deck.source);
    });
    ui.add_space(4.0);
    let commander = deck.style == "Commander" || deck.kind == popular_decks::Kind::Precon;
    crate::theme::dialog_scroll_area(ui, ("popular-list", &deck.name))
        .max_height((room - 600.0).clamp(80.0, 240.0))
        .show_scroll(ui, |ui| {
            ui.columns(2, |columns| {
                let mut column = 0;
                for line in &deck.list {
                    if line == "Sideboard" {
                        column = 1;
                        columns[1].label(
                            RichText::new(if commander { "Commander" } else { "Sideboard" })
                                .strong(),
                        );
                    } else {
                        // One line each; a long name is cut short, whole on hover.
                        columns[column].add(egui::Label::new(line).truncate());
                    }
                }
            });
        });
}

/// A deck card's menu, opened by a click as well as a right-click, as decks show their cards
/// and what can be done with them.
fn card_menu(response: &egui::Response, add_contents: impl FnOnce(&mut egui::Ui)) {
    let open = if response.secondary_clicked() {
        Some(egui::SetOpenCommand::Bool(true))
    } else if response.clicked() {
        Some(egui::SetOpenCommand::Toggle)
    } else {
        None
    };
    egui::Popup::menu(response)
        .open_memory(open)
        .show(|ui| theme::menu_rows(ui, add_contents));
}

/// The colours as mana symbols, in a row `slots` symbols wide, so names beside a list of them
/// line up.
fn colour_pips(ui: &mut egui::Ui, colours: &str, size: f32, slots: usize) {
    let step = size + 2.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(step * slots as f32, size), egui::Sense::hover());
    for (index, colour) in colours.chars().enumerate() {
        let center = egui::pos2(rect.left() + step * (index as f32 + 0.5), rect.center().y);
        mana::paint(ui.painter(), center, size, &colour.to_string());
    }
}

/// The mana curve as bars: creatures in the accent at the bottom, other spells above them, the
/// count over each bar, and mana values under them.
pub(crate) fn curve_chart(ui: &mut egui::Ui, stats: &Stats) {
    const BAR: f32 = 22.0;
    const GAP: f32 = 10.0;
    const HEIGHT: f32 = 92.0;
    let palette = theme::palette();
    let size = egui::vec2(CURVE_STEPS as f32 * (BAR + GAP) - GAP, HEIGHT + 34.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let tallest = stats
        .curve
        .iter()
        .map(|(creatures, others)| creatures + others)
        .max()
        .unwrap_or(0)
        .max(1);
    let painter = ui.painter();
    let base = rect.top() + 16.0 + HEIGHT;
    let font = egui::FontId::proportional(11.5);
    for (step, (creatures, others)) in stats.curve.iter().enumerate() {
        let left = rect.left() + step as f32 * (BAR + GAP);
        let unit = HEIGHT / tallest as f32;
        let creature_height = *creatures as f32 * unit;
        let other_height = *others as f32 * unit;
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(left, base - creature_height),
                egui::pos2(left + BAR, base),
            ),
            3.0_f32,
            palette.accent,
        );
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(left, base - creature_height - other_height),
                egui::pos2(left + BAR, base - creature_height),
            ),
            3.0_f32,
            palette.info,
        );
        let total = creatures + others;
        if total > 0 {
            painter.text(
                egui::pos2(
                    left + BAR / 2.0,
                    base - creature_height - other_height - 2.0,
                ),
                egui::Align2::CENTER_BOTTOM,
                total.to_string(),
                font.clone(),
                palette.text,
            );
        }
        painter.text(
            egui::pos2(left + BAR / 2.0, base + 4.0),
            egui::Align2::CENTER_TOP,
            if step + 1 == CURVE_STEPS {
                "7+".to_owned()
            } else {
                step.to_string()
            },
            font.clone(),
            palette.muted,
        );
    }
    painter.hline(
        rect.left()..=rect.right(),
        base,
        egui::Stroke::new(1.0_f32, palette.border),
    );
    response.on_hover_ui(|ui| {
        ui.label(RichText::new("Creatures").color(palette.accent));
        ui.label(RichText::new("Other spells").color(palette.info));
        for (step, (creatures, others)) in stats.curve.iter().enumerate() {
            if creatures + others > 0 {
                let value = if step + 1 == CURVE_STEPS {
                    "7+".to_owned()
                } else {
                    step.to_string()
                };
                ui.label(format!(
                    "Mana value {value}: {}, {}",
                    crate::theme::counted(u64::from(*creatures), "creature", "creatures"),
                    crate::theme::counted(u64::from(*others), "other spell", "other spells")
                ));
            }
        }
    });
}

/// A deck entry's picture beside its text from the catalogue, for hover.
pub(crate) fn entry_preview(
    ui: &mut egui::Ui,
    entry: &Entry,
    store: &Store,
    images: &mut CardImages,
) {
    card_preview(
        ui,
        (&entry.name, &entry.set_code, &entry.number, false),
        store,
        images,
    );
}

/// A catalogue printing's picture beside its text, for hover: the deck editor's preview, in the
/// catalogue's list and pictures.
pub(crate) fn printing_preview(
    ui: &mut egui::Ui,
    printing: &crate::catalogue::Printing,
    store: &Store,
    images: &mut CardImages,
) {
    card_preview(
        ui,
        (
            &printing.name,
            &printing.set_code,
            &printing.number,
            printing.token,
        ),
        store,
        images,
    );
}

/// A card's picture beside its text, by name, set, collector number and whether it is a token.
fn card_preview(
    ui: &mut egui::Ui,
    (name, set_code, number, token): (&str, &str, &str, bool),
    store: &Store,
    images: &mut CardImages,
) {
    let faces = store
        .card_by_printing(set_code, number)
        .ok()
        .flatten()
        .map(|(_, faces)| faces)
        .unwrap_or_default();
    ui.horizontal_top(|ui| {
        let popup = crate::sizes::factor(crate::sizes::Area::Popup);
        let width = 220.0 * popup;
        // A split card lies on its side, as the stock client's enlarged view turns it.
        let sideways = faces.first().is_some_and(|face| face.sideways);
        let size = if sideways {
            egui::vec2(width * crate::board::CARD_ASPECT, width)
        } else {
            egui::vec2(width, width * crate::board::CARD_ASPECT)
        };
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        crate::board::printing_picture_turned(
            ui,
            rect,
            name,
            (set_code, number, token),
            images,
            sideways,
        );
        ui.vertical(|ui| {
            ui.set_max_width(260.0 * popup);
            ui.strong(name);
            for face in &faces {
                if faces.len() > 1 {
                    ui.strong(&face.name);
                }
                mana::label(
                    ui,
                    &format!("{}  {}", face.type_line, face.mana_cost),
                    |text| RichText::new(text),
                );
                if !face.stats.is_empty() {
                    ui.weak(&face.stats);
                }
                mana::label(ui, &face.rules, |text| RichText::new(text));
            }
        });
    });
}

/// How much of a card's top its count badge takes: a stacked card shows at least this much.
pub(crate) const BADGE_ROOM: f32 = BADGE_TOP + BADGE_HEIGHT + 1.0;
const BADGE_TOP: f32 = 5.0;
const BADGE_HEIGHT: f32 = 18.0;

/// One deck entry as its picture, with its count.
pub(crate) fn deck_card(ui: &egui::Ui, rect: egui::Rect, entry: &Entry, images: &mut CardImages) {
    crate::board::printing_picture(
        ui,
        rect,
        &entry.name,
        (&entry.set_code, &entry.number, false),
        images,
    );
    if entry.quantity > 1 {
        let painter = ui.painter();
        let badge = egui::Rect::from_min_size(
            egui::pos2(rect.right() - 30.0, rect.top() + BADGE_TOP),
            egui::vec2(25.0, BADGE_HEIGHT),
        );
        painter.rect_filled(badge, 9.0_f32, egui::Color32::from_black_alpha(200));
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            format!("×{}", entry.quantity),
            egui::FontId::proportional(11.5),
            egui::Color32::WHITE,
        );
    }
}

/// The main deck as the land suggestion sees it: each card's cost, whether it is a land or a
/// basic, and the colours a non-basic land makes.
pub fn land_cards(deck: &Deck, store: &Store) -> Result<Vec<LandCard>> {
    let mut cards = Vec::new();
    for entry in &deck.section(Zone::Main).entries {
        let faces = store
            .card_by_printing(&entry.set_code, &entry.number)?
            .map(|(_, faces)| faces)
            .unwrap_or_default();
        let front = faces.first();
        let type_line = front.map(|face| face.type_line.as_str()).unwrap_or("");
        let identity = match store.card_rules(&entry.name)? {
            Some(rules) => rules.identity,
            // Before a catalogue refresh: the colours of the mana symbols in its text.
            None => {
                let text: String = faces.iter().map(|face| face.rules.as_str()).collect();
                lands::COLOURS
                    .iter()
                    .filter(|colour| text.contains(&format!("{{{colour}}}")))
                    .collect()
            }
        };
        let card = LandCard {
            cost: front.map(|face| face.mana_cost.clone()).unwrap_or_default(),
            land: type_line.contains("Land"),
            basic: type_line.contains("Basic"),
            identity,
        };
        for _ in 0..entry.quantity {
            cards.push(card.clone());
        }
    }
    Ok(cards)
}

/// A deck and its sideboard can contain the same printing. Show each proposed
/// replacement once and name each card with no alternative once, in deck order.
fn printing_warnings(missing: &[MissingPrinting]) -> (Vec<&MissingPrinting>, Vec<&str>) {
    let mut printings = HashSet::new();
    let mut names = HashSet::new();
    let mut fixable = Vec::new();
    let mut absent = Vec::new();
    for card in missing {
        if card.replacement.is_some() {
            if printings.insert((card.set.to_ascii_uppercase(), &card.number)) {
                fixable.push(card);
            }
        } else if names.insert(card.name.as_str()) {
            absent.push(card.name.as_str());
        }
    }
    (fixable, absent)
}

/// Compare printings with the local XMage list, which can be incomplete or out of date.
/// Returns whether the user chose to switch to the suggested printings.
pub fn xmage_line(ui: &mut egui::Ui, missing: Option<&[MissingPrinting]>) -> bool {
    let Some(missing) = missing else {
        return false;
    };
    let palette = theme::palette();
    if missing.is_empty() {
        ui.label(
            RichText::new("All printings are on the local XMage list")
                .small()
                .color(palette.muted),
        )
        .on_hover_text("The server finds each card by its set and collector number.");
        return false;
    }
    let (fixable, absent) = printing_warnings(missing);
    let mut clicked = false;
    if !fixable.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "⚠ The local XMage list lacks {} {}. The server may reject this deck.",
                    fixable.len(),
                    if fixable.len() == 1 {
                        "printing"
                    } else {
                        "printings"
                    }
                ))
                .small()
                .color(palette.warning),
            )
            .on_hover_ui(|ui| {
                for card in &fixable {
                    if let Some((set, number)) = &card.replacement {
                        ui.label(format!(
                            "{} ({} {}) becomes {set} {number}",
                            card.name, card.set, card.number
                        ));
                    }
                }
            });
            clicked = ui
                .small_button("Use listed printings")
                .on_hover_text("The same cards from listed sets, core sets and expansions first.")
                .clicked();
        });
    }
    if !absent.is_empty() {
        ui.label(
            RichText::new(format!(
                "⚠ The local XMage list doesn’t include {}. The server may reject this deck.",
                absent.join(", ")
            ))
            .small()
            .color(palette.warning),
        )
        .on_hover_text("The local list may be incomplete or out of date.");
    }
    clicked
}

/// Replace every occurrence in both sections, counting each source printing once.
pub fn fix_printings(deck: &mut Deck, missing: &[MissingPrinting]) -> Result<usize> {
    let mut fixed = HashSet::new();
    for card in missing {
        if let Some((set, number)) = &card.replacement {
            deck.reprint(card.zone, (&card.set, &card.number), (set, number))?;
            fixed.insert((card.set.to_ascii_uppercase(), &card.number));
        }
    }
    Ok(fixed.len())
}

/// A hash of the deck's cards, to tell when its numbers or legality need working out again.
fn deck_fingerprint(deck: &Deck) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for zone in [Zone::Main, Zone::Sideboard] {
        for entry in &deck.section(zone).entries {
            (
                zone == Zone::Main,
                &entry.name,
                &entry.set_code,
                &entry.number,
                entry.quantity,
            )
                .hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn new_deck() -> Deck {
    Deck::new("Untitled deck".into())
}

/// A random deck by the stock generator's rules, of cards legal under `legality`, named
/// `name`: the Decks tab's New deck and the table forms' Generate both make one.
pub fn generate_deck(
    store: &Store,
    options: &deck_generator::Options,
    (legality, sets): (Option<&str>, &[String]),
    name: String,
    random: &mut deck_generator::Random,
) -> Result<Deck> {
    let pool = store.generator_pool(legality, sets)?;
    ensure!(
        !pool.is_empty(),
        "the catalogue has no cards for that format and set choice; with no format data yet, \
         choose Refresh catalogue first"
    );
    let generated = deck_generator::generate(options, &pool, random).map_err(anyhow::Error::msg)?;
    let mut deck = new_deck();
    deck.name = name;
    if let Some(index) = generated.commander {
        let card = &pool[index];
        if let Some((printing, faces)) = store.card_by_printing_full(&card.set, &card.number)? {
            deck.add(Zone::Sideboard, &printing, &faces, 1)?;
        }
    }
    for (index, copies) in &generated.cards {
        let card = &pool[*index];
        let found = match store.card_by_printing_full(&card.set, &card.number)? {
            Some(found) => Some(found),
            None => store.preferred_printing(&card.name)?,
        };
        if let Some((printing, faces)) = found {
            deck.add(Zone::Main, &printing, &faces, *copies)?;
        }
    }
    // With sets chosen, the basics come from them as stock's `generateBasicLands` takes
    // them, a random printing each; with every set, the preferred printing.
    let land_sets = generator_land_sets(store, sets, random)?;
    for (count, name) in generated.basics.iter().zip(lands::BASICS) {
        if *count == 0 {
            continue;
        }
        let mut printings = Vec::new();
        for set in &land_sets {
            printings.extend(store.basic_printings(name, Some(set), false)?);
        }
        if printings.is_empty() && !land_sets.is_empty() {
            // As stock, Magic 2015's when the sets have none.
            printings = store.basic_printings(name, Some("m15"), false)?;
        }
        if printings.is_empty() {
            if let Some((printing, faces)) = store.preferred_printing(name)? {
                deck.add(Zone::Main, &printing, &faces, *count as u16)?;
            }
            continue;
        }
        for _ in 0..*count {
            let (printing, _) = &printings[random.below(printings.len())];
            let faces = store.faces(&printing.id)?;
            deck.add(Zone::Main, printing, &faces, 1)?;
        }
    }
    Ok(deck)
}

/// Stock `TournamentUtil.getLandSetCodeForDeckSets`: the chosen sets with basic lands and no
/// snow basics, else those of their blocks, else one such set at random. None for every set.
fn generator_land_sets(
    store: &Store,
    sets: &[String],
    random: &mut deck_generator::Random,
) -> Result<Vec<String>> {
    if sets.is_empty() {
        return Ok(Vec::new());
    }
    let with_basics: Vec<String> = store
        .basic_land_sets(false)?
        .into_iter()
        .map(|(code, _, _)| code.to_ascii_lowercase())
        .collect();
    let chosen: Vec<String> = sets
        .iter()
        .map(|set| set.to_ascii_lowercase())
        .filter(|set| with_basics.contains(set))
        .collect();
    if !chosen.is_empty() {
        return Ok(chosen);
    }
    let xmage = crate::catalogue::xmage_sets();
    let blocks: HashSet<&str> = sets
        .iter()
        .filter_map(|set| {
            xmage
                .iter()
                .find(|known| known.code.eq_ignore_ascii_case(set))
        })
        .map(|set| set.block.as_str())
        .filter(|block| !block.is_empty())
        .collect();
    let in_blocks: Vec<String> = xmage
        .iter()
        .filter(|set| blocks.contains(set.block.as_str()))
        .map(|set| set.code.to_ascii_lowercase())
        .filter(|set| with_basics.contains(set))
        .collect();
    if !in_blocks.is_empty() {
        return Ok(in_blocks);
    }
    Ok(if with_basics.is_empty() {
        Vec::new()
    } else {
        vec![with_basics[random.below(with_basics.len())].clone()]
    })
}

fn printing_key(entry: &Entry) -> (String, String, String) {
    (
        entry.set_code.to_ascii_uppercase(),
        entry.number.clone(),
        entry.name.to_lowercase(),
    )
}

fn missing_printings(store: &Store, deck: &Deck) -> Result<HashSet<(String, String, String)>> {
    let mut missing = HashSet::new();
    for entry in deck
        .section(Zone::Main)
        .entries
        .iter()
        .chain(&deck.section(Zone::Sideboard).entries)
    {
        if !store.has_printing(entry)? {
            missing.insert(printing_key(entry));
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printing_warnings_are_unique_but_replacements_reach_both_sections() -> Result<()> {
        let mut deck = Deck::parse(
            "22 [DOM:262] Mountain\n38 [5DN:79] Spark Elemental\n\
             SB: 8 [dom:262] Mountain\nSB: 7 [5DN:79] Spark Elemental\n",
            "Race",
        )?;
        let missing: Vec<_> = [Zone::Main, Zone::Sideboard]
            .into_iter()
            .flat_map(|zone| {
                deck.section(zone)
                    .entries
                    .iter()
                    .map(move |entry| MissingPrinting {
                        zone,
                        set: entry.set_code.clone(),
                        number: entry.number.clone(),
                        name: entry.name.clone(),
                        replacement: (entry.name == "Mountain")
                            .then(|| ("DOM".into(), "263".into())),
                    })
            })
            .collect();
        let (fixable, absent) = printing_warnings(&missing);
        assert_eq!(fixable.len(), 1);
        assert_eq!(absent, ["Spark Elemental"]);
        assert_eq!(fix_printings(&mut deck, &missing)?, 1);
        for (zone, mountains, total) in [(Zone::Main, 22, 60), (Zone::Sideboard, 8, 15)] {
            let section = deck.section(zone);
            assert_eq!(section.total(), total);
            assert!(
                section
                    .entries
                    .iter()
                    .any(|entry| entry.number == "263" && entry.quantity == mountains)
            );
        }
        Ok(())
    }

    /// The look the tests draw with: the default, but animations Full rather than following
    /// the system. The level is global, and a system asking for reduced motion (as CI's
    /// Windows and macOS machines do) would stop the glides other tests check meanwhile.
    fn full_motion() -> theme::Appearance {
        theme::Appearance {
            effects: crate::effects::Effects::Full,
            ..theme::Appearance::default()
        }
    }

    /// The widgets drawn in a `window` of the given size, after a few frames of `draw`: what
    /// egui laid out, as the screen shows it.
    fn widgets_in(
        window: egui::Vec2,
        mut draw: impl FnMut(&egui::Context),
    ) -> (egui::Rect, Vec<egui::Rect>, egui::Context) {
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, window);
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = context.run(input, |ctx| draw(ctx));
        }
        let rects = context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter().map(|widget| widget.rect))
                .collect()
        });
        (screen, rects, context)
    }

    #[test]
    fn generated_basics_come_from_the_chosen_sets_as_in_stock() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        for (set, first) in [("M10", 230), ("KTK", 250)] {
            for (offset, name) in lands::BASICS.iter().enumerate() {
                let id = format!("{set}-{name}");
                let face = Face {
                    name: (*name).into(),
                    ..Face::default()
                };
                store.insert_test_printing(
                    &id,
                    name,
                    set,
                    &(first + offset).to_string(),
                    &[face],
                )?;
                store.set_test_details(&id, &format!("Basic Land — {name}"), false)?;
            }
        }
        let mut random = deck_generator::Random::seeded(3);
        assert_eq!(
            generator_land_sets(&store, &["ktk".into()], &mut random)?,
            ["ktk"]
        );
        assert!(generator_land_sets(&store, &[], &mut random)?.is_empty());
        // A set without basics and no block with them: one set with basics at random.
        let picked = generator_land_sets(&store, &["zzz".into()], &mut random)?;
        assert!(picked == ["m10"] || picked == ["ktk"], "{picked:?}");
        Ok(())
    }

    #[test]
    fn my_decks_wrap_into_rows_within_the_window() -> Result<()> {
        // Found on 2026-12-07: My decks laid every deck in one row, past the window's edge.
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        for number in 0..9 {
            let mut deck = Deck::parse("4 [M10:146] Lightning Bolt\n", "")?;
            deck.name = format!("Deck {number}");
            store.save_deck(&deck, None)?;
        }
        let mut editor = Editor::new(&store)?;
        let mut images = CardImages::new(directory.path().to_owned());
        let mut panel = egui::Rect::NOTHING;
        let (_, rects, _) = widgets_in(egui::vec2(760.0, 900.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                panel = ui.max_rect();
                editor.deck_wall(ui, &store, &mut images);
            });
        });
        // The boxes: the new deck's and one per deck, each a card's shape.
        let boxes: Vec<egui::Rect> = rects
            .into_iter()
            .filter(|rect| {
                rect.width() > 40.0
                    && (rect.height() - rect.width() * crate::board::CARD_ASPECT).abs() < 0.5
            })
            .collect();
        assert_eq!(boxes.len(), 10, "{boxes:?}");
        for rect in &boxes {
            assert!(
                rect.right() <= panel.right() + 0.5,
                "{rect:?} past {panel:?}"
            );
        }
        let across = boxes
            .iter()
            .filter(|rect| rect.top() == boxes[0].top())
            .count();
        assert_eq!(across, theme::LEAST_ACROSS);
        Ok(())
    }

    #[test]
    fn a_long_test_hand_keeps_its_buttons_in_a_small_window() -> Result<()> {
        // Codex, 2026-12-07: nine cards, four to a row, pushed the buttons off a 760x560 window.
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let mut editor = Editor::new(&store)?;
        editor.deck = Deck::parse("20 [M10:146] Lightning Bolt\n", "")?;
        let mut hand = TestHand::new(&editor.deck);
        hand.draw();
        hand.draw();
        assert_eq!(hand.hand.len(), 9);
        editor.dialog = Some(Dialog::TestHand(Box::new(hand)));
        let mut images = CardImages::new(directory.path().to_owned());
        let (screen, _, context) = widgets_in(egui::vec2(760.0, 560.0), |ctx| {
            if let Some(Dialog::TestHand(hand)) = editor.dialog.take() {
                editor.show_test_hand(ctx, &mut images, *hand);
            }
        });
        assert!(matches!(editor.dialog, Some(Dialog::TestHand(_))));
        let shown = context
            .memory(|memory| memory.area_rect(egui::Id::new("deck-test-hand")))
            .expect("the test hand's dialog");
        // The whole dialog, its buttons last, inside the window.
        assert!(screen.contains_rect(shown), "{shown:?} outside {screen:?}");
        Ok(())
    }

    #[test]
    fn a_list_imported_into_a_new_named_deck_fills_it() -> Result<()> {
        // The owner, 2026-12-08: a new deck named Elfball, then Import, asked to save or
        // discard, and saving left an empty Elfball beside the imported one.
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let context = egui::Context::default();
        let mut editor = Editor::new(&store)?;
        editor.deck.name = "Elfball".into();
        editor.dirty = true;
        editor.format = Some("Pauper".into());
        editor.save_format(&store)?;
        let id = editor.deck.id.clone();
        editor.import_text(
            "4 [M10:146] Lightning Bolt\n",
            IMPORTED,
            false,
            &store,
            &context,
        )?;
        assert!(
            editor.dialog.is_none(),
            "no question to save the empty deck first"
        );
        assert_eq!(
            editor.deck.name, "Elfball",
            "the list names no deck: the name given stays"
        );
        assert_eq!(editor.deck.id, id, "the same deck, its format kept");
        assert_eq!(editor.format.as_deref(), Some("Pauper"));
        assert_eq!(editor.deck.section(Zone::Main).total(), 4);
        assert!(
            editor.dirty && editor.revision.is_none(),
            "to be saved as the import was"
        );
        assert!(store.decks()?.is_empty(), "nothing saved on the way");
        // A list that names its deck names it.
        let mut editor = Editor::new(&store)?;
        editor.deck.name = "Elfball".into();
        editor.dirty = true;
        editor.import_text(
            "NAME:Elves\n4 [M10:146] Lightning Bolt\n",
            IMPORTED,
            false,
            &store,
            &context,
        )?;
        assert!(editor.dialog.is_none());
        assert_eq!(editor.deck.name, "Elves");
        // A deck with cards still asks before the import replaces it.
        let mut editor = Editor::new(&store)?;
        editor.deck = Deck::parse("NAME:Burn\n4 [M10:146] Lightning Bolt\n", "")?;
        editor.dirty = true;
        editor.import_text(
            "2 [M10:146] Lightning Bolt\n",
            IMPORTED,
            false,
            &store,
            &context,
        )?;
        assert!(matches!(editor.dialog, Some(Dialog::Unsaved(_))));
        assert_eq!(editor.deck.name, "Burn");
        // Fable, review of da4703f: a file's NAME: line names the deck though the file is
        // named the same, and a file without one leaves the name given.
        for (text, expected) in [
            ("NAME:Elves\n4 [M10:146] Lightning Bolt\n", "Elves"),
            ("4 [M10:146] Lightning Bolt\n", "Elfball"),
        ] {
            let file = directory.path().join("Elves.dck");
            std::fs::write(&file, text)?;
            let mut editor = Editor::new(&store)?;
            editor.deck.name = "Elfball".into();
            editor.dirty = true;
            editor.import_file(&file, false, &store, &context)?;
            assert!(editor.dialog.is_none());
            assert_eq!(editor.deck.name, expected, "{text}");
        }
        // A popular deck goes into the blank deck too, under its own name and format, and a
        // generated one keeps the name given.
        let face = crate::catalogue::Face {
            name: "Mountain".into(),
            ..crate::catalogue::Face::default()
        };
        store.insert_test_printing("mountain", "Mountain", "M10", "242", &[face])?;
        let mut editor = Editor::new(&store)?;
        editor.deck.name = "Elfball".into();
        editor.dirty = true;
        let id = editor.deck.id.clone();
        let popular = popular_decks::all();
        let index = popular
            .decks
            .iter()
            .position(|deck| FORMATS.iter().any(|f| f.name == deck.format))
            .expect("a popular deck in a checked format");
        editor.open_popular(&store, &context, index)?;
        assert!(
            editor.dialog.is_none(),
            "no question to save the empty deck first"
        );
        assert_eq!(editor.deck.id, id);
        assert_eq!(editor.deck.name, popular.decks[index].name);
        assert_eq!(
            editor.format.as_deref(),
            Some(popular.decks[index].format.as_str())
        );
        let mut editor = Editor::new(&store)?;
        editor.deck.name = "Elfball".into();
        editor.dirty = true;
        let mut generated = Deck::parse("4 [M10:146] Lightning Bolt\n", "")?;
        generated.name = "Generated deck R".into();
        let id = editor.deck.id.clone();
        editor.open_generated(generated, &store, &context);
        assert!(editor.dialog.is_none());
        assert_eq!(editor.deck.name, "Elfball");
        assert_eq!(editor.deck.id, id, "the same deck");
        // With a deck named Imported Deck saved, a list naming itself so keeps that name; one
        // naming nothing is numbered (Codex, review of da4703f).
        let mut saved = Deck::parse("4 [M10:146] Lightning Bolt\n", "")?;
        saved.name = IMPORTED.into();
        store.save_deck(&saved, None)?;
        for (list, name) in [
            ("NAME:Imported Deck\n4 [M10:146] Lightning Bolt\n", IMPORTED),
            ("4 [M10:146] Lightning Bolt\n", "Imported Deck (2)"),
        ] {
            let mut editor = Editor::new(&store)?;
            editor.deck = new_deck();
            editor.revision = None;
            editor.import_text(list, IMPORTED, false, &store, &context)?;
            assert_eq!(editor.deck.name, name, "{list:?}");
        }
        // Nor is a new deck you named Imported Deck yourself (Codex, review of 7b156df).
        let mut editor = Editor::new(&store)?;
        editor.deck = new_deck();
        editor.deck.name = IMPORTED.into();
        editor.revision = None;
        editor.import_text(
            "4 [M10:146] Lightning Bolt\n",
            IMPORTED,
            false,
            &store,
            &context,
        )?;
        assert_eq!(editor.deck.name, IMPORTED);
        Ok(())
    }

    #[test]
    fn opening_saved_decks_lists_a_deck_file_copied_in() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let mut editor = Editor::new(&store)?;
        assert!(editor.saved_decks.is_empty());
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 700.0));
        let pass = |events: Vec<egui::Event>, editor: &mut Editor| {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| editor.toolbar(ui, &store));
                },
            );
            context.viewport(|viewport| {
                viewport
                    .prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, widgets)| widgets.iter().map(|widget| widget.rect))
                    .collect::<Vec<_>>()
            })
        };
        pass(Vec::new(), &mut editor);
        let widgets = pass(Vec::new(), &mut editor);
        // Copied in by another program, as from the stock client.
        std::fs::create_dir_all(directory.path().join("decks"))?;
        std::fs::write(
            directory.path().join("decks").join("Copied.dck"),
            "NAME:Copied\n4 [M10:146] Lightning Bolt\n",
        )?;
        pass(Vec::new(), &mut editor);
        assert!(editor.saved_decks.is_empty(), "not read on every frame");
        // Saved decks is the toolbar's first button.
        let combo = widgets
            .iter()
            .copied()
            .filter(|rect| (20.0..200.0).contains(&rect.width()) && rect.height() < 60.0)
            .min_by(|a, b| {
                (a.top(), a.left())
                    .partial_cmp(&(b.top(), b.left()))
                    .unwrap()
            })
            .unwrap();
        let at = combo.center();
        let click = vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let listed = |editor: &Editor| -> Vec<String> {
            editor
                .saved_decks
                .iter()
                .map(|deck| deck.name.clone())
                .collect()
        };
        pass(click.clone(), &mut editor);
        pass(Vec::new(), &mut editor);
        assert_eq!(listed(&editor), ["Copied"]);
        // Left open a while, closed, a file copied in and opened again at once: read again
        // (Codex, review of 7b156df: the time it was last open kept it from reading).
        for _ in 0..30 {
            pass(Vec::new(), &mut editor);
        }
        pass(click.clone(), &mut editor);
        pass(Vec::new(), &mut editor);
        std::fs::write(
            directory.path().join("decks").join("Second.dck"),
            "NAME:Second\n4 [M10:146] Lightning Bolt\n",
        )?;
        pass(Vec::new(), &mut editor);
        assert_eq!(listed(&editor), ["Copied"], "not read while closed");
        pass(click.clone(), &mut editor);
        pass(Vec::new(), &mut editor);
        assert_eq!(listed(&editor), ["Copied", "Second"]);
        // Closed with Escape and opened again in the very next pass (Codex, review of 35a74d4).
        std::fs::write(
            directory.path().join("decks").join("Third.dck"),
            "NAME:Third\n4 [M10:146] Lightning Bolt\n",
        )?;
        pass(Vec::new(), &mut editor);
        assert_eq!(listed(&editor), ["Copied", "Second"], "not read while open");
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        pass(vec![escape(true), escape(false)], &mut editor);
        pass(click, &mut editor);
        assert_eq!(listed(&editor), ["Copied", "Second", "Third"]);
        Ok(())
    }

    #[test]
    fn deleting_the_open_deck_returns_to_my_decks_with_a_new_one() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let context = egui::Context::default();
        let deck =
            |name: &str| Deck::parse(&format!("NAME:{name}\n4 [M10:146] Lightning Bolt\n"), "");
        let (other, _) = store.save_deck(&deck("Burn")?, None)?;
        let mut editor = Editor::new(&store)?;
        editor.deck = deck("Elfball")?;
        editor.save(&store)?;
        let open = editor.deck.id.clone();
        editor.deck.name = "Elfball, changed".into();
        editor.dirty = true;
        // An error from before isn't shown as the delete's own (Fable, review of da4703f).
        editor
            .notice
            .set(("no cards found in this list".into(), true));
        editor.ask_delete(open.clone());
        assert!(editor.notice.get().is_none());
        let Some(Dialog::Delete { id, name }) = editor.dialog.take() else {
            panic!("Delete deck asks first");
        };
        assert_eq!(
            (id.as_str(), name.as_str()),
            (open.as_str(), "Elfball"),
            "named as saved"
        );
        editor.delete(&store, &context, &id, &name)?;
        assert!(!directory.path().join("decks").join(&open).exists());
        assert!(editor.wall, "back on My decks");
        assert!(!editor.dirty && editor.revision.is_none());
        assert_eq!(
            editor.deck.section(Zone::Main).total(),
            0,
            "a new deck open"
        );
        let left: Vec<&str> = editor
            .saved_decks
            .iter()
            .map(|deck| deck.id.as_str())
            .collect();
        assert_eq!(left, vec![other.as_str()]);
        assert_eq!(
            editor.take_deleted(),
            Some((open.clone(), "Elfball".to_owned()))
        );
        assert_eq!(editor.take_deleted(), None, "told once");
        // Another deck deleted from My decks leaves the open one as it is, changes and all.
        editor.deck = deck("Fresh")?;
        editor.dirty = true;
        editor.delete(&store, &context, &other, "Burn")?;
        assert_eq!(editor.deck.name, "Fresh");
        assert!(editor.dirty);
        assert!(editor.saved_decks.is_empty());
        editor.take_deleted();
        // A file gone though what was kept for it can't be forgotten is gone all the same,
        // with the error told (Codex, review of da4703f).
        let (tron, _) = store.save_deck(&deck("Tron")?, None)?;
        store.save_setting("deck-formats", &"unreadable")?;
        std::fs::remove_file(directory.path().join("decks").join(&tron))?;
        editor.delete(&store, &context, &tron, "Tron")?;
        assert!(matches!(
            editor.notice.get(),
            Some((message, true)) if message.starts_with("Tron deleted, but")
        ));
        assert_eq!(
            editor.take_deleted(),
            Some((tron.clone(), "Tron".to_owned()))
        );
        Ok(())
    }

    #[test]
    fn the_delete_dialog_deletes_only_on_delete_deck() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let (burn, _) = store.save_deck(
            &Deck::parse("NAME:Burn\n4 [M10:146] Lightning Bolt\n", "")?,
            None,
        )?;
        store.save_deck(
            &Deck::parse("NAME:Elves\n4 [M10:146] Lightning Bolt\n", "")?,
            None,
        )?;
        let file = directory.path().join("decks").join(&burn);
        let mut images = CardImages::new(directory.path().to_owned());
        let mut editor = Editor::new(&store)?;
        editor.apply_switch(
            Switch::Open(burn.clone()),
            &store,
            &egui::Context::default(),
        )?;
        editor.format = Some("Modern".into());
        editor.save_format(&store)?;
        // The deck to play (`lobby_ui`'s setting).
        store.save_setting("play-deck", &Some(&burn))?;
        // The open deck with changes not saved, and My decks showing.
        editor.deck.name = "Burn, changed".into();
        editor.dirty = true;
        editor.wall = true;
        let kept = |editor: &Editor| -> Result<()> {
            assert!(file.is_file(), "the file stays");
            assert_eq!(editor.deck.id, burn, "the deck stays open");
            assert_eq!(editor.deck.name, "Burn, changed", "with its changes");
            assert!(editor.dirty && editor.wall, "on My decks still");
            assert_eq!(deck_format(&store, &editor.deck).as_deref(), Some("Modern"));
            assert_eq!(
                store
                    .setting::<Option<String>>("play-deck")?
                    .flatten()
                    .as_deref(),
                Some(burn.as_str())
            );
            assert_eq!(editor.deleted, None, "nothing for the lobby to forget");
            Ok(())
        };
        let context = egui::Context::default();
        theme::apply(&context, &full_motion());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
        // My decks under the dialog, as on screen.
        let mut pass = |events: Vec<egui::Event>, editor: &mut Editor| {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        editor.deck_wall(ui, &store, &mut images);
                    });
                    editor.show_dialog(ctx, &store, &mut images);
                },
            );
            context.viewport(|viewport| {
                viewport
                    .prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(layer, widgets)| {
                        widgets
                            .iter()
                            .filter(|widget| widget.sense.senses_click())
                            .map(move |widget| (layer.order, widget.rect))
                    })
                    .collect::<Vec<_>>()
            })
        };
        // The dialog's buttons, left to right: its last row.
        let buttons = |widgets: &[(egui::Order, egui::Rect)]| {
            let mut buttons: Vec<egui::Rect> = widgets
                .iter()
                .filter(|(order, rect)| *order == egui::Order::Foreground && rect.height() < 60.0)
                .map(|(_, rect)| *rect)
                .collect();
            let last = buttons.iter().map(|rect| rect.top()).fold(0.0, f32::max);
            buttons.retain(|rect| rect.top() == last);
            buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
            buttons.dedup();
            buttons
        };
        let click = |at: egui::Pos2| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        pass(Vec::new(), &mut editor);
        let wall = pass(Vec::new(), &mut editor);
        // The Elves box, the last of the three, under where the backdrop is clicked.
        let elves = wall
            .iter()
            .map(|(_, rect)| *rect)
            .filter(|rect| {
                rect.width() > 40.0
                    && (rect.height() - rect.width() * crate::board::CARD_ASPECT).abs() < 0.5
            })
            .max_by(|a, b| a.left().total_cmp(&b.left()))
            .unwrap();
        // Escape, Cancel, and a click on the backdrop over another deck's box each close it,
        // with everything kept and nothing under it clicked (Codex, review of 7b156df).
        editor.ask_delete(burn.clone());
        pass(Vec::new(), &mut editor);
        pass(vec![escape(true), escape(false)], &mut editor);
        assert!(editor.dialog.is_none(), "Escape closes it");
        kept(&editor)?;
        editor.ask_delete(burn.clone());
        pass(Vec::new(), &mut editor);
        let shown = buttons(&pass(Vec::new(), &mut editor));
        assert_eq!(shown.len(), 2, "Delete deck and Cancel: {shown:?}");
        pass(click(shown[1].center()), &mut editor);
        assert!(editor.dialog.is_none(), "Cancel closes it");
        kept(&editor)?;
        editor.ask_delete(burn.clone());
        pass(Vec::new(), &mut editor);
        let shown = buttons(&pass(Vec::new(), &mut editor));
        assert!(!shown.iter().any(|rect| rect.contains(elves.center())));
        pass(click(elves.center()), &mut editor);
        pass(Vec::new(), &mut editor);
        assert!(editor.dialog.is_none(), "the backdrop closes it");
        kept(&editor)?;
        // Waiting, it stays open; Delete deck deletes.
        editor.ask_delete(burn.clone());
        pass(Vec::new(), &mut editor);
        let shown = buttons(&pass(Vec::new(), &mut editor));
        assert!(
            matches!(editor.dialog, Some(Dialog::Delete { .. })),
            "still asking"
        );
        pass(click(shown[0].center()), &mut editor);
        assert!(editor.dialog.is_none());
        assert!(!file.exists(), "deleted");
        assert!(editor.wall, "back on My decks");
        assert_ne!(editor.deck.id, burn, "a new deck open");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_deck_file_that_cant_be_removed_stays_with_the_error() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let context = egui::Context::default();
        let (burn, _) = store.save_deck(
            &Deck::parse("NAME:Burn\n4 [M10:146] Lightning Bolt\n", "")?,
            None,
        )?;
        let mut editor = Editor::new(&store)?;
        editor.wall = false;
        let decks = directory.path().join("decks");
        std::fs::set_permissions(&decks, std::fs::Permissions::from_mode(0o555))?;
        let deleted = editor.delete(&store, &context, &burn, "Burn");
        std::fs::set_permissions(&decks, std::fs::Permissions::from_mode(0o755))?;
        if decks.join(&burn).exists() {
            assert!(deleted.is_err());
            assert!(!editor.wall, "nothing deleted, so nothing changes");
            assert_eq!(editor.take_deleted(), None);
            assert_eq!(editor.saved_decks.len(), 1);
        } else {
            // Run as root (as in a CI container), which removes it anyway.
            deleted?;
            assert_eq!(editor.take_deleted(), Some((burn.clone(), "Burn".into())));
        }
        // A deck open from a folder since replaced by a link: refused, and not counted as
        // deleted though the list leaves it out (Fable, review of 7b156df).
        let outside = tempfile::tempdir()?;
        let sentinel = outside.path().join("Sentinel.dck");
        std::fs::write(&sentinel, "NAME:Sentinel\n4 [M10:146] Lightning Bolt\n")?;
        std::os::unix::fs::symlink(outside.path(), decks.join("linked"))?;
        editor.wall = false;
        editor.deck = Deck::parse("NAME:Sentinel\n4 [M10:146] Lightning Bolt\n", "")?;
        editor.deck.id = "linked/Sentinel.dck".into();
        editor.revision = Some(1);
        assert!(
            editor
                .delete(&store, &context, "linked/Sentinel.dck", "Sentinel")
                .is_err()
        );
        assert!(sentinel.is_file());
        assert!(
            !editor.wall && editor.revision.is_some(),
            "the deck stays open"
        );
        assert_eq!(editor.take_deleted(), None);
        Ok(())
    }

    #[test]
    fn a_pointed_deck_box_offers_edit_and_delete() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        // Enough decks after Burn and Elves that the narrowest wall scrolls, its scroll bar
        // taking room from the boxes.
        let names = ["Burn".to_owned(), "Elves".to_owned()]
            .into_iter()
            .chain((1..=30).map(|number| format!("Zoo {number:02}")));
        for name in names {
            let mut deck = Deck::parse("4 [M10:146] Lightning Bolt\n", "")?;
            deck.name = name;
            store.save_deck(&deck, None)?;
        }
        let mut images = CardImages::new(directory.path().to_owned());
        // Decks' panel wide enough for big boxes, one so narrow its four boxes are under 90
        // points wide (Codex, review of da4703f), and the narrowest there is: 310 points, a
        // window 760 wide beside the catalogue at its widest, 450 (Codex, review of 35a74d4);
        // with the viewer's margins and the client's own theme.
        for wide in [900.0, 400.0, 310.0] {
            let mut editor = Editor::new(&store)?;
            editor.deck = new_deck();
            editor.revision = None;
            editor.wall = true;
            let context = egui::Context::default();
            theme::apply(&context, &full_motion());
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(wide, 700.0));
            let mut pass = |events: Vec<egui::Event>, editor: &mut Editor| {
                let output = context.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::new().inner_margin(egui::Margin::same(22)))
                            .show(ctx, |ui| {
                                editor.deck_wall(ui, &store, &mut images);
                            });
                    },
                );
                let widgets = context.viewport(|viewport| {
                    viewport
                        .prev_pass
                        .widgets
                        .layers()
                        // Tooltips come and go on top, over the layout.
                        .filter(|(layer, _)| layer.order != egui::Order::Tooltip)
                        .flat_map(|(_, widgets)| {
                            widgets.iter().map(|widget| (widget.id, widget.rect))
                        })
                        .collect::<Vec<_>>()
                });
                // Where an action's label shows, by the place it is painted.
                let shown: Vec<(egui::Pos2, String)> = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text)
                            if text.opacity_factor > 0.0
                                && ["Edit", "Delete"]
                                    .iter()
                                    .any(|label| text.galley.text().starts_with(label)) =>
                        {
                            // A label cut short reads as such.
                            let mut label = text.galley.text().to_owned();
                            if text.galley.elided {
                                label.push('…');
                            }
                            Some((text.pos, label))
                        }
                        _ => None,
                    })
                    .collect();
                (widgets, shown)
            };
            let boxes = |widgets: &[(egui::Id, egui::Rect)]| -> Vec<egui::Rect> {
                widgets
                    .iter()
                    .map(|(_, rect)| *rect)
                    .filter(|rect| {
                        rect.width() > 40.0
                            && (rect.height() - rect.width() * crate::board::CARD_ASPECT).abs()
                                < 0.5
                    })
                    .collect()
            };
            for _ in 0..2 {
                pass(Vec::new(), &mut editor);
            }
            // The pointer on the wall between Elves and the next box first: the scroll bar
            // widens with the pointer on the wall, narrowing the boxes a little, whatever the
            // buttons do.
            let (first, _) = pass(Vec::new(), &mut editor);
            let gap = boxes(&first)[2].right_center() + egui::vec2(7.0, 0.0);
            pass(vec![egui::Event::PointerMoved(gap)], &mut editor);
            for _ in 0..60 {
                pass(Vec::new(), &mut editor);
            }
            let (before, none) = pass(Vec::new(), &mut editor);
            assert!(none.is_empty(), "no box pointed at shows its actions");
            let rects: Vec<egui::Rect> = before.iter().map(|(_, rect)| *rect).collect();
            let boxes = boxes(&before);
            assert!(boxes.len() >= 3, "the new deck's box, Burn's and Elves'");
            let elves = boxes[2];
            assert!(!elves.contains(gap), "the pointer beside it");
            if wide < 500.0 {
                assert!(elves.width() < 90.0, "a narrow box: {elves:?}");
            }
            if wide < 350.0 {
                assert!(elves.width() < 55.0, "the narrowest box: {elves:?}");
            }
            let mut buttons: Vec<egui::Rect> = rects
                .iter()
                .copied()
                .filter(|rect| elves.contains_rect(*rect) && *rect != elves)
                .collect();
            // A button and the place it was put in share a rect.
            buttons.dedup();
            assert_eq!(buttons.len(), 2, "Edit deck and Delete deck: {buttons:?}");
            let (highest, lowest) = if buttons[0].top() < buttons[1].top() {
                (buttons[0], buttons[1])
            } else {
                (buttons[1], buttons[0])
            };
            assert!(
                !highest.intersects(lowest) && highest.bottom() < lowest.top(),
                "apart: {buttons:?}"
            );
            assert!(
                lowest.bottom() <= elves.bottom() - 9.0,
                "on the picture: {lowest:?}"
            );
            assert!(
                elves.contains_rect(highest) && highest.left() >= elves.left() + 1.0,
                "inside it: {highest:?} in {elves:?}"
            );
            let pointed = vec![egui::Event::PointerMoved(elves.center())];
            pass(pointed, &mut editor);
            let (after, shown) = pass(Vec::new(), &mut editor);
            let labels: Vec<&str> = shown.iter().map(|(_, label)| label.as_str()).collect();
            if wide > 500.0 {
                assert_eq!(labels, ["Edit deck", "Delete deck"]);
            } else {
                assert_eq!(labels, ["Edit", "Delete"], "shorter, not cut short");
            }
            assert!(
                shown.iter().all(|(at, _)| elves.contains(*at)),
                "on its box: {shown:?}"
            );
            // Every widget stays where it was (the scroll bar, thin and tall, still widening as it
            // animates, left out).
            let moved: Vec<_> = before
                .iter()
                .filter(|(_, rect)| !(rect.width() < 10.0 && rect.height() > 100.0))
                .filter(|widget| !after.contains(widget))
                .collect();
            assert!(moved.is_empty(), "nothing moved for them: {moved:?}");
            let gone = vec![egui::Event::PointerGone];
            pass(gone.clone(), &mut editor);
            assert!(pass(Vec::new(), &mut editor).1.is_empty(), "hidden again");
            // The keyboard reaches them: with Delete deck focused they show, and Enter asks.
            let (delete_id, _) = *before
                .iter()
                .rev()
                .find(|(_, rect)| *rect == lowest)
                .unwrap();
            let key = |key, pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            // Tab, as you would, until Delete deck has the focus (Codex, review of 7b156df:
            // not by asking egui for it).
            let mut tabs = 0;
            while context.memory(|memory| memory.focused()) != Some(delete_id) {
                tabs += 1;
                assert!(tabs < 30, "Tab never reaches Delete deck");
                pass(
                    vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)],
                    &mut editor,
                );
            }
            pass(Vec::new(), &mut editor);
            let (_, shown) = pass(Vec::new(), &mut editor);
            assert_eq!(shown.len(), 2, "shown while focused: {shown:?}");
            pass(
                vec![key(egui::Key::Enter, true), key(egui::Key::Enter, false)],
                &mut editor,
            );
            assert!(matches!(editor.dialog.take(), Some(Dialog::Delete { .. })));
            context.memory_mut(|memory| memory.surrender_focus(delete_id));
            pass(Vec::new(), &mut editor);
            // A click arriving with the pointer, before the box was ever pointed at, finds
            // the button there rather than the picture under it.
            let click = |at: egui::Pos2| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            pass(gone, &mut editor);
            pass(click(lowest.center()), &mut editor);
            let Some(Dialog::Delete { id, name }) = editor.dialog.take() else {
                panic!("Delete deck asks first");
            };
            assert_eq!((id.as_str(), name.as_str()), ("Elves.dck", "Elves"));
            assert!(editor.wall, "still on My decks while it asks");
            pass(click(highest.center()), &mut editor);
            assert!(!editor.wall, "Edit deck opens the deck");
            assert_eq!(editor.deck.id, "Elves.dck");
        }
        Ok(())
    }

    #[test]
    fn a_popular_deck_waiting_on_unsaved_changes_leaves_the_open_decks_format() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        // A catalogue to resolve the list from; cards it lacks are only listed.
        let face = crate::catalogue::Face {
            name: "Mountain".into(),
            ..crate::catalogue::Face::default()
        };
        store.insert_test_printing("mountain", "Mountain", "M10", "242", &[face])?;
        let context = egui::Context::default();
        let mut editor = Editor::new(&store)?;
        // A deck with a card: a blank one takes the popular deck without asking.
        editor.deck = Deck::parse("1 [M10:242] Mountain\n", "Mine")?;
        editor.format = Some("Pauper".into());
        editor.save_format(&store)?;
        let open = editor.deck.id.clone();
        editor.dirty = true;
        let popular = popular_decks::all();
        let index = popular
            .decks
            .iter()
            .position(|deck| {
                deck.format != "Pauper" && FORMATS.iter().any(|f| f.name == deck.format)
            })
            .expect("a popular deck in a checked format");
        editor.open_popular(&store, &context, index)?;
        assert!(matches!(editor.dialog, Some(Dialog::Unsaved(_))));
        let formats: HashMap<String, String> = store.setting(DECK_FORMATS)?.unwrap_or_default();
        assert_eq!(formats.get(&open).map(String::as_str), Some("Pauper"));
        // Kept, the switch opens the popular deck in its own format.
        let Some(Dialog::Unsaved(action)) = editor.dialog.take() else {
            unreachable!()
        };
        editor.apply_switch(action, &store, &context)?;
        assert_eq!(
            editor.format.as_deref(),
            Some(popular.decks[index].format.as_str())
        );
        Ok(())
    }

    #[test]
    fn a_decks_layout_opens_in_the_grids_and_is_written_back() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let context = egui::Context::default();
        let mut editor = Editor::new(&store)?;
        // As the stock editor writes it: the bolts after the forests, the card size 70.
        let main = "(1,2)(NONE,false,70)|([M10:246],[M10:246])([M10:146],[M10:146])";
        let deck = Deck::parse(
            &format!(
                "2 [M10:146] Lightning Bolt\n2 [M10:246] Forest\nSB: 1 [ELD:115] Giant\n\
                 LAYOUT MAIN:{main}\nLAYOUT SIDEBOARD:(1,1)(NONE,false,50)|([ELD:115])\n"
            ),
            "",
        )?;
        editor.switch(
            Switch::Imported(deck, (String::new(), false), Vec::new()),
            &store,
            &context,
        );
        let written = editor.deck_for_export(&store);
        assert_eq!(written.section(Zone::Main).layout(), Some(main));
        assert_eq!(editor.grids.main.sort, deck_grid::GridSort::None);
        assert_eq!(editor.grids.main.card_size, 70);
        // A copy moved to the sideboard and one hidden there still go in the file's layout.
        let first = editor.grids.main.cards().next().map(|card| card.id);
        let moved = editor
            .grids
            .main
            .take(&first.into_iter().collect::<Vec<_>>());
        editor.grid_actions(vec![(Role::Main, GridAction::Move(moved))], &store);
        let taken: Vec<u64> = editor
            .grids
            .side
            .cards()
            .take(1)
            .map(|card| card.id)
            .collect();
        let hidden = editor.grids.side.take(&taken);
        editor.grid_actions(vec![(Role::Sideboard, GridAction::Hide(hidden))], &store);
        assert_eq!(editor.grids.side.len(), 1, "one copy hidden");
        let written = editor.deck_for_export(&store);
        assert_eq!(written.section(Zone::Main).total(), 3);
        assert_eq!(written.section(Zone::Sideboard).total(), 2);
        let side = written
            .section(Zone::Sideboard)
            .layout()
            .unwrap_or_default();
        assert_eq!(side.matches('[').count(), 2, "{side}");
        Ok(())
    }

    #[test]
    fn a_test_hand_deals_seven_and_mulligans_the_london_way() {
        let deck = Deck::parse(
            "NAME:Test\n20 [M21:263] Island\n20 [M21:59] Opt\nSB: 2 [M21:1] Spare\n",
            "test",
        )
        .unwrap();
        let mut hand = TestHand::new(&deck);
        assert_eq!(hand.hand.len(), 7);
        assert_eq!(hand.library.len(), 33, "the sideboard stays out");
        assert!(hand.hand.iter().all(|card| card.quantity == 1));
        hand.draw();
        assert_eq!((hand.hand.len(), hand.library.len()), (8, 32));
        hand.deal(&deck, 2);
        assert_eq!(hand.hand.len(), 7, "a mulligan deals seven again");
        assert_eq!(hand.to_bottom, 2, "and puts two on the bottom");
        assert_eq!(hand.library.len(), 33);
    }
}
