//! The stock deck editor's card grid (`DragCardGrid`): each copy of a card as a picture in
//! stacks, the stacks in columns and rows, sorted by one of stock's seven sorts with creatures
//! in a first row if chosen. Cards are selected by a click, Shift-click, a dragged box or a
//! stack's count label, dragged to another place, stack or column, or onto the other grid, and
//! the arrangement is written to the deck file as the stock `LAYOUT` lines.

use crate::theme::CardPopup;
use crate::theme::ShowScroll;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use eframe::egui::{self, Pos2, Rect, RichText, vec2};

use anyhow::Result;

use crate::card_sort::{CARD_TYPES, SortFacts, colour_symbols};
use crate::catalogue::Store;
use crate::deck::{Deck, Zone};
use crate::theme;

/// The stock grid sorts, in the stock order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GridSort {
    None,
    CardType,
    #[default]
    ManaValue,
    Colour,
    ColourIdentity,
    Rarity,
    EdhPower,
}

impl GridSort {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::CardType,
        Self::ManaValue,
        Self::Colour,
        Self::ColourIdentity,
        Self::Rarity,
        Self::EdhPower,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Self::None => "No Sort",
            Self::CardType => "Card Type",
            Self::ManaValue => "Mana Value",
            Self::Colour => "Color",
            Self::ColourIdentity => "Color Identity",
            Self::Rarity => "Rarity",
            Self::EdhPower => "EDH Power Level",
        }
    }

    /// The name stock's layout line gives the sort.
    pub fn stock(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::CardType => "CARD_TYPE",
            Self::ManaValue => "CMC",
            Self::Colour => "COLOR",
            Self::ColourIdentity => "COLOR_IDENTITY",
            Self::Rarity => "RARITY",
            Self::EdhPower => "EDH_POWER_LEVEL",
        }
    }

    pub fn of_stock(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sort| sort.stock() == name)
    }

    /// Stock's comparator for the sort.
    pub fn compare(self, a: &SortFacts, b: &SortFacts) -> Ordering {
        match self {
            Self::None => Ordering::Equal,
            // CardViewCardTypeComparator compares the type lists as text, "[Artifact, Creature]".
            Self::CardType => {
                format!("[{}]", a.types().join(", ")).cmp(&format!("[{}]", b.types().join(", ")))
            }
            Self::ManaValue => a.mana_value.cmp(&b.mana_value),
            Self::Colour => a.colour_key().cmp(&b.colour_key()),
            Self::ColourIdentity => a.identity_hash().cmp(&b.identity_hash()),
            Self::Rarity => a.rarity().1.cmp(&b.rarity().1),
            Self::EdhPower => a.edh_power().cmp(&b.edh_power()),
        }
    }

    /// Stock's name for a stack under the sort (`getCategoryName`); none under No Sort.
    pub fn category(self, card: &SortFacts) -> String {
        match self {
            Self::None => String::new(),
            Self::CardType => card.types().join(", "),
            Self::ManaValue => format!("CMC: {}", card.mana_value),
            Self::Colour => colour_symbols(&card.colours),
            Self::ColourIdentity => colour_symbols(&card.identity),
            Self::Rarity => card.rarity().0.to_owned(),
            Self::EdhPower => format!("EDH: {}", card.edh_power()),
        }
    }
}

/// Which of the deck editor's grids: the main deck's or the sideboard's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Main,
    Sideboard,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "Main deck",
            Self::Sideboard => "Sideboard/commander",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Main => Self::Sideboard,
            Self::Sideboard => Self::Main,
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// One copy of a card in a grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridCard {
    pub id: u64,
    pub set: String,
    pub number: String,
    pub name: String,
}

impl GridCard {
    pub fn new(set: &str, number: &str, name: &str) -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, AtomicOrdering::Relaxed),
            set: set.to_owned(),
            number: number.to_owned(),
            name: name.to_owned(),
        }
    }

    /// The printing, as the facts are kept by.
    pub fn key(&self) -> (String, String) {
        printing_key(&self.set, &self.number)
    }

    /// A stand-in for a card taken out while others are put in place, as stock nulls it.
    fn gap() -> Self {
        Self {
            id: 0,
            set: String::new(),
            number: String::new(),
            name: String::new(),
        }
    }

    fn is_gap(&self) -> bool {
        self.id == 0
    }
}

pub fn printing_key(set: &str, number: &str) -> (String, String) {
    (set.to_lowercase(), number.to_owned())
}

pub type Facts = HashMap<(String, String), SortFacts>;

fn facts_of<'a>(facts: &'a Facts, card: &GridCard, empty: &'a SortFacts) -> &'a SortFacts {
    facts.get(&card.key()).unwrap_or(empty)
}

/// Where dragged cards go: a new column before `col` in `row`, or a place in a stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAt {
    Column {
        row: usize,
        col: usize,
    },
    Stack {
        row: usize,
        col: usize,
        index: usize,
    },
}

/// What a frame of the grid asks the editor to do to the deck.
#[derive(Debug)]
pub enum GridAction {
    /// A selection began here, so the other grid lets go of its own.
    Selected,
    /// These copies were taken out of the grid; take them out of the deck.
    Delete(Vec<GridCard>),
    /// These copies were taken out of the grid; move them to the other grid.
    Move(Vec<GridCard>),
    /// The other grid's selected copies were dropped here.
    Received {
        ids: Vec<u64>,
        at: DropAt,
    },
    /// A printing from the catalogue was dropped here.
    AddPrinting {
        printing: crate::catalogue::Printing,
        at: DropAt,
    },
    /// These copies were added beside their originals; add them to the deck.
    Duplicate(Vec<GridCard>),
    /// Hide these copies: from the main deck they also move to the sideboard.
    Hide(Vec<GridCard>),
    ShowAll,
    Analyse,
    Bling,
    OldVersion,
    Cover(GridCard),
    /// The sort or the creatures row changed in the sort popup, which stock remembers.
    SortChosen,
    /// The cards were moved within the grid or resized: the deck is the same, its layout
    /// lines not.
    Rearranged,
}

/// The pictures and the hover text, drawn by the editor that knows the cards.
pub trait GridPainter {
    fn picture(&mut self, ui: &egui::Ui, rect: Rect, card: &GridCard);
    fn preview(&mut self, ui: &mut egui::Ui, card: &GridCard);
}

/// Stock's Select By choices.
#[derive(Clone, Debug, Default)]
struct SelectBy {
    types: HashSet<&'static str>,
    multiples: bool,
    text: String,
}

struct Band {
    start: Pos2,
    keep: HashSet<u64>,
    end: Pos2,
}

/// The payload of cards dragged from a grid.
#[derive(Clone, Debug)]
pub struct GridDrag {
    pub from: Role,
    pub ids: Vec<u64>,
    /// The first card's printing, drawn under the pointer.
    pub first: GridCard,
}

/// Stock's base card width at the middle of the size slider.
const BASE_WIDTH: f32 = 118.0;

type Rows = Vec<Vec<Vec<GridCard>>>;

pub struct Grid {
    role: Role,
    /// Rows of columns of stacks; every row has the same columns.
    rows: Rows,
    /// While searching, the visible stacks share their copy IDs with this
    /// full layout. Filtering must not remove or re-sort hand-placed cards.
    unfiltered: Option<Rows>,
    pub sort: GridSort,
    pub separate_creatures: bool,
    /// Stock's card size slider, 0 to 100 (50 is the base size).
    pub card_size: u8,
    selected: HashSet<u64>,
    band: Option<Band>,
    select_by: SelectBy,
    /// The card right-clicked for the menu, or none for the empty area.
    menu_target: Option<u64>,
}

/// The grid's measures at its card size.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    width: f32,
    height: f32,
    /// How much of a card shows above the next in a stack (stock `getCardTopHeight`).
    strip: f32,
    pad: f32,
    label: f32,
}

impl Geometry {
    fn of(card_size: u8) -> Self {
        let scale = 2f32.powf((f32::from(card_size.min(100)) - 50.0) / 50.0);
        let width = BASE_WIDTH * scale * crate::sizes::factor(crate::sizes::Area::EditorCards);
        Self {
            width,
            height: width * crate::board::CARD_ASPECT,
            strip: (width * 0.2).max(12.0),
            pad: (12.0 * scale).max(12.0),
            label: 30.0,
        }
    }
}

impl Grid {
    pub fn new(role: Role, sort: GridSort, separate_creatures: bool) -> Self {
        Self {
            role,
            rows: Vec::new(),
            unfiltered: None,
            sort,
            separate_creatures,
            card_size: 50,
            selected: HashSet::new(),
            band: None,
            select_by: SelectBy::default(),
            menu_target: None,
        }
    }

    /// Every copy, row by row, column by column, down each stack.
    pub fn cards(&self) -> impl Iterator<Item = &GridCard> {
        self.rows.iter().flatten().flatten()
    }

    pub fn len(&self) -> usize {
        self.cards().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected(&self) -> Vec<GridCard> {
        self.cards()
            .filter(|card| self.selected.contains(&card.id))
            .cloned()
            .collect()
    }

    pub fn deselect_all(&mut self) {
        self.selected.clear();
    }

    fn columns(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    /// Stock `sortIntoGrid`: a copy goes beside the one it duplicates, or into the first
    /// column it doesn't sort after, a new column when it sorts before that column's cards.
    fn sort_into(&mut self, card: GridCard, duplicated_from: Option<u64>, facts: &Facts) {
        if let Some(original) = duplicated_from {
            for stack in self.rows.iter_mut().flatten() {
                if let Some(index) = stack.iter().position(|known| known.id == original) {
                    stack.insert(index, card);
                    return;
                }
            }
        }
        if self.rows.is_empty() {
            self.rows.push(Vec::new());
        }
        let empty = SortFacts::default();
        let target = if self.separate_creatures {
            if self.rows.len() < 2 {
                let columns = self.rows[0].len();
                self.rows.insert(1, vec![Vec::new(); columns]);
            }
            // Stock: a first row holding anything but creatures moves down to the second.
            let first_all_creatures = self.rows[0].iter().all(|stack| {
                stack
                    .iter()
                    .all(|known| facts_of(facts, known, &empty).is_creature())
            });
            if !first_all_creatures {
                let first = std::mem::take(&mut self.rows[0]);
                for stack in first {
                    if !stack.is_empty() {
                        self.rows[1].push(stack);
                    }
                }
                let columns = self.rows[1].len();
                self.rows[0] = vec![Vec::new(); columns];
            }
            usize::from(!facts_of(facts, &card, &empty).is_creature())
        } else {
            0
        };
        let new = facts_of(facts, &card, &empty).clone();
        for column in 0..self.rows[target].len() {
            let Some(sample) = self
                .rows
                .iter()
                .find_map(|row| row.get(column).and_then(|stack| stack.first()))
            else {
                continue;
            };
            let order = self.sort.compare(&new, facts_of(facts, sample, &empty));
            if order != Ordering::Greater {
                if order == Ordering::Less {
                    for row in &mut self.rows {
                        row.insert(column, Vec::new());
                    }
                }
                self.rows[target][column].push(card);
                return;
            }
        }
        for row in &mut self.rows {
            row.push(Vec::new());
        }
        if let Some(stack) = self.rows[target].last_mut() {
            stack.push(card);
        }
    }

    /// Stock `trimGrid`: gaps, empty rows and empty columns go.
    fn trim(&mut self) {
        for stack in self.rows.iter_mut().flatten() {
            stack.retain(|card| !card.is_gap());
        }
        self.rows
            .retain(|row| row.iter().any(|stack| !stack.is_empty()));
        let mut column = 0;
        while column < self.columns() {
            if self.rows.iter().all(|row| row[column].is_empty()) {
                for row in &mut self.rows {
                    row.remove(column);
                }
            } else {
                column += 1;
            }
        }
    }

    fn clear_search(&mut self) {
        if let Some(full) = self.unfiltered.take() {
            self.rows = full;
            // Taking a visible copy can have emptied a column.
            self.trim();
        }
    }

    fn search(&mut self, query: &str) {
        if query.is_empty() {
            return;
        }
        let full = self.rows.clone();
        for stack in self.rows.iter_mut().flatten() {
            stack.retain(|card| {
                crate::deck::matches_query(&card.name, &card.set, &card.number, query)
            });
        }
        self.trim();
        let visible: HashSet<_> = self.cards().map(|card| card.id).collect();
        self.selected.retain(|id| visible.contains(id));
        self.unfiltered = Some(full);
    }

    /// Translate a drop in the search results to the original row, column
    /// and stack slot. The next visible copy anchors an insertion before it.
    fn full_drop(&self, at: DropAt) -> DropAt {
        let Some(full) = &self.unfiltered else {
            return at;
        };
        let visible: HashSet<_> = self.cards().map(|card| card.id).collect();
        let shown = |c: &GridCard| visible.contains(&c.id);
        let (row, col) = match at {
            DropAt::Column { row, col } | DropAt::Stack { row, col, .. } => (row, col),
        };
        let row = (0..full.len())
            .filter(|&r| full[r].iter().flatten().any(shown))
            .nth(row)
            .unwrap_or(full.len());
        let width = full.first().map_or(0, Vec::len);
        let col = (0..width)
            .filter(|&c| full.iter().any(|r| r[c].iter().any(shown)))
            .nth(col)
            .unwrap_or(width);
        match at {
            DropAt::Column { .. } => DropAt::Column { row, col },
            DropAt::Stack { index, .. } => {
                let index = full.get(row).and_then(|r| r.get(col)).map_or(0, |stack| {
                    (0..stack.len())
                        .filter(|&i| shown(&stack[i]))
                        .nth(index)
                        .unwrap_or(stack.len())
                });
                DropAt::Stack { row, col, index }
            }
        }
    }

    /// Stock `resort`: every copy again in name order into the grid under the current sort,
    /// and nothing selected.
    pub fn resort(&mut self, facts: &Facts) {
        self.clear_search();
        let mut all: Vec<GridCard> = self.rows.drain(..).flatten().flatten().collect();
        all.retain(|card| !card.is_gap());
        all.sort_by(|a, b| a.name.cmp(&b.name));
        for card in all {
            self.sort_into(card, None, facts);
        }
        self.trim();
        self.selected.clear();
    }

    /// The grid follows the deck: copies the deck no longer has go (the last ones), and new
    /// ones are sorted in, as stock's `setCards` does without a layout.
    pub fn sync(&mut self, wanted: &[(String, String, String, u16)], facts: &Facts) {
        let mut want: HashMap<(String, String), (u16, &str, &str, &str)> = HashMap::new();
        let mut order = Vec::new();
        for (set, number, name, count) in wanted {
            let key = printing_key(set, number);
            let slot = want.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                (0, set.as_str(), number.as_str(), name.as_str())
            });
            slot.0 += count;
        }
        let mut have: HashMap<(String, String), u16> = HashMap::new();
        for card in self.cards() {
            *have.entry(card.key()).or_default() += 1;
        }
        let mut changed = false;
        // Too many: take the last copies out.
        for (key, count) in &have {
            let keep = want.get(key).map_or(0, |slot| slot.0);
            let mut extra = count.saturating_sub(keep);
            if extra == 0 {
                continue;
            }
            changed = true;
            for stack in self.rows.iter_mut().flatten().rev() {
                for index in (0..stack.len()).rev() {
                    if extra > 0 && stack[index].key() == *key {
                        self.selected.remove(&stack[index].id);
                        stack.remove(index);
                        extra -= 1;
                    }
                }
            }
        }
        for key in order {
            let (count, set, number, name) = want[&key];
            let missing = count.saturating_sub(have.get(&key).copied().unwrap_or(0));
            for _ in 0..missing {
                changed = true;
                self.sort_into(GridCard::new(set, number, name), None, facts);
            }
        }
        if changed {
            self.trim();
        }
    }

    /// The grid from a stock layout line, or sorted when there is none: the line's settings
    /// (sort, creatures row, card size) are taken up, and copies it doesn't place are sorted
    /// in, as stock `setCards` does with a layout.
    pub fn load(
        &mut self,
        layout: Option<&str>,
        wanted: &[(String, String, String, u16)],
        facts: &Facts,
    ) {
        self.rows.clear();
        self.selected.clear();
        self.band = None;
        let mut copies: Vec<GridCard> = wanted
            .iter()
            .flat_map(|(set, number, name, count)| {
                (0..*count).map(move |_| GridCard::new(set, number, name))
            })
            .collect();
        if let Some(parsed) = layout.and_then(parse_layout) {
            if let Some(sort) = GridSort::of_stock(&parsed.sort) {
                self.sort = sort;
            }
            self.separate_creatures = parsed.separate_creatures;
            self.card_size = parsed.card_size;
            for row in parsed.stacks {
                let mut grid_row = Vec::new();
                for stack in row {
                    let mut grid_stack = Vec::new();
                    for (set, number) in stack {
                        let key = printing_key(&set, &number);
                        if let Some(index) = copies.iter().position(|card| card.key() == key) {
                            grid_stack.push(copies.remove(index));
                        }
                    }
                    grid_row.push(grid_stack);
                }
                self.rows.push(grid_row);
            }
            let columns = self.rows.iter().map(Vec::len).max().unwrap_or(0);
            for row in &mut self.rows {
                row.resize_with(columns, Vec::new);
            }
            copies.sort_by(|a, b| a.name.cmp(&b.name));
            for orphan in copies {
                self.sort_into(orphan, None, facts);
            }
            self.trim();
        } else {
            for card in copies {
                self.sort_into(card, None, facts);
            }
            self.resort(facts);
        }
    }

    /// The stock layout line for the grid, as `XmageDeckExporter.writeCardLayout` writes it.
    pub fn layout_line(&self) -> String {
        let mut line = format!(
            "({},{})({},{},{})|",
            self.rows.len(),
            self.columns(),
            self.sort.stock(),
            self.separate_creatures,
            self.card_size
        );
        for stack in self.rows.iter().flatten() {
            line.push('(');
            let copies: Vec<String> = stack
                .iter()
                .map(|card| format!("[{}:{}]", card.set, card.number))
                .collect();
            line.push_str(&copies.join(","));
            line.push(')');
        }
        line
    }

    /// Takes these copies out, as stock nulls them before trimming.
    pub fn take(&mut self, ids: &[u64]) -> Vec<GridCard> {
        let mut taken = Vec::new();
        for id in ids {
            for stack in self.rows.iter_mut().flatten() {
                if let Some(index) = stack.iter().position(|card| card.id == *id) {
                    taken.push(stack.remove(index));
                    break;
                }
            }
            self.selected.remove(id);
        }
        if let Some(full) = &mut self.unfiltered {
            for stack in full.iter_mut().flatten() {
                stack.retain(|c| !taken.iter().any(|removed| removed.id == c.id));
            }
        }
        self.trim();
        taken
    }

    /// Puts copies where they were dropped (stock `dragCardDrop`), selected; copies of this
    /// grid in `moving` leave their old places at the same time.
    pub fn place(&mut self, cards: Vec<GridCard>, at: DropAt, moving: bool) {
        let at = self.full_drop(at);
        self.clear_search();
        if moving {
            let ids: HashSet<u64> = cards.iter().map(|card| card.id).collect();
            for stack in self.rows.iter_mut().flatten() {
                for card in stack.iter_mut() {
                    if ids.contains(&card.id) {
                        *card = GridCard::gap();
                    }
                }
            }
        }
        let columns = self.columns();
        let add_row = |rows: &mut Vec<Vec<Vec<GridCard>>>, row: usize| {
            if row >= rows.len() {
                rows.push(vec![Vec::new(); columns]);
            }
        };
        self.selected.clear();
        self.selected.extend(cards.iter().map(|card| card.id));
        match at {
            DropAt::Column { row, col } => {
                add_row(&mut self.rows, row);
                let row = row.min(self.rows.len() - 1);
                for grid_row in &mut self.rows {
                    let col = col.min(grid_row.len());
                    grid_row.insert(col, Vec::new());
                }
                let col = col.min(self.rows[row].len() - 1);
                self.rows[row][col].extend(cards);
            }
            DropAt::Stack { row, col, index } => {
                add_row(&mut self.rows, row);
                let row = row.min(self.rows.len() - 1);
                if col >= self.columns() {
                    for grid_row in &mut self.rows {
                        grid_row.push(Vec::new());
                    }
                }
                let col = col.min(self.columns() - 1);
                let stack = &mut self.rows[row][col];
                let index = index.min(stack.len());
                stack.splice(index..index, cards);
            }
        }
        self.trim();
    }

    /// Adds copies into the grid under its sort, or beside the copies they duplicate.
    pub fn add(&mut self, cards: Vec<(GridCard, Option<u64>)>, facts: &Facts) {
        self.clear_search();
        for (card, original) in cards {
            self.sort_into(card, original, facts);
        }
        self.trim();
    }

    /// Puts a printing in place of a copy (stock's old-version swap), in the same place.
    pub fn replace(&mut self, id: u64, card: GridCard) {
        for stack in self.rows.iter_mut().flatten() {
            if let Some(known) = stack.iter_mut().find(|known| known.id == id) {
                self.selected.remove(&id);
                *known = card;
                return;
            }
        }
    }

    fn select_only(&mut self, id: u64) {
        self.selected.clear();
        self.selected.insert(id);
    }

    fn toggle(&mut self, id: u64) {
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
    }

    /// Stock `selectByName`: the copies of these cards join the selection.
    pub fn select_named(&mut self, names: &HashSet<String>) {
        let found: Vec<u64> = self
            .cards()
            .filter(|card| names.contains(&card.name))
            .map(|card| card.id)
            .collect();
        self.selected.extend(found);
    }

    /// Stock "Invert selection".
    fn invert(&mut self) {
        let all: HashSet<u64> = self.cards().map(|card| card.id).collect();
        self.selected = all.difference(&self.selected).copied().collect();
    }

    /// Stock "Select same cards": every copy with a selected copy's name.
    fn select_same(&mut self) {
        let names: HashSet<String> = self.selected().into_iter().map(|card| card.name).collect();
        let same: Vec<u64> = self
            .cards()
            .filter(|card| names.contains(&card.name))
            .map(|card| card.id)
            .collect();
        self.selected.extend(same);
    }

    /// Stock `reselectBy`: the chosen types, the copies of names found more than once, and,
    /// from three letters, what the search finds in a card's name, types, rarity, cost or
    /// rules.
    fn reselect_by(&mut self, facts: &Facts) {
        self.selected.clear();
        let empty = SortFacts::default();
        let mut seen: HashMap<&str, u64> = HashMap::new();
        let mut chosen = HashSet::new();
        for card in self.cards() {
            let card_facts = facts_of(facts, card, &empty);
            if card_facts
                .types()
                .iter()
                .any(|kind| self.select_by.types.contains(kind))
            {
                chosen.insert(card.id);
            }
            if self.select_by.multiples {
                if let Some(first) = seen.get(card.name.as_str()) {
                    chosen.insert(*first);
                    chosen.insert(card.id);
                } else {
                    seen.insert(&card.name, card.id);
                }
            }
            let text = self.select_by.text.to_lowercase();
            if text.chars().count() >= 3 && search_matches(card_facts, &card.name, &text) {
                chosen.insert(card.id);
            }
        }
        self.selected = chosen;
    }

    /// How many copies of each card type the grid holds, for the Select By buttons.
    fn type_counts(&self, facts: &Facts) -> HashMap<&'static str, usize> {
        let empty = SortFacts::default();
        let mut counts = HashMap::new();
        for card in self.cards() {
            for kind in facts_of(facts, card, &empty).types() {
                *counts.entry(kind).or_default() += 1;
            }
        }
        counts
    }

    fn max_stack(&self, row: usize) -> usize {
        self.rows[row].iter().map(Vec::len).max().unwrap_or(0)
    }

    /// The top of each row's cards, under its count labels.
    fn row_tops(&self, geometry: Geometry) -> Vec<f32> {
        let mut tops = Vec::new();
        let mut y = geometry.label;
        for row in 0..self.rows.len() {
            tops.push(y);
            let deepest = self.max_stack(row).max(1);
            y += geometry.strip * (deepest - 1) as f32 + geometry.height + geometry.label;
        }
        tops
    }

    fn content_size(&self, geometry: Geometry) -> egui::Vec2 {
        let tops = self.row_tops(geometry);
        let bottom = tops.last().map_or(0.0, |top| {
            let deepest = self.max_stack(self.rows.len() - 1).max(1);
            top + geometry.strip * (deepest - 1) as f32 + geometry.height
        });
        vec2(
            geometry.pad + (geometry.pad + geometry.width) * self.columns() as f32,
            bottom + geometry.pad,
        )
    }

    fn card_rect(
        &self,
        geometry: Geometry,
        tops: &[f32],
        row: usize,
        col: usize,
        index: usize,
    ) -> Rect {
        Rect::from_min_size(
            Pos2::new(
                geometry.pad + (geometry.width + geometry.pad) * col as f32,
                tops[row] + geometry.strip * index as f32,
            ),
            vec2(geometry.width, geometry.height),
        )
    }

    /// The copy under a point of the grid (its top-left at the origin): the last drawn there.
    fn hit(&self, geometry: Geometry, point: Pos2) -> Option<u64> {
        let tops = self.row_tops(geometry);
        for (row, grid_row) in self.rows.iter().enumerate() {
            for (col, stack) in grid_row.iter().enumerate() {
                for index in (0..stack.len()).rev() {
                    if self
                        .card_rect(geometry, &tops, row, col, index)
                        .contains(point)
                    {
                        return Some(stack[index].id);
                    }
                }
            }
        }
        None
    }

    /// The count label over a stack, under a point.
    fn label_hit(&self, geometry: Geometry, point: Pos2) -> Option<(usize, usize)> {
        let tops = self.row_tops(geometry);
        for (row, grid_row) in self.rows.iter().enumerate() {
            for (col, stack) in grid_row.iter().enumerate() {
                if stack.is_empty() {
                    continue;
                }
                let rect = Rect::from_min_size(
                    Pos2::new(
                        geometry.pad + (geometry.width + geometry.pad) * col as f32,
                        tops[row] - geometry.label,
                    ),
                    vec2(geometry.width, geometry.label),
                );
                if rect.contains(point) {
                    return Some((row, col));
                }
            }
        }
        None
    }

    /// Stock `showDropPosition` and `dragCardDrop`: between two columns a new column, else a
    /// place in the stack under the point, the row the point is in.
    fn drop_at(&self, geometry: Geometry, point: Pos2) -> DropAt {
        let x = point.x.max(0.0);
        let y = point.y.max(0.0);
        let step = geometry.width + geometry.pad;
        let col = (x / step) as usize;
        let dx = x % step;
        let width = self.columns();
        let mut top = geometry.label;
        let mut row_index = 0;
        let mut offset = 0.0;
        for row in 0..self.rows.len() {
            let deepest = self.max_stack(row).max(1);
            let bottom =
                top + geometry.strip * (deepest - 1) as f32 + geometry.height + geometry.label;
            row_index = row;
            if y < bottom {
                offset = y - top;
                break;
            }
            row_index = row + 1;
            offset = y - bottom;
            top = bottom;
        }
        if dx < geometry.pad && col < width {
            return DropAt::Column {
                row: row_index,
                col,
            };
        }
        let col = col.min(width);
        let depth = self
            .rows
            .get(row_index)
            .and_then(|row| row.get(col))
            .map_or(0, Vec::len);
        let index = ((offset + geometry.strip / 2.0) / geometry.strip).max(0.0) as usize;
        DropAt::Stack {
            row: row_index,
            col,
            index: index.min(depth),
        }
    }

    /// Stock `updateSelectionDrag`: the copies in the box, by column and place in the stack,
    /// the last of a stack by its whole picture; Shift keeps what was selected.
    fn band_select(&mut self, geometry: Geometry, from: Pos2, to: Pos2, keep: &HashSet<u64>) {
        let (x1, x2) = (from.x.min(to.x), from.x.max(to.x));
        let (y1, y2) = (from.y.min(to.y), from.y.max(to.y));
        let step = geometry.width + geometry.pad;
        let col1 = (x1 / step).floor() as i64;
        let mut col2 = (x2 / step).floor() as i64;
        if x2 % step < geometry.pad {
            col2 -= 1;
        }
        let tops = self.row_tops(geometry);
        let mut selected = keep.clone();
        for (row, grid_row) in self.rows.iter().enumerate() {
            let top = tops[row];
            let start = if y1 < top {
                0
            } else {
                ((y1 - top) / geometry.strip) as i64
            };
            let end = if y2 < top {
                -1
            } else {
                ((y2 - top) / geometry.strip) as i64
            };
            for (col, stack) in grid_row.iter().enumerate() {
                let bottom_begin = top + geometry.strip * stack.len() as f32;
                let bottom_end =
                    top + geometry.strip * (stack.len().max(1) - 1) as f32 + geometry.height;
                for (index, card) in stack.iter().enumerate() {
                    let in_x = (col1..=col2).contains(&(col as i64));
                    let in_y = (start..=end).contains(&(index as i64));
                    let last = index + 1 == stack.len();
                    if in_x && (in_y || (last && y2 >= bottom_begin && y1 <= bottom_end)) {
                        selected.insert(card.id);
                    }
                }
            }
        }
        self.selected = selected;
    }

    /// The grid with its toolbar: draws the copies, takes clicks, drags and drops, and returns
    /// what the deck should do.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        facts: &Facts,
        limited_total: Option<u64>,
        painter: &mut dyn GridPainter,
    ) -> Vec<GridAction> {
        let mut actions = Vec::new();
        let free_building = limited_total.is_none();
        self.toolbar(ui, facts, limited_total, &mut actions);
        let geometry = Geometry::of(self.card_size);
        let size = self.content_size(geometry);
        // Leave a drop target in an empty Limited grid without pushing
        // the entire pool below the bottom of the standard window.
        let compact = !free_building && self.is_empty();
        let height = if compact {
            ui.spacing().interact_size.y + 16.0
        } else {
            size.y.max(geometry.height + geometry.label + geometry.pad)
        };
        egui::ScrollArea::horizontal()
            .id_salt(("deck-grid", self.role))
            .auto_shrink([false, true])
            .show_scroll(ui, |ui| {
                let width = size.x.max(ui.available_width());
                let (area, response) =
                    ui.allocate_exact_size(vec2(width, height), egui::Sense::click_and_drag());
                self.interact(
                    ui,
                    area,
                    &response,
                    geometry,
                    facts,
                    free_building,
                    &mut actions,
                );
                if compact {
                    let hint = if limited_total != Some(0) {
                        "No matching cards in view"
                    } else if self.role == Role::Main {
                        "Drag cards here or double-click them in the pool."
                    } else {
                        "Pool is empty"
                    };
                    ui.painter().text(
                        area.left_center() + vec2(6.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        hint,
                        egui::TextStyle::Small.resolve(ui.style()),
                        ui.visuals().weak_text_color(),
                    );
                } else {
                    self.paint(ui, area, geometry, facts, painter);
                }
                self.accept_drops(ui, area, geometry, &mut actions);
                self.menus(&response, free_building, facts, &mut actions);
                // The copy under the pointer shows whole with its text.
                if self.band.is_none()
                    && egui::DragAndDrop::payload::<GridDrag>(ui.ctx()).is_none()
                    && let Some(at) = response.hover_pos()
                    && let Some(id) = self.hit(geometry, Pos2::ZERO + (at - area.min))
                    && let Some(card) = self.cards().find(|card| card.id == id).cloned()
                {
                    response.card_popup_at_pointer(|ui| painter.preview(ui, &card));
                }
            });
        // The dragged copy follows the pointer, with how many go, as stock's glass pane.
        if let Some(drag) = egui::DragAndDrop::payload::<GridDrag>(ui.ctx())
            && drag.from == self.role
            && let Some(pointer) = ui.ctx().pointer_latest_pos()
        {
            egui::Area::new(egui::Id::new(("deck-grid-dragged", self.role)))
                .order(egui::Order::Tooltip)
                .fixed_pos(pointer + vec2(8.0, 8.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(geometry.width, geometry.height),
                        egui::Sense::hover(),
                    );
                    painter.picture(ui, rect, &drag.first);
                    if drag.ids.len() > 1 {
                        let badge = Rect::from_min_size(
                            rect.right_top() + vec2(-34.0, 6.0),
                            vec2(28.0, 18.0),
                        );
                        ui.painter()
                            .rect_filled(badge, 9.0, egui::Color32::from_black_alpha(200));
                        ui.painter().text(
                            badge.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("×{}", drag.ids.len()),
                            egui::FontId::proportional(11.5),
                            egui::Color32::WHITE,
                        );
                    }
                });
        }
        actions
    }

    #[allow(clippy::too_many_arguments)]
    fn interact(
        &mut self,
        ui: &egui::Ui,
        area: Rect,
        response: &egui::Response,
        geometry: Geometry,
        facts: &Facts,
        free_building: bool,
        actions: &mut Vec<GridAction>,
    ) {
        let local = |pos: Pos2| Pos2::ZERO + (pos - area.min);
        let shift = ui.input(|input| input.modifiers.shift);
        let alt = ui.input(|input| input.modifiers.alt);
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            let at = local(origin);
            match self.hit(geometry, at) {
                Some(id) => {
                    // Dragging a copy drags the selection, with the copy in it.
                    if !self.selected.contains(&id) {
                        self.select_only(id);
                        actions.push(GridAction::Selected);
                    }
                    let ids: Vec<u64> = self.selected().iter().map(|card| card.id).collect();
                    if let Some(first) = self.cards().find(|card| card.id == id).cloned() {
                        egui::DragAndDrop::set_payload(
                            ui.ctx(),
                            GridDrag {
                                from: self.role,
                                ids,
                                first,
                            },
                        );
                    }
                }
                None => {
                    let keep = if shift {
                        self.selected.clone()
                    } else {
                        HashSet::new()
                    };
                    self.band = Some(Band {
                        start: at,
                        keep,
                        end: at,
                    });
                    actions.push(GridAction::Selected);
                }
            }
        }
        if let Some(band) = &mut self.band {
            if let Some(pos) = ui.input(|input| input.pointer.latest_pos()) {
                band.end = local(pos);
            }
            let (start, end, keep) = (band.start, band.end, band.keep.clone());
            self.band_select(geometry, start, end, &keep);
            if !ui.input(|input| input.pointer.primary_down()) {
                self.band = None;
            }
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(id) = self.hit(geometry, local(pos))
        {
            let taken = self.take(&[id]);
            if free_building && !alt {
                actions.push(GridAction::Delete(taken));
            } else {
                actions.push(GridAction::Move(taken));
            }
            return;
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let at = local(pos);
            if let Some((row, col)) = self.label_hit(geometry, at) {
                // Stock: a click on a stack's count label selects or lets go of the stack.
                let stack: Vec<u64> = self.rows[row][col].iter().map(|card| card.id).collect();
                let selected = stack
                    .first()
                    .is_some_and(|first| self.selected.contains(first));
                for id in stack {
                    if selected {
                        self.selected.remove(&id);
                    } else {
                        self.selected.insert(id);
                    }
                }
            } else if let Some(id) = self.hit(geometry, at) {
                if shift {
                    self.toggle(id);
                } else {
                    self.select_only(id);
                }
                actions.push(GridAction::Selected);
            } else if !shift {
                self.selected.clear();
            }
        }
        if response.secondary_clicked() {
            self.menu_target = response
                .interact_pointer_pos()
                .and_then(|pos| self.hit(geometry, local(pos)));
            if let Some(id) = self.menu_target
                && !self.selected.contains(&id)
            {
                self.select_only(id);
                actions.push(GridAction::Selected);
            }
        }
        let _ = facts;
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        area: Rect,
        geometry: Geometry,
        facts: &Facts,
        painter: &mut dyn GridPainter,
    ) {
        let palette = theme::palette();
        let tops = self.row_tops(geometry);
        let empty = SortFacts::default();
        let offset = area.min.to_vec2();
        let clip = ui.clip_rect();
        for (row, grid_row) in self.rows.iter().enumerate() {
            for (col, stack) in grid_row.iter().enumerate() {
                if stack.is_empty() {
                    continue;
                }
                // The count, and under it the stack's name under the sort.
                let label = Rect::from_min_size(
                    Pos2::new(
                        geometry.pad + (geometry.width + geometry.pad) * col as f32,
                        tops[row] - geometry.label,
                    ),
                    vec2(geometry.width, geometry.label),
                )
                .translate(offset);
                let name = self.sort.category(facts_of(facts, &stack[0], &empty));
                paint_count_label(ui, label, stack.len(), &name);
                for (index, card) in stack.iter().enumerate() {
                    let rect = self
                        .card_rect(geometry, &tops, row, col, index)
                        .translate(offset);
                    if !rect.intersects(clip) {
                        continue;
                    }
                    painter.picture(ui, rect, card);
                    if self.selected.contains(&card.id) {
                        ui.painter()
                            .rect_filled(rect, 6.0, palette.accent.gamma_multiply(0.25));
                        ui.painter().rect_stroke(
                            rect,
                            6.0,
                            egui::Stroke::new(2.5_f32, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        }
        if let Some(band) = &self.band {
            let rect = Rect::from_two_pos(band.start, band.end).translate(offset);
            ui.painter().rect_filled(
                rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(100, 100, 200, 96),
            );
            ui.painter().rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 0, 255)),
                egui::StrokeKind::Inside,
            );
        }
    }

    /// Cards dragged over the grid: the place they would go shows, and they go there when let
    /// go; copies of this grid move, the other grid's and the catalogue's are asked for.
    fn accept_drops(
        &mut self,
        ui: &egui::Ui,
        area: Rect,
        geometry: Geometry,
        actions: &mut Vec<GridAction>,
    ) {
        let grid_drag = egui::DragAndDrop::payload::<GridDrag>(ui.ctx());
        let printing = egui::DragAndDrop::payload::<crate::catalogue::Printing>(ui.ctx());
        if grid_drag.is_none() && printing.is_none() {
            return;
        }
        let Some(pointer) = ui.ctx().pointer_latest_pos() else {
            return;
        };
        let visible = area.intersect(ui.clip_rect());
        if !visible.contains(pointer) {
            return;
        }
        let at = self.drop_at(geometry, Pos2::ZERO + (pointer - area.min));
        let accent = theme::palette().accent;
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new(("deck-grid-drop", self.role)),
            ))
            .with_clip_rect(visible);
        painter.rect_stroke(
            visible.shrink(1.0),
            8.0,
            egui::Stroke::new(2.0_f32, accent),
            egui::StrokeKind::Inside,
        );
        // Stock's insert arrow: a bar between columns, or a line where the cards would go.
        let tops = self.row_tops(geometry);
        let step = geometry.width + geometry.pad;
        let row_top = |row: usize| {
            tops.get(row)
                .copied()
                .unwrap_or_else(|| self.content_size(geometry).y + geometry.label - geometry.pad)
        };
        match at {
            DropAt::Column { row, col } => {
                let x = area.min.x + step * col as f32 + geometry.pad / 2.0;
                let top = area.min.y + row_top(row);
                painter.line_segment(
                    [Pos2::new(x, top), Pos2::new(x, top + geometry.height)],
                    egui::Stroke::new(4.0_f32, accent),
                );
            }
            DropAt::Stack { row, col, index } => {
                let x = area.min.x + geometry.pad + step * col as f32;
                let y = area.min.y + row_top(row) + geometry.strip * index as f32;
                painter.line_segment(
                    [Pos2::new(x, y), Pos2::new(x + geometry.width, y)],
                    egui::Stroke::new(4.0_f32, accent),
                );
            }
        }
        if !ui.ctx().input(|input| input.pointer.primary_released()) {
            return;
        }
        egui::DragAndDrop::clear_payload(ui.ctx());
        if let Some(drag) = grid_drag {
            if drag.from == self.role {
                let moving: Vec<GridCard> = self
                    .cards()
                    .filter(|card| drag.ids.contains(&card.id))
                    .cloned()
                    .collect();
                self.place(moving, at, true);
                actions.push(GridAction::Rearranged);
            } else {
                actions.push(GridAction::Received {
                    ids: drag.ids.clone(),
                    at,
                });
            }
        } else if let Some(printing) = printing {
            actions.push(GridAction::AddPrinting {
                printing: (*printing).clone(),
                at,
            });
        }
    }

    fn menus(
        &mut self,
        response: &egui::Response,
        free_building: bool,
        facts: &Facts,
        actions: &mut Vec<GridAction>,
    ) {
        let target = self.menu_target;
        crate::theme::context_menu(response, |ui| {
            if let Some(id) = target {
                // Stock's card menu, then this client's own.
                if ui.button("Hide (hidden in sideboard)").clicked() {
                    actions.push(GridAction::Hide(self.take_selected()));
                    ui.close();
                }
                if ui.button("Invert selection").clicked() {
                    self.invert();
                    ui.close();
                }
                if ui.button("Select same cards").clicked() {
                    self.select_same();
                    ui.close();
                }
                if free_building && ui.button("Duplicate selected cards").clicked() {
                    let copies: Vec<(GridCard, Option<u64>)> = self
                        .selected()
                        .into_iter()
                        .map(|card| {
                            (
                                GridCard::new(&card.set, &card.number, &card.name),
                                Some(card.id),
                            )
                        })
                        .collect();
                    let added: Vec<GridCard> =
                        copies.iter().map(|(card, _)| card.clone()).collect();
                    self.add(copies, facts);
                    actions.push(GridAction::Duplicate(added));
                    ui.close();
                }
                ui.separator();
                let others = match self.role {
                    Role::Main => "Move selected cards to the sideboard",
                    Role::Sideboard => "Move selected cards to the main deck",
                };
                if ui.button(others).clicked() {
                    actions.push(GridAction::Move(self.take_selected()));
                    ui.close();
                }
                if free_building && ui.button("Remove selected cards").clicked() {
                    actions.push(GridAction::Delete(self.take_selected()));
                    ui.close();
                }
                if free_building
                    && self.role == Role::Main
                    && ui
                        .button("Use as deck box")
                        .on_hover_text("Show this card for the deck on My decks.")
                        .clicked()
                {
                    if let Some(card) = self.cards().find(|card| card.id == id).cloned() {
                        actions.push(GridAction::Cover(card));
                    }
                    ui.close();
                }
            } else {
                // Stock's menu for the empty area.
                let any = !self.selected.is_empty();
                if ui
                    .add_enabled(any, egui::Button::new("Hide selected"))
                    .clicked()
                {
                    actions.push(GridAction::Hide(self.take_selected()));
                    ui.close();
                }
                if ui.button("Show all").clicked() {
                    actions.push(GridAction::ShowAll);
                    ui.close();
                }
                crate::theme::menu_button(ui, "Sort by...", |ui| {
                    for sort in GridSort::ALL {
                        let mut on = self.sort == sort;
                        if ui.checkbox(&mut on, sort.text()).clicked() {
                            self.sort = sort;
                            self.resort(facts);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .checkbox(&mut self.separate_creatures, "Separate creatures")
                        .clicked()
                    {
                        self.resort(facts);
                        ui.close();
                    }
                });
            }
        });
    }

    pub fn take_selected(&mut self) -> Vec<GridCard> {
        let ids: Vec<u64> = self.selected().iter().map(|card| card.id).collect();
        self.take(&ids)
    }

    fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        facts: &Facts,
        limited_total: Option<u64>,
        actions: &mut Vec<GridAction>,
    ) {
        let empty = SortFacts::default();
        let (mut lands, mut creatures) = (0, 0);
        for card in self.cards() {
            let card_facts = facts_of(facts, card, &empty);
            lands += usize::from(card_facts.is_land());
            creatures += usize::from(card_facts.is_creature());
        }
        let main = self.role == Role::Main;
        let free_building = limited_total.is_none();
        let name = if !free_building && !main {
            "Pool"
        } else {
            self.role.name()
        };
        let shown = self.len();
        let filtered = limited_total.filter(|&total| total > shown as u64);
        let title = match filtered {
            Some(total) => format!("{name} - {shown} of {total}"),
            None => format!("{name} - {shown}"),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).small().strong());
            if main {
                let scope = if filtered.is_some() {
                    "in view"
                } else {
                    "in deck"
                };
                ui.label(RichText::new(format!("Lands {lands}")).small())
                    .on_hover_text(format!("Number of lands {scope}"));
                ui.label(RichText::new(format!("Creatures {creatures}")).small())
                    .on_hover_text(format!("Number of creatures {scope}"));
            }
            crate::theme::menu_button(ui, "Sort", |ui| {
                ui.label(RichText::new("Sort by...").strong());
                for sort in GridSort::ALL {
                    if ui
                        .selectable_label(self.sort == sort, sort.text())
                        .clicked()
                    {
                        self.sort = sort;
                        self.resort(facts);
                        actions.push(GridAction::SortChosen);
                    }
                }
                ui.separator();
                ui.label(RichText::new("Sort options").strong());
                if ui
                    .checkbox(
                        &mut self.separate_creatures,
                        "Puts creatures in separate first row",
                    )
                    .changed()
                {
                    self.resort(facts);
                    actions.push(GridAction::SortChosen);
                }
            });
            crate::theme::menu_button(ui, "Select By", |ui| {
                ui.label(RichText::new("Select by Type").strong());
                let counts = self.type_counts(facts);
                let mut changed = false;
                for kind in CARD_TYPES {
                    if kind == "Conspiracy" {
                        // Stock puts Multiples in Conspiracy's place.
                        if ui
                            .selectable_label(self.select_by.multiples, "Multiples")
                            .on_hover_text("Every copy of a card found more than once")
                            .clicked()
                        {
                            self.select_by.multiples = !self.select_by.multiples;
                            changed = true;
                        }
                        continue;
                    }
                    let count = counts.get(kind).copied().unwrap_or(0);
                    let text = if count > 0 {
                        RichText::new(format!("{kind} - {count}"))
                    } else {
                        RichText::new(kind).weak()
                    };
                    let on = self.select_by.types.contains(kind);
                    if ui.selectable_label(on, text).clicked() {
                        if on {
                            self.select_by.types.remove(kind);
                        } else {
                            self.select_by.types.insert(kind);
                        }
                        changed = true;
                    }
                }
                ui.separator();
                ui.label(RichText::new("Search:").strong());
                if ui
                    .add(
                        crate::theme::singleline(ui, &mut self.select_by.text).desired_width(150.0),
                    )
                    .on_hover_text(
                        "Search cards by any data like name or mana symbols like {W}, {U}, {C}, \
                         etc (use quotes for exact search)",
                    )
                    .changed()
                {
                    changed = true;
                }
                if changed {
                    self.reselect_by(facts);
                    actions.push(GridAction::Selected);
                }
            });
            crate::theme::menu_button(ui, "Visibility", |ui| {
                if ui.button("Hide selected").clicked() {
                    actions.push(GridAction::Hide(self.take_selected()));
                    ui.close();
                }
                if ui.button("Show all").clicked() {
                    actions.push(GridAction::ShowAll);
                    ui.close();
                }
            })
            .response
            .on_hover_text(
                "Visibility of cards.  Right click to get the same options this provides",
            );
            if ui
                .button("Mana")
                .on_hover_text(
                    "Mana Analyser! Counts coloured/colourless mana costs. Counts land types.",
                )
                .clicked()
            {
                actions.push(GridAction::Analyse);
            }
            if free_building {
                if ui
                    .button("Bling")
                    .on_hover_text(
                        "Bling your deck! Select the original and added cards by selecting \
                         'Multiples' in the selection options",
                    )
                    .clicked()
                {
                    actions.push(GridAction::Bling);
                }
                if ui
                    .button("Old versions")
                    .on_hover_text("Switch cards to the oldest non-promo printing")
                    .clicked()
                {
                    actions.push(GridAction::OldVersion);
                }
            }
            if main {
                let moving = ui.input(|input| input.modifiers.alt) || !free_building;
                ui.label(
                    RichText::new(format!(
                        "Double click mode: {}",
                        if moving { "MOVE" } else { "DELETE" }
                    ))
                    .small(),
                )
                .on_hover_text(
                    "Mouse modes for double clicks:\n\
                     * Double Click: DELETE card from mainboard/sideboard (it works as MOVE in \
                     games);\n\
                     * Alt + Double Click: MOVE card between mainboard/sideboard (default for \
                     games);\n\
                     * Deck editor: use Alt + Double Click on cards list to add card to the \
                     sideboard instead mainboard.",
                );
            }
            // Each grid has its slider, as in stock, where the sideboard's only lacks its
            // label.
            {
                // A known size, so the row wraps before it as before any button.
                let width = ui.spacing().slider_width + 70.0;
                ui.allocate_ui(vec2(width, ui.spacing().interact_size.y), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Card size:").small());
                        let mut size = self.card_size;
                        if ui
                            .add(egui::Slider::new(&mut size, 0..=100).show_value(false))
                            .changed()
                        {
                            self.card_size = size;
                            actions.push(GridAction::Rearranged);
                        }
                    });
                });
            }
        });
    }
}

/// Stock's search over a card: its name, supertypes and subtypes, rarity, card types, mana
/// cost and rules, in lower case.
fn search_matches(facts: &SortFacts, name: &str, text: &str) -> bool {
    let has = |field: &str| field.to_lowercase().contains(text);
    has(name)
        || facts.other_types().iter().any(|word| has(word))
        || has(facts.rarity().0)
        || has(&format!(" {}", facts.types().join(" ")))
        || has(&facts.mana_cost)
        || facts.rules.iter().any(|line| has(line))
}

/// Stock's count label: the count, and under it the stack's name, with mana symbols drawn.
fn paint_count_label(ui: &egui::Ui, rect: Rect, count: usize, name: &str) {
    let palette = theme::palette();
    let painter = ui.painter();
    let small = name.is_empty();
    let count_at = if small {
        rect.center()
    } else {
        Pos2::new(rect.center().x, rect.top() + 7.0)
    };
    painter.text(
        count_at,
        egui::Align2::CENTER_CENTER,
        count.to_string(),
        egui::FontId::proportional(12.0),
        palette.text,
    );
    if small {
        return;
    }
    let line = rect.top() + 21.0;
    if name.starts_with('{') {
        let symbols: Vec<&str> = name
            .split(['{', '}'])
            .filter(|part| !part.is_empty())
            .collect();
        let diameter = 13.0;
        let width = diameter * symbols.len() as f32 + 2.0 * symbols.len().saturating_sub(1) as f32;
        let mut x = rect.center().x - width / 2.0 + diameter / 2.0;
        for symbol in symbols {
            crate::mana::paint(painter, Pos2::new(x, line), diameter, symbol);
            x += diameter + 2.0;
        }
    } else {
        painter.text(
            Pos2::new(rect.center().x, line),
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::proportional(11.0),
            palette.text,
        );
    }
}

/// A stock layout line's parts.
#[derive(Debug, PartialEq, Eq)]
pub struct ParsedLayout {
    pub sort: String,
    pub separate_creatures: bool,
    pub card_size: u8,
    /// Rows of stacks of (set code, number).
    pub stacks: Vec<Vec<Vec<(String, String)>>>,
}

/// The largest layout read from a file: rows, and stacks in all (a 250-card deck with each
/// card in a stack of its own fits).
const MAX_LAYOUT_ROWS: usize = 64;
const MAX_LAYOUT_STACKS: usize = 4096;

/// Reads a layout line as stock `DckDeckImporter` and `DragCardGrid.Settings.parse` do:
/// `(rows,columns)(SORT,creatures row,card size)|(…)(…)`.
pub fn parse_layout(line: &str) -> Option<ParsedLayout> {
    let rest = line.strip_prefix('(')?;
    let (shape, rest) = rest.split_once(')')?;
    let (rows, columns) = shape.split_once(',')?;
    let rows: usize = rows.trim().parse().ok()?;
    let columns: usize = columns.trim().parse().ok()?;
    // File data: a shape no deck needs is ignored, and the deck opens sorted, rather than a
    // line like (99999999,99999999) taking all memory.
    if rows > MAX_LAYOUT_ROWS || rows.saturating_mul(columns) > MAX_LAYOUT_STACKS {
        return None;
    }
    let (settings, stacks) = rest.split_once('|')?;
    let settings = settings.strip_prefix('(')?.strip_suffix(')')?;
    let mut parts = settings.splitn(3, ',');
    let sort = parts.next()?.to_owned();
    let separate_creatures = parts.next().is_some_and(|part| part.trim() == "true");
    let card_size = parts
        .next()
        .and_then(|part| part.trim().parse::<u8>().ok())
        .unwrap_or(50)
        .min(100);
    let mut found = stacks
        .split('(')
        .skip(1)
        .map(|stack| stack.split(')').next().unwrap_or(""));
    let mut grid = Vec::new();
    for _ in 0..rows {
        let mut row = Vec::new();
        for _ in 0..columns {
            let stack = found.next().unwrap_or("");
            row.push(
                stack
                    .split(',')
                    .filter_map(|entry| {
                        let entry = entry.trim().strip_prefix('[')?.strip_suffix(']')?;
                        let (set, number) = entry.split_once(':')?;
                        Some((set.to_owned(), number.to_owned()))
                    })
                    .collect(),
            );
        }
        grid.push(row);
    }
    Some(ParsedLayout {
        sort,
        separate_creatures,
        card_size,
        stacks: grid,
    })
}

/// The settings the grids' sort and creatures row are kept in, as stock keeps its last sort.
pub const SORT_SETTING: &str = "deck-grid-sort";
pub const SEPARATE_SETTING: &str = "deck-grid-separate-creatures";

pub fn zone_of(role: Role) -> Zone {
    match role {
        Role::Main => Zone::Main,
        Role::Sideboard => Zone::Sideboard,
    }
}

/// What a grid's action did to the deck.
pub enum Outcome {
    Changed,
    Unchanged,
    /// An action for the editor itself: adding from the catalogue, the analyser, Bling, Old
    /// versions, the deck box and the sort chosen.
    Other(GridAction),
}

/// A deck's two stock grids, the main deck's and the sideboard's, as the stock deck area
/// holds them: what the sorts read of each printing, and the sideboard's hidden copies.
pub struct DeckGrids {
    pub main: Grid,
    pub side: Grid,
    pub facts: Facts,
    /// Copies hidden from the sideboard grid, by printing, until Show all.
    hidden: HashMap<(String, String), u16>,
    /// The limited pool's colour, type and rarity filters, over the sideboard grid.
    pub pool_filter: crate::card_sort::CardFilter,
    /// Whether the grids are laid out for the deck yet.
    loaded: bool,
}

impl DeckGrids {
    pub fn new(sort: GridSort, separate_creatures: bool) -> Self {
        Self {
            main: Grid::new(Role::Main, sort, separate_creatures),
            side: Grid::new(Role::Sideboard, sort, separate_creatures),
            facts: Facts::new(),
            hidden: HashMap::new(),
            pool_filter: Default::default(),
            loaded: false,
        }
    }

    /// The last sort chosen, as stock remembers it, and whether creatures go first.
    pub fn remembered(store: &Store) -> Self {
        let sort = store
            .setting::<GridSort>(SORT_SETTING)
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                // The grouping of earlier versions, read once.
                match store
                    .setting::<String>("deck-group")
                    .ok()
                    .flatten()
                    .as_deref()
                {
                    Some("Type") => GridSort::CardType,
                    Some("Colour") => GridSort::Colour,
                    Some("Rarity") => GridSort::Rarity,
                    _ => GridSort::ManaValue,
                }
            });
        let separate = store
            .setting::<bool>(SEPARATE_SETTING)
            .ok()
            .flatten()
            .unwrap_or(false);
        Self::new(sort, separate)
    }

    /// Another deck: the grids lay it out afresh from its layout lines.
    pub fn reload(&mut self) {
        self.loaded = false;
        self.hidden.clear();
    }

    pub fn grid(&mut self, role: Role) -> &mut Grid {
        match role {
            Role::Main => &mut self.main,
            Role::Sideboard => &mut self.side,
        }
    }

    pub fn grid_ref(&self, role: Role) -> &Grid {
        match role {
            Role::Main => &self.main,
            Role::Sideboard => &self.side,
        }
    }

    /// What a grid holds of the deck: every copy of each printing, less the sideboard's
    /// hidden ones, or with them.
    fn cards_of(
        &self,
        deck: &Deck,
        role: Role,
        with_hidden: bool,
    ) -> Vec<(String, String, String, u16)> {
        deck.section(zone_of(role))
            .entries
            .iter()
            .map(|entry| {
                let key = printing_key(&entry.set_code, &entry.number);
                let filtered = role == Role::Sideboard
                    && !with_hidden
                    && self
                        .facts
                        .get(&key)
                        .is_some_and(|facts| !self.pool_filter.passes(facts));
                let hidden = match role {
                    _ if filtered => entry.quantity,
                    Role::Sideboard if !with_hidden => self.hidden.get(&key).copied().unwrap_or(0),
                    _ => 0,
                };
                (
                    entry.set_code.clone(),
                    entry.number.clone(),
                    entry.name.clone(),
                    entry.quantity.saturating_sub(hidden),
                )
            })
            .collect()
    }

    /// The sorts' facts of every printing in the deck, read once.
    pub fn read_facts(&mut self, deck: &Deck, store: &Store) {
        for zone in [Zone::Main, Zone::Sideboard] {
            for entry in &deck.section(zone).entries {
                self.facts
                    .entry(printing_key(&entry.set_code, &entry.number))
                    .or_insert_with(|| {
                        SortFacts::read(store, &entry.set_code, &entry.number, &entry.name)
                    });
            }
        }
    }

    /// The grids follow the deck: a deck just opened lays them out from its layout lines.
    pub fn sync(&mut self, deck: &Deck, store: &Store) {
        self.sync_matching(deck, store, "");
    }

    /// Search changes only the visible copies. Submission and saves still
    /// use the entire deck and pool.
    pub fn sync_matching(&mut self, deck: &Deck, store: &Store, query: &str) {
        self.read_facts(deck, store);
        self.main.clear_search();
        self.side.clear_search();
        let main = self.cards_of(deck, Role::Main, false);
        let side = self.cards_of(deck, Role::Sideboard, false);
        if self.loaded {
            self.main.sync(&main, &self.facts);
            self.side.sync(&side, &self.facts);
        } else {
            let main_layout = deck.section(Zone::Main).layout().map(str::to_owned);
            let side_layout = deck.section(Zone::Sideboard).layout().map(str::to_owned);
            self.main.load(main_layout.as_deref(), &main, &self.facts);
            self.side.load(side_layout.as_deref(), &side, &self.facts);
            self.loaded = true;
        }
        self.main.search(query);
        self.side.search(query);
    }

    /// The main deck's grid, then the sideboard's, with what each asked for.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        limited: Option<&Deck>,
        painter: &mut dyn GridPainter,
    ) -> Vec<(Role, GridAction)> {
        let total = |zone| limited.map(|deck| deck.section(zone).total());
        let main = self.main.show(ui, &self.facts, total(Zone::Main), painter);
        ui.add_space(10.0);
        let side = self
            .side
            .show(ui, &self.facts, total(Zone::Sideboard), painter);
        main.into_iter()
            .map(|action| (Role::Main, action))
            .chain(side.into_iter().map(|action| (Role::Sideboard, action)))
            .collect()
    }

    /// The stock layout lines to write with the deck: each copy where it sits, the sort, the
    /// creatures row and the card size. Hidden copies are in the sideboard's, after the rest,
    /// as stock keeps them.
    pub fn layouts(&mut self, deck: &Deck, store: &Store) -> (String, String) {
        self.sync(deck, store);
        let mut side = Grid::new(
            Role::Sideboard,
            self.side.sort,
            self.side.separate_creatures,
        );
        side.card_size = self.side.card_size;
        let all = self.cards_of(deck, Role::Sideboard, true);
        side.load(Some(&self.side.layout_line()), &all, &self.facts);
        (self.main.layout_line(), side.layout_line())
    }

    /// The stock Mana Analyser's counts over a grid's copies.
    pub fn analysis(&self, role: Role) -> crate::mana_analyser::Analysis {
        let empty = SortFacts::default();
        crate::mana_analyser::analyse(
            self.grid_ref(role)
                .cards()
                .map(|card| self.facts.get(&card.key()).unwrap_or(&empty)),
        )
    }

    /// Does to the deck what a grid asked for, when it is the grids' own business.
    pub fn apply(&mut self, deck: &mut Deck, role: Role, action: GridAction) -> Result<Outcome> {
        let zone = zone_of(role);
        Ok(match action {
            GridAction::Selected => {
                self.grid(role.other()).deselect_all();
                Outcome::Unchanged
            }
            GridAction::Delete(cards) => {
                for card in &cards {
                    change_copies(deck, zone, card, -1);
                }
                Outcome::Changed
            }
            GridAction::Duplicate(cards) => {
                for card in &cards {
                    change_copies(deck, zone, card, 1);
                }
                Outcome::Changed
            }
            GridAction::Move(cards) => {
                move_copies(deck, zone, &cards)?;
                let facts = std::mem::take(&mut self.facts);
                self.grid(role.other())
                    .add(cards.into_iter().map(|card| (card, None)).collect(), &facts);
                self.facts = facts;
                Outcome::Changed
            }
            GridAction::Received { ids, at } => {
                let cards = self.grid(role.other()).take(&ids);
                move_copies(deck, zone_of(role.other()), &cards)?;
                self.grid(role).place(cards, at, false);
                Outcome::Changed
            }
            GridAction::Hide(cards) => {
                // From the main deck to the sideboard, hidden there; in the sideboard, hidden.
                if role == Role::Main {
                    move_copies(deck, Zone::Main, &cards)?;
                }
                for card in &cards {
                    *self.hidden.entry(card.key()).or_default() += 1;
                }
                if role == Role::Main {
                    Outcome::Changed
                } else {
                    Outcome::Unchanged
                }
            }
            GridAction::ShowAll => {
                self.hidden.clear();
                Outcome::Unchanged
            }
            other => Outcome::Other(other),
        })
    }

    /// Saves the sort and creatures row chosen in a grid, for the next grids.
    pub fn remember_sort(&self, role: Role, store: &Store) -> Result<()> {
        let grid = self.grid_ref(role);
        store.save_setting(SORT_SETTING, &grid.sort)?;
        store.save_setting(SEPARATE_SETTING, &grid.separate_creatures)
    }
}

/// The index of a copy's entry in its section.
fn entry_of(deck: &Deck, zone: Zone, card: &GridCard) -> Option<usize> {
    deck.section(zone).entries.iter().position(|entry| {
        entry.set_code.eq_ignore_ascii_case(&card.set) && entry.number == card.number
    })
}

pub fn change_copies(deck: &mut Deck, zone: Zone, card: &GridCard, change: i32) {
    if let Some(index) = entry_of(deck, zone, card) {
        let quantity = i32::from(deck.section(zone).entries[index].quantity) + change;
        deck.section_mut(zone)
            .set_quantity(index, quantity.clamp(0, i32::from(u16::MAX)) as u16);
    }
}

fn move_copies(deck: &mut Deck, from: Zone, cards: &[GridCard]) -> Result<()> {
    for card in cards {
        if let Some(index) = entry_of(deck, from, card) {
            deck.move_copy(from, index)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        let card = |name: &str, type_line: &str, value: u32, colours: &str| SortFacts {
            name: name.into(),
            type_line: type_line.into(),
            mana_value: value,
            mana_cost: format!("{{{value}}}"),
            colours: colours.into(),
            identity: colours.into(),
            rarity: "common".into(),
            rules: Vec::new(),
        };
        [
            ("bolt", card("Lightning Bolt", "Instant", 1, "R")),
            (
                "elf",
                card("Llanowar Elves", "Creature — Elf Druid", 1, "G"),
            ),
            ("giant", card("Hill Giant", "Creature — Giant", 4, "R")),
            ("forest", card("Forest", "Basic Land — Forest", 0, "")),
        ]
        .into_iter()
        .map(|(number, facts)| (printing_key("TST", number), facts))
        .collect()
    }

    fn wanted(cards: &[(&str, &str, u16)]) -> Vec<(String, String, String, u16)> {
        cards
            .iter()
            .map(|(number, name, count)| ("TST".into(), (*number).into(), (*name).into(), *count))
            .collect()
    }

    fn names(grid: &Grid) -> Vec<Vec<Vec<String>>> {
        grid.rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|stack| stack.iter().map(|card| card.name.clone()).collect())
                    .collect()
            })
            .collect()
    }

    fn deck() -> Vec<(String, String, String, u16)> {
        wanted(&[
            ("bolt", "Lightning Bolt", 2),
            ("elf", "Llanowar Elves", 1),
            ("giant", "Hill Giant", 1),
            ("forest", "Forest", 2),
        ])
    }

    #[test]
    fn cards_sort_into_stock_stacks_with_creatures_first_if_chosen() {
        let facts = facts();
        let mut grid = Grid::new(Role::Main, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        // Stock CMC: lands sit with the other cards of mana value 0; names in order.
        assert_eq!(
            names(&grid),
            [[
                vec!["Forest", "Forest"],
                vec!["Lightning Bolt", "Lightning Bolt", "Llanowar Elves"],
                vec!["Hill Giant"]
            ]]
        );
        assert_eq!(
            grid.sort.category(&facts[&printing_key("tst", "giant")]),
            "CMC: 4"
        );
        grid.separate_creatures = true;
        grid.resort(&facts);
        assert_eq!(
            names(&grid),
            [
                vec![vec![], vec!["Llanowar Elves"], vec!["Hill Giant"]],
                vec![
                    vec!["Forest", "Forest"],
                    vec!["Lightning Bolt", "Lightning Bolt"],
                    vec![]
                ],
            ]
        );
        grid.separate_creatures = false;
        grid.sort = GridSort::None;
        grid.resort(&facts);
        assert_eq!(names(&grid)[0].len(), 1, "no sort: one stack");
        grid.sort = GridSort::Colour;
        grid.resort(&facts);
        let colours: Vec<String> = grid.rows[0]
            .iter()
            .map(|stack| grid.sort.category(&facts[&stack[0].key()]))
            .collect();
        assert_eq!(colours, ["{C}", "{G}", "{R}"]);
    }

    #[test]
    fn search_keeps_hidden_columns_and_the_drop_between_visible_cards() {
        let facts = facts();
        let mut grid = Grid::new(Role::Sideboard, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        let giant = grid
            .cards()
            .find(|c| c.name == "Hill Giant")
            .unwrap()
            .clone();
        grid.place(
            vec![giant],
            DropAt::Stack {
                row: 0,
                col: 0,
                index: 1,
            },
            true,
        );
        let before = grid.layout_line();
        grid.search("nothing matches");
        assert!(grid.is_empty());
        grid.clear_search();
        assert_eq!(grid.layout_line(), before);
        grid.search("bolt");
        let bolt = grid.cards().next().unwrap().clone();
        let id = bolt.id;
        grid.place(vec![bolt], DropAt::Column { row: 0, col: 0 }, true);
        assert_eq!(grid.rows[0][1][0].id, id);
        assert_eq!(names(&grid)[0][0], ["Forest", "Hill Giant", "Forest"]);
        grid.search("forest");
        let forest = grid.cards().last().unwrap().clone();
        grid.place(
            vec![forest],
            DropAt::Stack {
                row: 0,
                col: 0,
                index: 0,
            },
            true,
        );
        assert_eq!(names(&grid)[0][0], ["Forest", "Forest", "Hill Giant"]);
        assert_eq!(grid.len(), 6);
    }

    #[test]
    fn the_grid_follows_the_deck_and_keeps_hand_placed_cards() {
        let facts = facts();
        let mut grid = Grid::new(Role::Main, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        // Drag the giant onto the forests' stack, under the first.
        let giant = grid
            .cards()
            .find(|card| card.name == "Hill Giant")
            .unwrap()
            .clone();
        grid.place(
            vec![giant.clone()],
            DropAt::Stack {
                row: 0,
                col: 0,
                index: 1,
            },
            true,
        );
        assert_eq!(
            names(&grid)[0],
            [
                vec!["Forest", "Hill Giant", "Forest"],
                vec!["Lightning Bolt", "Lightning Bolt", "Llanowar Elves"]
            ]
        );
        assert_eq!(grid.selected(), [giant]);
        // A new column before the first.
        let elf = grid
            .cards()
            .find(|card| card.name == "Llanowar Elves")
            .unwrap()
            .clone();
        grid.place(vec![elf], DropAt::Column { row: 0, col: 0 }, true);
        assert_eq!(names(&grid)[0][0], ["Llanowar Elves"]);
        // The deck loses a bolt and gains a giant: the last bolt goes, the giant is sorted in.
        grid.sync(
            &wanted(&[
                ("bolt", "Lightning Bolt", 1),
                ("elf", "Llanowar Elves", 1),
                ("giant", "Hill Giant", 2),
                ("forest", "Forest", 2),
            ]),
            &facts,
        );
        assert_eq!(grid.len(), 6);
        assert_eq!(
            grid.cards()
                .filter(|card| card.name == "Lightning Bolt")
                .count(),
            1
        );
        assert_eq!(names(&grid)[0][1], ["Forest", "Hill Giant", "Forest"]);
    }

    #[test]
    fn a_layout_line_too_large_for_any_deck_is_ignored() {
        assert!(parse_layout("(99999999,99999999)(NONE,false,50)|").is_none());
        assert!(parse_layout("(100000,100000)(NONE,false,50)|()").is_none());
        assert!(parse_layout("(65,1)(NONE,false,50)|()").is_none());
        let fits = parse_layout("(2,40)(CMC,true,50)|([DOM:250])").unwrap();
        assert_eq!((fits.stacks.len(), fits.stacks[0].len()), (2, 40));
        assert_eq!(fits.stacks[0][0], [("DOM".to_owned(), "250".to_owned())]);
    }

    #[test]
    fn layouts_round_trip_as_stock_writes_and_reads_them() {
        let facts = facts();
        let mut grid = Grid::new(Role::Main, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        grid.card_size = 70;
        let line = grid.layout_line();
        assert_eq!(
            line,
            "(1,3)(CMC,false,70)|([TST:forest],[TST:forest])\
             ([TST:bolt],[TST:bolt],[TST:elf])([TST:giant])"
        );
        let mut again = Grid::new(Role::Main, GridSort::None, true);
        again.load(Some(&line), &deck(), &facts);
        assert_eq!(names(&again), names(&grid));
        assert_eq!(
            (again.sort, again.separate_creatures, again.card_size),
            (GridSort::ManaValue, false, 70)
        );
        // A card the layout doesn't place is sorted in; one it names that the deck lacks
        // is left out.
        let mut short = Grid::new(Role::Main, GridSort::None, false);
        short.load(
            Some("(2,1)(COLOR,true,50)|([TST:elf],[TST:missing])([TST:bolt])"),
            &wanted(&[("elf", "Llanowar Elves", 1), ("bolt", "Lightning Bolt", 2)]),
            &facts,
        );
        assert_eq!(short.sort, GridSort::Colour);
        assert_eq!(short.len(), 3);
        assert_eq!(names(&short)[0][0], ["Llanowar Elves"]);
        let empty = Grid::new(Role::Sideboard, GridSort::None, false);
        assert_eq!(empty.layout_line(), "(0,0)(NONE,false,50)|");
        assert!(parse_layout("(0,0)(NONE,false,50)|").is_some());
    }

    #[test]
    fn selection_works_as_in_the_stock_grid() {
        let facts = facts();
        let mut grid = Grid::new(Role::Main, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        let geometry = Geometry::of(grid.card_size);
        // A box over the first two columns' tops takes every card there.
        grid.band_select(
            geometry,
            Pos2::new(1.0, 1.0),
            Pos2::new(
                geometry.pad + geometry.width * 1.5 + geometry.pad,
                geometry.label + 2.0,
            ),
            &HashSet::new(),
        );
        let picked: Vec<String> = grid.selected().into_iter().map(|card| card.name).collect();
        assert_eq!(picked, ["Forest", "Lightning Bolt"]);
        grid.invert();
        assert_eq!(grid.selected().len(), 4);
        grid.selected.clear();
        let bolt = grid
            .cards()
            .find(|card| card.name == "Lightning Bolt")
            .unwrap()
            .id;
        grid.select_only(bolt);
        grid.select_same();
        assert_eq!(grid.selected().len(), 2);
        // Select By: creatures, then multiples, then text from three letters.
        grid.select_by.types.insert("Creature");
        grid.reselect_by(&facts);
        assert_eq!(grid.selected().len(), 2);
        grid.select_by.types.clear();
        grid.select_by.multiples = true;
        grid.reselect_by(&facts);
        assert_eq!(grid.selected().len(), 4, "both bolts and both forests");
        grid.select_by.multiples = false;
        grid.select_by.text = "dr".into();
        grid.reselect_by(&facts);
        assert!(grid.selected().is_empty(), "under three letters");
        grid.select_by.text = "druid".into();
        grid.reselect_by(&facts);
        assert_eq!(grid.selected()[0].name, "Llanowar Elves");
        grid.select_by.text = "{4}".into();
        grid.reselect_by(&facts);
        assert_eq!(grid.selected()[0].name, "Hill Giant");
        // Taking cards out leaves no empty column behind.
        let ids: Vec<u64> = grid.selected().iter().map(|card| card.id).collect();
        let taken = grid.take(&ids);
        assert_eq!(taken.len(), 1);
        assert_eq!(grid.columns(), 2);
    }

    #[test]
    fn drops_land_where_stock_puts_them() {
        let facts = facts();
        let mut grid = Grid::new(Role::Main, GridSort::ManaValue, false);
        grid.load(None, &deck(), &facts);
        let g = Geometry::of(grid.card_size);
        // In the gap before the second column: a new column there.
        assert_eq!(
            grid.drop_at(g, Pos2::new(g.width + g.pad + 2.0, g.label + 5.0)),
            DropAt::Column { row: 0, col: 1 }
        );
        // On the second card of the second stack.
        assert_eq!(
            grid.drop_at(
                g,
                Pos2::new(g.pad * 2.0 + g.width * 1.5, g.label + g.strip * 1.2)
            ),
            DropAt::Stack {
                row: 0,
                col: 1,
                index: 1
            }
        );
        // Past the last column: a new column after it; below the rows: a new row.
        assert_eq!(
            grid.drop_at(g, Pos2::new(10_000.0, g.label + 5.0)),
            DropAt::Stack {
                row: 0,
                col: 3,
                index: 0
            }
        );
        assert!(matches!(
            grid.drop_at(g, Pos2::new(g.pad + 5.0, 10_000.0)),
            DropAt::Stack { row: 1, .. }
        ));
        let forest = grid.cards().next().unwrap().clone();
        grid.place(
            vec![forest],
            DropAt::Stack {
                row: 1,
                col: 0,
                index: 0,
            },
            true,
        );
        assert_eq!(grid.rows.len(), 2, "a second row for the moved card");
    }
}
