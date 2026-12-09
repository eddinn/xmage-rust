use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::catalogue::{Face, Printing};

const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
// XMage 1.4.63 checks this limit on each imported line.
const XMAGE_COPIES_PER_LINE: u16 = 99;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Main,
    Sideboard,
}

impl Zone {
    fn layout_prefix(self) -> &'static str {
        match self {
            Self::Main => "LAYOUT MAIN:",
            Self::Sideboard => "LAYOUT SIDEBOARD:",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Deck {
    pub id: String,
    pub name: String,
    pub author: String,
    main: Section,
    sideboard: Section,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Section {
    pub entries: Vec<Entry>,
    layout: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Entry {
    pub set_code: String,
    pub number: String,
    pub name: String,
    pub quantity: u16,
}

impl Entry {
    fn same_printing(&self, other: &Self) -> bool {
        self.set_code.eq_ignore_ascii_case(&other.set_code)
            && self.number == other.number
            && self.name.to_lowercase() == other.name.to_lowercase()
    }
}

impl Section {
    /// The stock deck editor's layout line, after `LAYOUT MAIN:` or `LAYOUT SIDEBOARD:`, while
    /// the section is as the file had it.
    pub fn layout(&self) -> Option<&str> {
        self.layout.as_deref()
    }

    pub fn set_layout(&mut self, layout: Option<String>) {
        self.layout = layout;
    }

    pub fn total(&self) -> u64 {
        self.entries
            .iter()
            .map(|entry| u64::from(entry.quantity))
            .sum()
    }

    pub fn set_quantity(&mut self, index: usize, quantity: u16) {
        if quantity == 0 {
            self.entries.remove(index);
        } else {
            self.entries[index].quantity = quantity;
        }
        self.layout = None;
    }

    fn accumulate(&mut self, entry: Entry) -> Result<()> {
        if let Some(previous) = self
            .entries
            .iter_mut()
            .find(|previous| previous.same_printing(&entry))
        {
            previous.quantity = previous
                .quantity
                .checked_add(entry.quantity)
                .context("too many copies of that printing")?;
        } else {
            self.entries.push(entry);
        }
        Ok(())
    }
}

impl Deck {
    pub fn new(name: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            author: String::new(),
            main: Section::default(),
            sideboard: Section::default(),
        }
    }

    pub fn section(&self, zone: Zone) -> &Section {
        match zone {
            Zone::Main => &self.main,
            Zone::Sideboard => &self.sideboard,
        }
    }

    pub fn section_mut(&mut self, zone: Zone) -> &mut Section {
        match zone {
            Zone::Main => &mut self.main,
            Zone::Sideboard => &mut self.sideboard,
        }
    }

    pub fn add_printing(&mut self, zone: Zone, entry: Entry) -> Result<()> {
        let section = self.section_mut(zone);
        section.accumulate(entry)?;
        section.layout = None;
        Ok(())
    }

    /// Switches the copies of one printing to another printing of the same card, joining any
    /// copies of that printing already there.
    pub fn reprint(
        &mut self,
        zone: Zone,
        (set, number): (&str, &str),
        (new_set, new_number): (&str, &str),
    ) -> Result<()> {
        let section = self.section_mut(zone);
        let index = section
            .entries
            .iter()
            .position(|entry| entry.set_code.eq_ignore_ascii_case(set) && entry.number == number)
            .context("that printing is no longer in the deck")?;
        let mut entry = section.entries.remove(index);
        entry.set_code = new_set.to_owned();
        entry.number = new_number.to_owned();
        section.accumulate(entry)?;
        section.layout = None;
        Ok(())
    }

    pub fn count_printing(&self, zone: Zone, set: &str, number: &str) -> u64 {
        self.section(zone)
            .entries
            .iter()
            .filter(|entry| entry.set_code.eq_ignore_ascii_case(set) && entry.number == number)
            .map(|entry| u64::from(entry.quantity))
            .sum()
    }

    pub fn move_copy(&mut self, from: Zone, index: usize) -> Result<()> {
        let entry = self
            .section(from)
            .entries
            .get(index)
            .context("card no longer in this section")?;
        let remaining = entry
            .quantity
            .checked_sub(1)
            .context("card has no copies to move")?;
        let mut copy = entry.clone();
        copy.quantity = 1;
        let to = match from {
            Zone::Main => Zone::Sideboard,
            Zone::Sideboard => Zone::Main,
        };
        self.section_mut(to).accumulate(copy)?;
        self.section_mut(to).layout = None;
        self.section_mut(from).set_quantity(index, remaining);
        Ok(())
    }

    pub fn same_pool(&self, other: &Deck) -> bool {
        self.pool() == other.pool()
    }

    pub(crate) fn pool(&self) -> BTreeMap<(String, &str), u64> {
        let mut counts = BTreeMap::new();
        for entry in self.main.entries.iter().chain(&self.sideboard.entries) {
            *counts
                .entry((entry.set_code.to_ascii_uppercase(), entry.number.as_str()))
                .or_insert(0) += u64::from(entry.quantity);
        }
        counts
    }

    pub fn with_match_view(
        &self,
        name: String,
        sections: [Vec<(String, String)>; 2],
    ) -> Result<Deck> {
        let mut deck = Self::new(name);
        for (zone, printings) in [Zone::Main, Zone::Sideboard].into_iter().zip(sections) {
            for (set, number) in printings {
                let entry = self
                    .main
                    .entries
                    .iter()
                    .chain(&self.sideboard.entries)
                    .find(|entry| {
                        entry.set_code.eq_ignore_ascii_case(&set) && entry.number == number
                    })
                    .with_context(|| {
                        format!(
                            "XMage returned a printing outside the submitted deck ({set}:{number})"
                        )
                    })?;
                let mut copy = entry.clone();
                copy.quantity = 1;
                deck.section_mut(zone).accumulate(copy)?;
            }
        }
        ensure!(
            self.same_pool(&deck),
            "XMage returned a different set of cards for sideboarding"
        );
        Ok(deck)
    }

    pub fn add(
        &mut self,
        zone: Zone,
        printing: &Printing,
        faces: &[Face],
        quantity: u16,
    ) -> Result<()> {
        ensure!(quantity > 0, "select at least one copy");
        ensure!(!printing.token, "choose a card printing for your deck");
        let section = self.section_mut(zone);
        section.accumulate(Entry {
            set_code: printing.set_code.to_ascii_uppercase(),
            number: printing.number.clone(),
            name: xmage_card_name(&printing.name, faces).to_owned(),
            quantity,
        })?;
        section.layout = None;
        Ok(())
    }

    pub fn read_dck(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut bytes = Vec::new();
        file.take((MAX_FILE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_FILE_BYTES, "the .dck file exceeds 2 MiB");
        let text = std::str::from_utf8(&bytes).context("the .dck file is not valid UTF-8")?;
        let filename = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Imported deck");
        Self::parse(text, filename)
    }

    pub fn parse(text: &str, fallback_name: &str) -> Result<Self> {
        let deck = Self::parse_saved(text, fallback_name)?;
        ensure!(
            deck.main.total() > 0 || deck.sideboard.total() > 0,
            "the .dck file contains no card entries"
        );
        Ok(deck)
    }

    /// A deck from the decks folder, which may hold a deck without cards yet.
    pub fn parse_saved(text: &str, fallback_name: &str) -> Result<Self> {
        let mut deck = Self::new(fallback_name.to_owned());
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            deck.read_dck_line(line.trim())
                .with_context(|| format!(".dck line {}", index + 1))?;
        }
        Ok(deck)
    }

    fn read_dck_line(&mut self, line: &str) -> Result<()> {
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            return Ok(());
        }
        if let Some(name) = line.strip_prefix("NAME:") {
            self.name = name.trim().to_owned();
            return Ok(());
        }
        if let Some(author) = line.strip_prefix("AUTHOR:") {
            self.author = author.trim().to_owned();
            return Ok(());
        }
        for zone in [Zone::Main, Zone::Sideboard] {
            if let Some(layout) = line.strip_prefix(zone.layout_prefix()) {
                self.section_mut(zone).layout = Some(layout.to_owned());
                return Ok(());
            }
        }

        let (zone, contents) = line
            .strip_prefix("SB:")
            .map_or((Zone::Main, line), |sideboard| {
                (Zone::Sideboard, sideboard.trim())
            });
        let (quantity, rest) = contents
            .split_once('[')
            .context("expected quantity and [SET:number]")?;
        let quantity: u16 = quantity.trim().parse().context("invalid card quantity")?;
        ensure!(quantity > 0, "card quantity must be positive");
        let (printing, name) = rest
            .split_once(']')
            .context("missing closing ] after printing")?;
        let (set, number) = printing.split_once(':').context("expected [SET:number]")?;
        // A .dck_info line's card info follows the name after " ;; ".
        let name = name.split(" ;; ").next().unwrap_or(name);
        let (set, number, name) = (set.trim(), number.trim(), name.trim());
        ensure!(
            !set.is_empty() && !number.is_empty() && !number.contains(':') && !name.is_empty(),
            "expected a set code, collector number, and card name"
        );
        self.section_mut(zone).accumulate(Entry {
            set_code: set.to_owned(),
            number: number.to_owned(),
            name: name.to_owned(),
            quantity,
        })
    }

    /// Writes an export of the deck, such as its `.dck` or MTGO text, safely: to a temporary
    /// file beside the target that then takes its place, replacing a file only when `replace`.
    pub fn export_text(&self, path: &Path, text: &str, replace: bool) -> Result<()> {
        ensure!(
            self.main.total() > 0 || self.sideboard.total() > 0,
            "add a card before exporting"
        );
        write_text(path, text, replace)
    }
}

/// Writes a file whole through a temporary file beside it, so a failure leaves the old one;
/// with `replace` false an existing file is refused.
pub fn write_text(path: &Path, text: &str, replace: bool) -> Result<()> {
    {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let builder = &mut tempfile::Builder::new();
        // A temporary file starts readable by its owner alone. The export is an ordinary file,
        // so it gets the permissions the umask allows any new file.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let mut temporary = builder
            .tempfile_in(parent)
            .with_context(|| format!("creating an export in {}", parent.display()))?;
        temporary.write_all(text.as_bytes())?;
        temporary.as_file().sync_all()?;
        if replace {
            temporary
                .persist(path)
                .with_context(|| format!("replacing {}", path.display()))?;
        } else {
            temporary
                .persist_noclobber(path)
                .with_context(|| format!("creating {}", path.display()))?;
        }
        Ok(())
    }
}

impl Deck {
    /// The deck as XMage's `.dck` text.
    pub fn dck_text(&self) -> String {
        let mut bytes = Vec::new();
        // Writing to memory can't fail.
        let _ = self.write_dck(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The deck as stock's `.dck_info` (`XmageInfoDeckExporter`): each printing once with its
    /// copies, and after the name, the card's colour, types and mana value as XMage words
    /// them; a card not in the catalogue has its line without them.
    pub fn dck_info_text(&self, info: &dyn Fn(&Entry) -> Option<CardInfo>) -> String {
        let mut text = String::new();
        if !self.name.trim().is_empty() {
            text.push_str(&format!("NAME:{}\n", single_line(&self.name)));
        }
        if !self.author.trim().is_empty() {
            text.push_str(&format!("AUTHOR:{}\n", single_line(&self.author)));
        }
        for zone in [Zone::Main, Zone::Sideboard] {
            let prefix = if zone == Zone::Sideboard { "SB: " } else { "" };
            for entry in &self.section(zone).entries {
                let line = format!(
                    "{prefix}{} [{}:{}] {}",
                    entry.quantity, entry.set_code, entry.number, entry.name
                );
                match info(entry) {
                    Some(card) => text.push_str(&format!(
                        "{line} ;; {} ;; {} ;; {} \n",
                        card.colour, card.types, card.mana_value
                    )),
                    None => text.push_str(&format!("{line}\n")),
                }
            }
        }
        for zone in [Zone::Main, Zone::Sideboard] {
            if let Some(layout) = &self.section(zone).layout {
                text.push_str(&format!("{}{layout}\n", zone.layout_prefix()));
            }
        }
        text
    }

    fn write_dck(&self, mut output: impl Write) -> Result<()> {
        if !self.name.trim().is_empty() {
            writeln!(output, "NAME:{}", single_line(&self.name))?;
        }
        if !self.author.trim().is_empty() {
            writeln!(output, "AUTHOR:{}", single_line(&self.author))?;
        }
        for zone in [Zone::Main, Zone::Sideboard] {
            let prefix = if zone == Zone::Sideboard { "SB: " } else { "" };
            for entry in &self.section(zone).entries {
                let mut remaining = entry.quantity;
                while remaining > 0 {
                    let count = remaining.min(XMAGE_COPIES_PER_LINE);
                    writeln!(
                        output,
                        "{prefix}{count} [{}:{}] {}",
                        entry.set_code, entry.number, entry.name
                    )?;
                    remaining -= count;
                }
            }
        }
        for zone in [Zone::Main, Zone::Sideboard] {
            if let Some(layout) = &self.section(zone).layout {
                writeln!(output, "{}{layout}", zone.layout_prefix())?;
            }
        }
        Ok(())
    }
}

/// A card's information in a `.dck_info` line: XMage's colour description ("white", or
/// "multicolored"), its types as a list ("[Artifact, Creature]"), and its mana value.
pub struct CardInfo {
    pub colour: &'static str,
    pub types: String,
    pub mana_value: u32,
}

impl CardInfo {
    /// From the catalogue's colour letters, front type line and mana value.
    pub fn new(colours: &str, type_line: &str, mana_value: f64) -> Self {
        let colour = match colours {
            "W" => "white",
            "U" => "blue",
            "B" => "black",
            "R" => "red",
            "G" => "green",
            "" => "colorless",
            _ => "multicolored",
        };
        let front = type_line.split(" // ").next().unwrap_or_default();
        let kinds = front.split(" — ").next().unwrap_or_default();
        let types: Vec<&str> = kinds
            .split_whitespace()
            .filter(|word| crate::card_sort::CARD_TYPES.contains(word))
            .collect();
        Self {
            colour,
            types: format!("[{}]", types.join(", ")),
            mana_value: mana_value.max(0.0) as u32,
        }
    }
}

pub fn xmage_card_name<'a>(name: &'a str, faces: &'a [Face]) -> &'a str {
    let Some((front, _)) = name.split_once(" // ") else {
        return name;
    };
    if let [face] = faces {
        // XMage keeps both names for split spells and Rooms. Adventure and flip
        // cards have one physical face too, so distinguish them by their types.
        let split_spell = face.type_line.split(" // ").all(|part| {
            let kind = part.split(" — ").next().unwrap_or_default();
            (kind.ends_with("Instant") || kind.ends_with("Sorcery")) && !part.contains("Adventure")
        });
        let room = face
            .type_line
            .split(" // ")
            .all(|part| part.ends_with(" — Room"));
        if split_spell || room {
            return name;
        }
    }
    front
}

fn single_line(text: &str) -> String {
    text.trim().replace(['\r', '\n'], " ")
}

pub fn local_path(input: &str) -> Result<PathBuf> {
    let path = input.trim().trim_matches('"');
    ensure!(!path.is_empty(), "enter a file path");
    let bytes = path.as_bytes();
    if cfg!(target_os = "linux")
        && std::env::var_os("WSL_DISTRO_NAME").is_some()
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
    {
        let converted = std::process::Command::new("wslpath")
            .args(["-u", path])
            .output()
            .context("converting the Windows path")?;
        ensure!(
            converted.status.success(),
            "cannot find that Windows path from WSL"
        );
        return Ok(PathBuf::from(String::from_utf8(converted.stdout)?.trim()));
    }
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::{KindFilter, Store};

    #[test]
    fn dck_round_trip_preserves_sections_and_unmodified_layout() -> Result<()> {
        let fixture = concat!(
            "\u{feff}NAME:Édition test\r\nAUTHOR:Local tester\r\n",
            "99 [QA:12a] Sample Card\r\n1 [qa:12a] Sample Card\r\n",
            "SB: 3 [OTHER:7+] Unlisted Printing\r\n",
            "LAYOUT MAIN:(1,1)original|([QA:12a])\r\nLAYOUT SIDEBOARD:\r\n",
        );
        let deck = Deck::parse(fixture, "Fallback")?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("round-trip.dck");
        deck.export_text(&path, &deck.dck_text(), false)?;
        assert!(deck.export_text(&path, &deck.dck_text(), false).is_err());
        // An export is an ordinary file: the umask decides who reads it, not the temporary file.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            let status = std::fs::read_to_string("/proc/self/status")?;
            let umask = status
                .lines()
                .find_map(|line| line.strip_prefix("Umask:"))
                .map(|mask| u32::from_str_radix(mask.trim(), 8))
                .transpose()?
                .expect("Linux reports the umask");
            let mode = std::fs::metadata(&path)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o666 & !umask);
        }
        let mut reopened = Deck::read_dck(&path)?;
        assert_eq!(reopened.name, "Édition test");
        assert_eq!(reopened.author, "Local tester");
        assert_eq!(reopened.main, deck.main);
        assert_eq!(reopened.sideboard, deck.sideboard);
        assert_eq!(reopened.main.entries[0].quantity, 100);
        reopened.section_mut(Zone::Main).set_quantity(0, 40);
        assert!(reopened.main.layout.is_none());
        assert_eq!(reopened.sideboard.layout, Some(String::new()));
        Ok(())
    }

    #[test]
    fn xmage_uses_front_face_names_for_adventures_and_double_faced_cards() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let catalogue_path = directory.path().join("cards.jsonl");
        std::fs::write(
            &catalogue_path,
            concat!(
                r#"{"id":"00000000-0000-4000-8000-000000000001","name":"Bonecrusher Giant // Stomp","set":"eld","set_name":"Throne of Eldraine","collector_number":"115","layout":"adventure","type_line":"Creature — Giant // Instant — Adventure"}"#,
                "\n",
                r#"{"id":"00000000-0000-4000-8000-000000000002","name":"Delver of Secrets // Insectile Aberration","set":"isd","set_name":"Innistrad","collector_number":"51","layout":"transform","card_faces":[{"name":"Delver of Secrets","type_line":"Creature — Human Wizard","image_uris":{}},{"name":"Insectile Aberration","type_line":"Creature — Human Insect","image_uris":{}}]}"#,
                "\n",
                r#"{"id":"00000000-0000-4000-8000-000000000003","name":"Connive // Concoct","set":"grn","set_name":"Guilds of Ravnica","collector_number":"222","layout":"split","type_line":"Sorcery // Sorcery"}"#,
                "\n",
            ),
        )?;
        store.import_file(&catalogue_path)?;

        let mut deck = Deck::new("Multiface printing test".to_owned());
        for (query, expected_name) in [
            ("Bonecrusher Giant", "Bonecrusher Giant"),
            ("Delver of Secrets", "Delver of Secrets"),
            ("Connive // Concoct", "Connive // Concoct"),
        ] {
            let filter = crate::catalogue::SearchFilter {
                kind: KindFilter::Cards,
                ..Default::default()
            };
            let (printings, _) = store.search(query, &filter, 0)?;
            let [printing] = printings.as_slice() else {
                anyhow::bail!("expected exactly one printing for {query}");
            };
            deck.add(Zone::Main, printing, &store.faces(&printing.id)?, 1)?;
            let entry = deck.main.entries.last().context("missing deck entry")?;
            assert_eq!(entry.name, expected_name);
            assert!(store.has_printing(entry)?);
        }

        let path = directory.path().join("multiface.dck");
        deck.export_text(&path, &deck.dck_text(), false)?;
        assert_eq!(Deck::read_dck(&path)?.main, deck.main);
        Ok(())
    }

    #[test]
    fn saved_deck_reopens_with_both_sections_after_database_close() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let expected = Deck::parse(
            "NAME:Restart test\n4 [QAC:1] Main Printing\nSB: 2 [QAC:2] Side Printing\n",
            "fallback",
        )?;
        let id = {
            let store = Store::open(directory.path())?;
            let (id, _) = store.save_deck(&expected, None)?;
            assert_eq!(
                id, "Restart test.dck",
                "a new deck's file is named after it"
            );
            id
        };
        let store = Store::open(directory.path())?;
        let (saved, revision) = store.active_deck()?.context("deck missing after reopen")?;
        assert_eq!(saved.id, id);
        assert_eq!(saved.name, expected.name);
        assert_eq!(saved.section(Zone::Main).total(), 4);
        assert_eq!(saved.section(Zone::Sideboard).total(), 2);
        let (again, revision) = store.save_deck(&saved, Some(revision))?;
        assert_eq!(again, id, "saved back to its own file");
        // Changed elsewhere meanwhile (another window, the stock client): refused.
        let file = directory.path().join("decks").join(&id);
        std::fs::write(&file, "NAME:Restart test\n1 [QAC:1] Main Printing\n")?;
        assert!(store.save_deck(&saved, Some(revision)).is_err());
        assert_eq!(store.decks()?.len(), 1);
        Ok(())
    }
}
