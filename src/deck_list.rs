//! Deck lists in the formats the stock client reads and writes besides XMage's own `.dck`:
//! plain and MTGO text, MTG Arena (also Moxfield and Archidekt), Decked Builder or Apprentice
//! `.dec`, Magic Workstation `.mwdeck`, MTGO `.dek`, Cockatrice `.cod`, OCTGN `.o8d`, MTGJSON
//! `.json` and XMage draft logs. Reading follows the stock importers in
//! `Mage/src/main/java/mage/cards/decks/importer`, with a few lines they reject read as well
//! (section headings with counts, Arena's About and Companion sections). Names resolve against
//! the local catalogue, preferring a printing the list names.
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Result, ensure};

use crate::catalogue::{Face, Printing, Store};
use crate::deck::{Deck, Entry, Zone, xmage_card_name};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListCard {
    pub quantity: u16,
    pub name: String,
    pub set: Option<String>,
    pub number: Option<String>,
    pub sideboard: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DeckList {
    pub name: Option<String>,
    pub cards: Vec<ListCard>,
    pub problems: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Xmage,
    Text,
    Arena,
    Dec,
    Mwdeck,
    Dek,
    Cockatrice,
    Octgn,
    Mtgjson,
    DraftLog,
}

/// Every extension a deck file may have, for the open dialog.
pub const EXTENSIONS: &[&str] = &[
    "dck", "dck_info", "txt", "mtga", "dec", "mwdeck", "dek", "cod", "o8d", "json", "draft",
];

impl Format {
    /// How the editor names the format it read.
    pub fn label(self) -> &'static str {
        match self {
            Self::Xmage => "XMage deck",
            Self::Text => "plain or MTGO text",
            Self::Arena => "MTG Arena",
            Self::Dec => "Decked Builder deck",
            Self::Mwdeck => "Magic Workstation deck",
            Self::Dek => "MTGO deck",
            Self::Cockatrice => "Cockatrice deck",
            Self::Octgn => "OCTGN deck",
            Self::Mtgjson => "MTGJSON deck",
            Self::DraftLog => "XMage draft log",
        }
    }

    /// The format a file's extension names, as the stock client decides.
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            // Stock writes .dck_info, a .dck with each card's colour, types and mana value
            // after ";;", but has no reader for it; this client reads it as a .dck.
            "dck" | "dck_info" => Self::Xmage,
            "txt" => Self::Text,
            "mtga" => Self::Arena,
            "dec" => Self::Dec,
            "mwdeck" => Self::Mwdeck,
            "dek" => Self::Dek,
            "cod" => Self::Cockatrice,
            "o8d" => Self::Octgn,
            "json" => Self::Mtgjson,
            "draft" => Self::DraftLog,
            _ => return None,
        })
    }

    /// The format of pasted text: Arena when its first line looks like Arena's (as the stock
    /// clipboard import decides), XMage's own when its lines name printings in brackets, the XML
    /// and JSON formats by their markers, and plain text otherwise.
    pub fn guess(text: &str) -> Self {
        let text = text.trim_start_matches('\u{feff}').trim_start();
        if text.contains("<cockatrice_deck") {
            Self::Cockatrice
        } else if text.contains("<Cards ") {
            Self::Dek
        } else if text.contains("<section ") && text.contains("<deck") {
            Self::Octgn
        } else if text.starts_with('{') && text.contains("mainBoard") {
            Self::Mtgjson
        } else if text.lines().any(|line| line.starts_with("------ ")) && text.contains("--> ") {
            Self::DraftLog
        } else if text.lines().any(|line| {
            let line = line.trim();
            let line = line.strip_prefix("SB:").unwrap_or(line).trim();
            line.split_once(' ').is_some_and(|(count, rest)| {
                count.parse::<u16>().is_ok() && rest.starts_with('[') && rest.contains(':')
            })
        }) {
            Self::Xmage
        } else if is_arena(text) {
            Self::Arena
        } else {
            Self::Text
        }
    }
}

/// Reads a list in a format other than XMage's own.
pub fn parse(text: &str, format: Format) -> DeckList {
    let text = text.trim_start_matches('\u{feff}');
    let mut list = DeckList::default();
    match format {
        Format::Xmage | Format::Text => read_text(text, &mut list),
        Format::Arena => read_arena(text, &mut list),
        Format::Dec => read_dec(text, &mut list, false),
        Format::Mwdeck => read_dec(text, &mut list, true),
        Format::Dek => read_dek(text, &mut list),
        Format::Cockatrice => read_cockatrice(text, &mut list),
        Format::Octgn => read_octgn(text, &mut list),
        Format::Mtgjson => read_mtgjson(text, &mut list),
        Format::DraftLog => read_draft_log(text, &mut list),
    }
    if list.cards.is_empty() && list.problems.is_empty() {
        list.problems.push("no cards found in this list".into());
    }
    list
}

/// Plain characters for the accented and typographic ones some sites write, as XMage's
/// `CardNameUtil.normalizeCardName` does, and split-card names with XMage's " // ".
pub fn normal_name(name: &str) -> String {
    let mut name = name.trim().to_owned();
    for (from, to) in [
        ("&amp;", "//"),
        ("///", "//"),
        ("Æ", "Ae"),
        ("æ", "ae"),
        ("’", "'"),
        ("‘", "'"),
        ("“", "\""),
        ("”", "\""),
        ("†", "+"),
        ("★", "*"),
        ("꞉", ""),
        ("®", ""),
    ] {
        name = name.replace(from, to);
    }
    let name: String = name
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ō' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'É' => 'E',
            'Ó' => 'O',
            other => other,
        })
        .collect();
    // "Fire//Ice" and "Fire/Ice" are "Fire // Ice".
    let name = if name.contains("//") {
        name.split("//")
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" // ")
    } else if name.contains('/') {
        name.split('/')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" // ")
    } else {
        name
    };
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words the stock text importer skips as the first word of a line: section headings.
const HEADINGS: [&str; 12] = [
    "lands",
    "creatures",
    "planeswalkers",
    "other spells",
    "sideboard cards",
    "instant",
    "land",
    "enchantment",
    "artifact",
    "sorcery",
    "planeswalker",
    "creature",
];

fn is_heading(line: &str) -> bool {
    // "Creatures (24)" or "Instants:" as well as the stock headings.
    let word = line
        .split(['(', ':'])
        .next()
        .unwrap_or(line)
        .trim()
        .to_lowercase();
    let singular = word.strip_suffix('s').unwrap_or(&word);
    HEADINGS.contains(&word.as_str())
        || HEADINGS.contains(&singular)
        || matches!(
            word.as_str(),
            "deck" | "main" | "maindeck" | "main deck" | "mainboard"
        )
}

fn quantity(text: &str) -> Option<u16> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty()
        || text
            .chars()
            .any(|c| c.is_alphabetic() && c != 'x' && c != 'X')
    {
        return None;
    }
    digits.parse().ok()
}

fn add(
    list: &mut DeckList,
    quantity: u16,
    name: String,
    set: Option<String>,
    number: Option<String>,
    sideboard: bool,
    line: usize,
) {
    if !(1..100).contains(&quantity) {
        list.problems
            .push(format!("line {line}: {quantity} copies is out of range"));
        return;
    }
    list.cards.push(ListCard {
        quantity,
        name: normal_name(&name),
        set,
        number,
        sideboard,
    });
}

/// MTGO and plain text, as `TxtDeckImporter` reads it: one card per line with an optional
/// count, a sideboard after the first empty line unless a "//sideboard" or "SB:" line marks it,
/// comments after "//" or "#".
fn read_text(text: &str, list: &mut DeckList) {
    let marked = text.lines().any(|line| {
        let line = line.trim().to_lowercase();
        line.starts_with("//sideboard")
            || line.starts_with("sb:")
            || line.trim_end_matches(':') == "sideboard"
    });
    let mut sideboard = false;
    let mut cards_seen = false;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut line = line.trim();
        let lower = line.to_lowercase();
        if lower.starts_with("//") {
            if lower.starts_with("//sideboard") {
                sideboard = true;
            }
            continue;
        }
        if let Some(comment) = line.find('#') {
            line = line[..comment].trim();
        }
        if line.is_empty() {
            if cards_seen && !marked {
                sideboard = true;
            }
            continue;
        }
        if lower.trim_end_matches(':') == "sideboard" || lower.starts_with("sideboard (") {
            sideboard = true;
            continue;
        }
        if is_heading(line) {
            continue;
        }
        let (single_sideboard, line) = match line.strip_prefix("SB:") {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let line = line.replace('\t', " ");
        let (count, name) = match line.split_once(' ') {
            Some((first, rest)) => match quantity(first) {
                Some(count) => (count, rest.trim().to_owned()),
                None => (1, line.clone()),
            },
            None => (1, line.clone()),
        };
        cards_seen = true;
        add(
            list,
            count,
            name,
            None,
            None,
            sideboard || single_sideboard,
            number,
        );
    }
}

/// Whether text is an Arena list, as `MtgaImporter.isMTGA` decides from the first line.
pub fn is_arena(text: &str) -> bool {
    let first = text.lines().next().unwrap_or("").trim();
    let lower = first.to_lowercase();
    [
        "deck",
        "mainboard",
        "sideboard",
        "commander",
        "maybeboard",
        "companion",
        "about",
    ]
    .iter()
    .any(|heading| lower.starts_with(heading))
        || arena_line(first).is_some_and(|(_, _, set, _)| set.is_some())
}

/// "4 Lightning Bolt (STA) 42" or "4 Lightning Bolt": count, name, set and collector number.
fn arena_line(line: &str) -> Option<(u16, String, Option<String>, Option<String>)> {
    let line = line.replace(" *F*", "");
    let (count, rest) = line.trim().split_once(char::is_whitespace)?;
    let count: u16 = count.parse().ok()?;
    let rest = rest.trim();
    if let Some(open) = rest.rfind(" (")
        && let Some(close) = rest[open..].find(')').map(|close| open + close)
    {
        let set = &rest[open + 2..close];
        if !set.is_empty() && set.chars().all(|c| c.is_ascii_alphanumeric()) {
            let number = rest[close + 1..]
                .split_whitespace()
                .next()
                .map(str::to_owned);
            return Some((
                count,
                rest[..open].trim().to_owned(),
                Some(set.to_owned()),
                number,
            ));
        }
    }
    Some((count, rest.to_owned(), None, None))
}

/// MTG Arena, Moxfield and Archidekt, as `MtgaImporter` reads them: section headings, and an
/// empty line or the Sideboard, Commander, Companion or Maybeboard heading starts the cards
/// that go to XMage's sideboard. Arena's own DAR is XMage's DOM.
fn read_arena(text: &str, list: &mut DeckList) {
    let mut sideboard = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        let lower = line.to_lowercase();
        if lower.starts_with("deck") || lower.starts_with("mainboard") {
            sideboard = false;
            continue;
        }
        if lower.is_empty()
            || ["sideboard", "commander", "companion", "maybeboard"]
                .iter()
                .any(|heading| lower.starts_with(heading))
        {
            sideboard = true;
            continue;
        }
        if lower == "about" {
            continue;
        }
        if let Some(name) = line.strip_prefix("Name ") {
            list.name = Some(name.trim().to_owned());
            continue;
        }
        match arena_line(line) {
            Some((count, name, set, number)) => {
                let set = set.map(|set| {
                    if set.eq_ignore_ascii_case("DAR") {
                        "DOM".into()
                    } else {
                        set
                    }
                });
                add(list, count, name, set, number, sideboard, index + 1);
            }
            None => list
                .problems
                .push(format!("line {}: can't read \"{line}\"", index + 1)),
        }
    }
}

/// Decked Builder and Apprentice `.dec` ("4 Name", "SB: 4 Name"), and Magic Workstation
/// `.mwdeck`, which adds the set in brackets ("4 [M10] Name").
fn read_dec(text: &str, list: &mut DeckList, with_set: bool) {
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let (sideboard, line) = match line.strip_prefix("SB:") {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let Some((count, rest)) = line.split_once(' ') else {
            list.problems
                .push(format!("line {}: can't read \"{line}\"", index + 1));
            continue;
        };
        let Ok(count) = count.parse::<u16>() else {
            list.problems
                .push(format!("line {}: invalid count {count}", index + 1));
            continue;
        };
        let rest = rest.trim();
        let (set, name) = match (
            with_set,
            rest.strip_prefix('[').and_then(|rest| rest.split_once(']')),
        ) {
            (true, Some((set, name))) => (
                Some(set.trim().to_owned()).filter(|set| !set.is_empty()),
                name.trim(),
            ),
            _ => (None, rest),
        };
        add(
            list,
            count,
            name.to_owned(),
            set,
            None,
            sideboard,
            index + 1,
        );
    }
}

fn unescape_xml(text: &str) -> String {
    let mut output = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'");
    output = output.replace("&amp;", "&");
    output
}

/// Every tag in XML text with its attributes and the text after it, enough for the deck
/// formats, which nest no further than a section of cards.
fn xml_tags(text: &str) -> Vec<(String, HashMap<String, String>, String)> {
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>').map(|close| open + close) else {
            break;
        };
        let inside = rest[open + 1..close].trim_end_matches('/');
        rest = &rest[close + 1..];
        if inside.starts_with(['?', '!', '/']) {
            continue;
        }
        let (name, mut attributes_text) = inside
            .split_once(char::is_whitespace)
            .unwrap_or((inside, ""));
        let mut attributes = HashMap::new();
        while let Some(equals) = attributes_text.find('=') {
            let key = attributes_text[..equals].trim().to_owned();
            let after = attributes_text[equals + 1..].trim_start();
            let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                break;
            };
            let Some(end) = after[1..].find(quote) else {
                break;
            };
            attributes.insert(key, unescape_xml(&after[1..1 + end]));
            attributes_text = &after[end + 2..];
        }
        let content = rest[..rest.find('<').unwrap_or(rest.len())].trim();
        tags.push((name.to_owned(), attributes, unescape_xml(content)));
    }
    tags
}

/// MTGO's `.dek`: `<Cards Quantity="4" Sideboard="false" Name="Lightning Bolt" />`.
fn read_dek(text: &str, list: &mut DeckList) {
    for (tag, attributes, _) in xml_tags(text) {
        if tag != "Cards" {
            continue;
        }
        let name = attributes.get("Name").cloned().unwrap_or_default();
        match attributes
            .get("Quantity")
            .and_then(|count| count.parse().ok())
        {
            Some(count) => {
                let sideboard = attributes
                    .get("Sideboard")
                    .is_some_and(|side| side == "true");
                add(list, count, name, None, None, sideboard, 0);
            }
            None => list.problems.push(format!("invalid count for {name}")),
        }
    }
}

/// Cockatrice's `.cod`: cards in the "main" and "side" zones, the deck's name in `deckname`.
fn read_cockatrice(text: &str, list: &mut DeckList) {
    let mut zone = String::new();
    for (tag, attributes, content) in xml_tags(text) {
        match tag.as_str() {
            "deckname" if !content.is_empty() => list.name = Some(content),
            "zone" => zone = attributes.get("name").cloned().unwrap_or_default(),
            "card" if zone == "main" || zone == "side" => {
                let count = attributes
                    .get("number")
                    .and_then(|count| count.parse::<u16>().ok())
                    .unwrap_or(1)
                    .clamp(1, 99);
                let name = attributes.get("name").cloned().unwrap_or_default();
                add(list, count, name, None, None, zone == "side", 0);
            }
            _ => {}
        }
    }
}

/// OCTGN's `.o8d`: cards in the Main and Sideboard sections, each name as the tag's text.
fn read_octgn(text: &str, list: &mut DeckList) {
    let mut section = String::new();
    for (tag, attributes, content) in xml_tags(text) {
        match tag.as_str() {
            "section" => section = attributes.get("name").cloned().unwrap_or_default(),
            "card" if section == "Main" || section == "Sideboard" => {
                let count = attributes
                    .get("qty")
                    .and_then(|count| count.parse::<u16>().ok())
                    .unwrap_or(1)
                    .clamp(1, 99);
                add(list, count, content, None, None, section == "Sideboard", 0);
            }
            _ => {}
        }
    }
}

/// An MTGJSON deck: its name, and main board, sideboard and commanders (to XMage's sideboard)
/// with each card's set.
fn read_mtgjson(text: &str, list: &mut DeckList) {
    let json: serde_json::Value = match serde_json::from_str(text) {
        Ok(json) => json,
        Err(error) => {
            list.problems.push(format!("not an MTGJSON deck: {error}"));
            return;
        }
    };
    let data = &json["data"];
    if let Some(name) = data["name"].as_str().filter(|name| !name.is_empty()) {
        list.name = Some(name.to_owned());
    }
    let deck_set = data["code"].as_str().unwrap_or("");
    for (board, sideboard) in [
        ("mainBoard", false),
        ("sideBoard", true),
        ("commander", true),
    ] {
        for card in data[board].as_array().into_iter().flatten() {
            let name = card["name"].as_str().unwrap_or("").to_owned();
            let set = card["setCode"]
                .as_str()
                .filter(|set| !set.is_empty())
                .unwrap_or(deck_set);
            let count = card["count"].as_u64().unwrap_or(1).min(99) as u16;
            let number = card["number"].as_str().map(str::to_owned);
            add(
                list,
                count,
                name,
                Some(set.to_owned()).filter(|set| !set.is_empty()),
                number,
                sideboard,
                0,
            );
        }
    }
}

/// An XMage draft log: "------ SET ------" before each pack's picks, "--> Name" for each pick.
fn read_draft_log(text: &str, list: &mut DeckList) {
    let mut set = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(code) = line
            .strip_prefix("------ ")
            .and_then(|rest| rest.strip_suffix(" ------"))
        {
            set = Some(code.trim().to_owned());
        } else if let Some(name) = line.strip_prefix("--> ") {
            add(list, 1, name.to_owned(), set.clone(), None, false, 0);
        }
    }
}

/// A list with its cards matched to catalogue printings.
pub struct Resolved {
    pub deck: Deck,
    /// Cards the catalogue doesn't know, and other problems reading the list.
    pub problems: Vec<String>,
    pub cards: u64,
}

/// A lowercase, plain form of a card name for matching.
fn fold(name: &str) -> String {
    normal_name(name).to_lowercase()
}

/// Matches each card to a printing: the printing the list names when the catalogue has it, the
/// card in the named set, or the preferred printing (`Store::preferred_printing`). Names match
/// without accents or case, and two-faced cards by their front face too.
pub fn resolve(list: DeckList, name: &str, store: &Store) -> Result<Resolved> {
    let mut names: HashMap<String, String> = HashMap::new();
    let catalogue = store.card_names()?;
    ensure!(
        !catalogue.is_empty(),
        "the card catalogue is empty; download it first"
    );
    for card in &catalogue {
        names.insert(fold(card), card.clone());
    }
    for card in &catalogue {
        if let Some((front, _)) = card.split_once(" // ") {
            names.entry(fold(front)).or_insert_with(|| card.clone());
        }
    }
    let mut deck = Deck::new(list.name.clone().unwrap_or_else(|| name.to_owned()));
    let mut problems = list.problems;
    let mut cards = 0;
    for card in list.cards {
        let wanted = fold(&card.name);
        let matches = |printing: &Printing, faces: &[Face]| {
            fold(&printing.name) == wanted
                || fold(xmage_card_name(&printing.name, faces)) == wanted
                || printing
                    .name
                    .split_once(" // ")
                    .is_some_and(|(front, _)| fold(front) == wanted)
        };
        let named = names.get(&wanted);
        let by_number = match (&card.set, &card.number) {
            (Some(set), Some(number)) => store
                .card_by_printing_full(set, number)?
                .filter(|(printing, faces)| matches(printing, faces)),
            _ => None,
        };
        let by_set = match (by_number.is_none(), &card.set, named) {
            (true, Some(set), Some(name)) => store.printing_in_set(name, set)?,
            _ => None,
        };
        let found = match (by_number.or(by_set), named) {
            (Some(found), _) => Some(found),
            (None, Some(name)) => store.preferred_printing(name)?,
            (None, None) => None,
        };
        let Some((printing, faces)) = found else {
            problems.push(format!("not in the catalogue: {}", card.name));
            continue;
        };
        let zone = if card.sideboard {
            Zone::Sideboard
        } else {
            Zone::Main
        };
        deck.add_printing(
            zone,
            Entry {
                set_code: printing.set_code.to_ascii_uppercase(),
                number: printing.number.clone(),
                name: xmage_card_name(&printing.name, &faces).to_owned(),
                quantity: card.quantity,
            },
        )?;
        cards += u64::from(card.quantity);
    }
    Ok(Resolved {
        deck,
        problems,
        cards,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Xmage,
    /// Stock's "XMage's deck format with information (*.dck_info)".
    XmageInfo,
    Mtgo,
    Arena,
}

impl ExportFormat {
    pub const ALL: [Self; 4] = [Self::Arena, Self::Mtgo, Self::Xmage, Self::XmageInfo];

    pub fn label(self) -> &'static str {
        match self {
            Self::Xmage => "XMage (.dck)",
            Self::XmageInfo => "XMage with information (.dck_info)",
            Self::Mtgo => "MTGO text (.txt)",
            Self::Arena => "MTG Arena (.mtga)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Xmage => "dck",
            Self::XmageInfo => "dck_info",
            Self::Mtgo => "txt",
            Self::Arena => "mtga",
        }
    }
}

/// The deck as text in a format other programs read. MTGO lists each name once with its total;
/// Arena lists each printing with its set and number under Deck and Sideboard headings, which
/// Arena and the stock Arena importer both read. XMage's DOM is Arena's DAR.
pub fn export(
    deck: &Deck,
    format: ExportFormat,
    info: &dyn Fn(&crate::deck::Entry) -> Option<crate::deck::CardInfo>,
) -> String {
    match format {
        ExportFormat::Xmage => return deck.dck_text(),
        ExportFormat::XmageInfo => return deck.dck_info_text(info),
        ExportFormat::Mtgo | ExportFormat::Arena => {}
    }
    let mut text = String::new();
    for (zone, heading) in [(Zone::Main, "Deck"), (Zone::Sideboard, "Sideboard")] {
        let entries = &deck.section(zone).entries;
        if entries.is_empty() {
            continue;
        }
        if format == ExportFormat::Arena {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(heading);
            text.push('\n');
        } else if zone == Zone::Sideboard {
            text.push('\n');
        }
        let mut names: Vec<(String, u32)> = Vec::new();
        for entry in entries {
            match format {
                ExportFormat::Arena => {
                    let set = entry.set_code.to_ascii_uppercase();
                    let set = if set == "DOM" { "DAR".to_owned() } else { set };
                    text.push_str(&format!(
                        "{} {} ({set}) {}\n",
                        entry.quantity, entry.name, entry.number
                    ));
                }
                _ => match names.iter_mut().find(|(name, _)| *name == entry.name) {
                    Some((_, total)) => *total += u32::from(entry.quantity),
                    None => names.push((entry.name.clone(), u32::from(entry.quantity))),
                },
            }
        }
        for (name, total) in names {
            text.push_str(&format!("{total} {name}\n"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(quantity: u16, name: &str, sideboard: bool) -> ListCard {
        ListCard {
            quantity,
            name: name.into(),
            set: None,
            number: None,
            sideboard,
        }
    }

    #[test]
    fn mtgo_text_puts_cards_after_the_first_empty_line_in_the_sideboard() {
        let list = parse(
            "// Burn\n4 Lightning Bolt\n4x Goblin Guide # fast\nCreatures (8)\n\n2 Smash to Smithereens\n",
            Format::Text,
        );
        assert_eq!(
            list.cards,
            [
                card(4, "Lightning Bolt", false),
                card(4, "Goblin Guide", false),
                card(2, "Smash to Smithereens", true)
            ]
        );
        assert!(list.problems.is_empty(), "{:?}", list.problems);
    }

    #[test]
    fn marked_sideboards_ignore_empty_lines() {
        let list = parse(
            "4 Opt\n\n1 Fire/Ice\nSB: 3 Negate\n//Sideboard\n1 Æther Vial\n",
            Format::Text,
        );
        assert_eq!(
            list.cards,
            [
                card(4, "Opt", false),
                card(1, "Fire // Ice", false),
                card(3, "Negate", true),
                card(1, "Aether Vial", true)
            ]
        );
    }

    #[test]
    fn arena_lists_read_sections_sets_and_numbers() {
        let text = "About\nName Izzet Spells\n\nDeck\n4 Accumulated Knowledge (A25) 40\n2 Adarkar Wastes (EOC) 147 *F*\n1 Llanowar Elves (DAR) 168\n\nSideboard\n2 Negate\n";
        assert!(is_arena(text));
        assert_eq!(Format::guess(text), Format::Arena);
        let list = parse(text, Format::Arena);
        assert_eq!(list.name.as_deref(), Some("Izzet Spells"));
        assert_eq!(
            list.cards[0],
            ListCard {
                quantity: 4,
                name: "Accumulated Knowledge".into(),
                set: Some("A25".into()),
                number: Some("40".into()),
                sideboard: false
            }
        );
        assert_eq!(
            list.cards[1].number.as_deref(),
            Some("147"),
            "foil marks are dropped"
        );
        assert_eq!(
            list.cards[2].set.as_deref(),
            Some("DOM"),
            "Arena's DAR is DOM"
        );
        assert_eq!(list.cards[3], card(2, "Negate", true));
    }

    #[test]
    fn pasted_text_is_recognised_by_its_shape() {
        assert_eq!(Format::guess("4 Lightning Bolt\n"), Format::Text);
        assert_eq!(Format::guess("4 Lightning Bolt (M10) 146\n"), Format::Arena);
        assert_eq!(
            Format::guess("NAME:Burn\n4 [M10:146] Lightning Bolt\n"),
            Format::Xmage
        );
        assert_eq!(
            Format::guess("<?xml version=\"1.0\"?><cockatrice_deck version=\"1\">"),
            Format::Cockatrice
        );
    }

    #[test]
    fn xml_and_json_formats_read_their_cards() {
        let dek = r#"<Deck><Cards CatID="1" Quantity="4" Sideboard="false" Name="Refuse/Cooperate" /><Cards CatID="2" Quantity="2" Sideboard="true" Name="Duress" /></Deck>"#;
        let list = parse(dek, Format::Dek);
        assert_eq!(
            list.cards,
            [
                card(4, "Refuse // Cooperate", false),
                card(2, "Duress", true)
            ]
        );

        let cod = r#"<cockatrice_deck version="1"><deckname>Rats &amp; Co</deckname><zone name="main"><card number="12" name="Swamp"/></zone><zone name="side"><card number="1" name="Duress"/></zone></cockatrice_deck>"#;
        let list = parse(cod, Format::Cockatrice);
        assert_eq!(list.name.as_deref(), Some("Rats & Co"));
        assert_eq!(
            list.cards,
            [card(12, "Swamp", false), card(1, "Duress", true)]
        );

        let o8d = r#"<deck><section name="Main" shared="False"><card qty="3" id="x">Opt</card></section><section name="Sideboard"><card qty="1" id="y">Negate</card></section></deck>"#;
        let list = parse(o8d, Format::Octgn);
        assert_eq!(list.cards, [card(3, "Opt", false), card(1, "Negate", true)]);

        let json = r#"{"data":{"name":"Starter","code":"M21","mainBoard":[{"name":"Opt","count":2,"setCode":"XLN","number":"65"}],"sideBoard":[{"name":"Negate","count":1}]}}"#;
        let list = parse(json, Format::Mtgjson);
        assert_eq!(list.name.as_deref(), Some("Starter"));
        assert_eq!(list.cards[0].set.as_deref(), Some("XLN"));
        assert_eq!(
            list.cards[1].set.as_deref(),
            Some("M21"),
            "the deck's set by default"
        );

        let mwdeck = "// Deck\n4 [M10] Lightning Bolt\nSB: 1 [ZEN] Burst Lightning\n";
        let list = parse(mwdeck, Format::Mwdeck);
        assert_eq!(list.cards[0].set.as_deref(), Some("M10"));
        assert!(list.cards[1].sideboard);

        let draft = "------ DOM ------\nPack 1 pick 1:\n--> Llanowar Elves\n    Opt\n";
        assert_eq!(
            parse(draft, Format::DraftLog).cards,
            [ListCard {
                set: Some("DOM".into()),
                ..card(1, "Llanowar Elves", false)
            }]
        );
    }

    #[test]
    fn names_resolve_to_preferred_or_named_printings() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let record = |id: u32,
                      name: &str,
                      set: &str,
                      number: &str,
                      set_type: &str,
                      released: &str,
                      extra: &str| {
            format!(
                r#"{{"id":"00000000-0000-0000-0000-{id:012}","name":"{name}","set":"{set}","set_name":"{set}","collector_number":"{number}","layout":"normal","type_line":"Instant","set_type":"{set_type}","released_at":"{released}"{extra}}}"#
            )
        };
        let lines = [
            record(1, "Lightning Bolt", "m10", "146", "core", "2009-07-17", ""),
            record(2, "Lightning Bolt", "a25", "141", "masters", "2018-03-16", ""),
            record(3, "Lightning Bolt", "plst", "9", "list", "2024-01-01", r#","promo":true"#),
            record(4, "Æther Vial", "dst", "91", "expansion", "2004-02-06", ""),
            r#"{"id":"00000000-0000-0000-0000-000000000005","name":"Delver of Secrets // Insectile Aberration","set":"isd","set_name":"Innistrad","collector_number":"51","layout":"transform","set_type":"expansion","released_at":"2011-09-30","card_faces":[{"name":"Delver of Secrets","type_line":"Creature — Human Wizard","image_uris":{"normal":"https://cards.scryfall.io/a.jpg"}},{"name":"Insectile Aberration","type_line":"Creature — Human Insect","image_uris":{"normal":"https://cards.scryfall.io/b.jpg"}}]}"#.to_owned(),
        ];
        let path = directory.path().join("catalogue.json");
        std::fs::write(&path, lines.join("\n"))?;
        store.import_file(&path)?;

        let list = parse(
            "4 Lightning Bolt\n1 Lightning Bolt (A25) 141\n1 Aether Vial\n2 Delver of Secrets\n1 Grizzly Wolves\n",
            Format::Arena,
        );
        let resolved = resolve(list, "Imported deck", &store)?;
        let entries: Vec<_> = resolved
            .deck
            .section(Zone::Main)
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.set_code.as_str(),
                    entry.number.as_str(),
                    entry.name.as_str(),
                    entry.quantity,
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("M10", "146", "Lightning Bolt", 4),
                ("A25", "141", "Lightning Bolt", 1),
                ("DST", "91", "Æther Vial", 1),
                ("ISD", "51", "Delver of Secrets", 2),
            ],
            "core sets before masters and promos; named printings kept; plain and front names match"
        );
        assert_eq!(resolved.cards, 8);
        assert_eq!(resolved.problems, ["not in the catalogue: Grizzly Wolves"]);
        Ok(())
    }

    #[test]
    fn exports_write_mtgo_and_arena_lines() {
        let mut deck = Deck::new("Burn".into());
        for (zone, set, number, name, quantity) in [
            (Zone::Main, "M10", "146", "Lightning Bolt", 3),
            (Zone::Main, "A25", "141", "Lightning Bolt", 1),
            (Zone::Main, "DOM", "168", "Llanowar Elves", 2),
            (Zone::Sideboard, "M19", "57", "Negate", 2),
        ] {
            deck.add_printing(
                zone,
                Entry {
                    set_code: set.into(),
                    number: number.into(),
                    name: name.into(),
                    quantity,
                },
            )
            .unwrap();
        }
        assert_eq!(
            export(&deck, ExportFormat::Mtgo, &|_| None),
            "4 Lightning Bolt\n2 Llanowar Elves\n\n2 Negate\n"
        );
        let arena = export(&deck, ExportFormat::Arena, &|_| None);
        assert_eq!(
            arena,
            "Deck\n3 Lightning Bolt (M10) 146\n1 Lightning Bolt (A25) 141\n2 Llanowar Elves (DAR) 168\n\nSideboard\n2 Negate (M19) 57\n"
        );
        // Arena's text reads back to the same cards.
        let list = parse(&arena, Format::guess(&arena));
        assert_eq!(list.cards.len(), 4);
        assert_eq!(list.cards[2].set.as_deref(), Some("DOM"));
        // Stock's .dck_info: the card's colour, types and mana value after the name.
        let info = |entry: &Entry| {
            (entry.name != "Negate").then(|| {
                crate::deck::CardInfo::new(
                    if entry.name == "Llanowar Elves" {
                        "G"
                    } else {
                        "R"
                    },
                    if entry.name == "Llanowar Elves" {
                        "Creature — Elf Druid"
                    } else {
                        "Instant"
                    },
                    1.0,
                )
            })
        };
        let text = export(&deck, ExportFormat::XmageInfo, &info);
        assert_eq!(
            text,
            "NAME:Burn\n3 [M10:146] Lightning Bolt ;; red ;; [Instant] ;; 1 \n\
             1 [A25:141] Lightning Bolt ;; red ;; [Instant] ;; 1 \n\
             2 [DOM:168] Llanowar Elves ;; green ;; [Creature] ;; 1 \n\
             SB: 2 [M19:57] Negate\n"
        );
        assert_eq!(
            Format::of_path(Path::new("burn.dck_info")),
            Some(Format::Xmage)
        );
        let read = Deck::parse(&text, "").unwrap();
        assert_eq!(
            read.section(Zone::Main).entries,
            deck.section(Zone::Main).entries,
            "the info after the names is left out"
        );
        assert_eq!(
            read.section(Zone::Sideboard).entries,
            deck.section(Zone::Sideboard).entries
        );
        assert_eq!(
            crate::deck::CardInfo::new("WU", "Artifact Creature — Golem", 4.0).types,
            "[Artifact, Creature]"
        );
        assert_eq!(
            crate::deck::CardInfo::new("WU", "", 0.0).colour,
            "multicolored"
        );
    }
}
