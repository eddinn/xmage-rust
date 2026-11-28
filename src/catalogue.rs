use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use flate2::read::MultiGzDecoder;
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::deck::{Deck, Entry, xmage_card_name};
use crate::game::GamePreferences;

const BULK_ENDPOINT: &str = "https://api.scryfall.com/bulk-data/default_cards";
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
// Scryfall serves card images from this host without rate limits; anything else is refused.
const CARD_IMAGE_HOST: &str = "cards.scryfall.io";
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_CATALOGUE_LINE: u64 = 512 * 1024;

pub const PAGE_SIZE: usize = 60;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_match_art_matches_the_printing_face_and_token() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let pixel = image::Rgba([20, 90, 70, 255]);
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(1, 1, pixel))
            .write_to(&mut bytes, ImageFormat::Png)?;

        let faces = |names: &[&str]| -> Result<String> {
            Ok(serde_json::to_string(
                &names
                    .iter()
                    .map(|name| CardText::default().into_face((*name).into()))
                    .collect::<Vec<_>>(),
            )?)
        };
        for (id, name, set, number, token, face, names) in [
            (
                "double",
                "Front // Reverse",
                "xqa",
                "1",
                false,
                1,
                &["Front", "Reverse"][..],
            ),
            (
                "token",
                "Saproling",
                "txqa",
                "2",
                true,
                0,
                &["Saproling"][..],
            ),
        ] {
            store.0.execute(
                "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text, faces)
                 VALUES (?, ?, ?, 'Fixture', ?, ?, '', ?)",
                params![id, name, set, number, token, faces(names)?],
            )?;
            store.0.execute(
                "INSERT INTO artwork (printing_id, face, bytes) VALUES (?, ?, ?)",
                params![id, face, bytes.get_ref()],
            )?;
        }
        let front = store.card_art("XQA", "1", "Front", false, 1)?.unwrap();
        assert_eq!((front.face, front.bytes.is_none()), (0, true));
        let reverse = store.card_art("XQA", "1", "Reverse", false, 1)?.unwrap();
        assert_eq!(reverse.face, 1);
        assert_eq!(
            decode_image(&reverse.bytes.unwrap())?.get_pixel(0, 0),
            &pixel
        );
        assert!(store.card_art("XQA", "2", "Saproling", true, 1)?.is_some());
        assert!(
            store
                .card_art("XQA", "2", "Saproling Token", true, 1)?
                .is_some()
        );
        assert!(
            store
                .card_art("XQA", "1", "Front Token", false, 1)?
                .is_none()
        );
        assert!(store.card_art("XQA", "2", "Saproling", false, 1)?.is_none());
        assert!(store.card_art("", "", "Reverse", false, 1)?.is_none());
        // Tokens XMage sends without a collector number pick their art variant by position.
        store.0.execute(
            "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text, faces)
             VALUES ('token-b', 'Saproling', 'txqa', 'Fixture', '12', 1, '', ?)",
            [faces(&["Saproling"])?],
        )?;
        let first = store
            .card_art("XQA", "", "Saproling Token", true, 1)?
            .unwrap();
        let second = store
            .card_art("XQA", "", "Saproling Token", true, 2)?
            .unwrap();
        let beyond = store
            .card_art("XQA", "", "Saproling Token", true, 9)?
            .unwrap();
        assert_eq!(
            (first.printing.as_str(), second.printing.as_str()),
            ("token", "token-b")
        );
        assert_eq!(beyond.printing, "token-b");
        assert!(store.card_art("XQA", "", "Front", false, 1)?.is_none());
        Ok(())
    }

    #[test]
    fn xmage_names_and_numbers_find_scryfall_pictures() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let image = |id: &str| format!("https://cards.scryfall.io/normal/front/a/b/{id}.jpg");
        let card = |id: u32, name: &str, set: &str, number: &str, layout: &str| {
            serde_json::json!({
                "id": format!("00000000-0000-0000-0000-{id:012}"), "name": name, "set": set,
                "set_name": "Fixture", "collector_number": number, "layout": layout,
                "image_uris": { "normal": image(&id.to_string()) },
            })
            .to_string()
        };
        let lines = [
            card(1, "Andúril, Flame of the West", "ltr", "236", "normal"),
            card(2, "Alive // Well", "dgm", "121", "split"),
            card(3, "Ajani, the Greathearted", "war", "184★", "normal"),
            card(4, "Huatli, Radiant Champion Emblem", "trix", "5", "emblem"),
        ]
        .join("\n");
        assert_eq!(store.import_lines(Cursor::new(lines))?, 4);
        let link = |set: &str, number: &str, name: &str, token: bool| -> Result<Option<String>> {
            Ok(store
                .card_art(set, number, name, token, 0)?
                .and_then(|art| art.link))
        };
        assert_eq!(
            link("LTR", "236", "Anduril, Flame of the West", false)?,
            Some(image("1")),
            "XMage writes the name without its accent"
        );
        assert_eq!(
            link("DGM", "121", "Well", false)?,
            Some(image("2")),
            "one half of a split card"
        );
        assert_eq!(
            link("WAR", "184*", "Ajani, the Greathearted", false)?,
            Some(image("3")),
            "XMage's * is Scryfall's ★"
        );
        assert_eq!(
            link("RIX", "", "Emblem Huatli", true)?,
            Some(image("4")),
            "an emblem, through the stock client's table"
        );
        assert_eq!(link("RIX", "", "Emblem Nobody", true)?, None);
        Ok(())
    }

    #[test]
    fn catalogue_import_keeps_scryfall_image_links_per_face() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let image = |id: &str| format!("https://cards.scryfall.io/normal/front/a/b/{id}.jpg");
        let lines = [
            serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000001", "name": "Plains", "set": "dom",
                "set_name": "Dominaria", "collector_number": "250", "layout": "normal",
                "image_uris": { "normal": image("1") },
            }),
            serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000002", "name": "Day // Night", "set": "xqa",
                "set_name": "Fixture", "collector_number": "7", "layout": "transform",
                "card_faces": [
                    { "name": "Day", "image_uris": { "normal": image("2a") } },
                    { "name": "Night", "image_uris": { "normal": image("2b") } },
                ],
            }),
            serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000003", "name": "Elsewhere", "set": "xqa",
                "set_name": "Fixture", "collector_number": "8", "layout": "normal",
                "image_uris": { "normal": "https://example.com/elsewhere.jpg" },
            }),
        ]
        .map(|line| line.to_string())
        .join("\n");
        assert_eq!(store.import_lines(Cursor::new(lines))?, 3);
        let plains = store.card_art("DOM", "250", "Plains", false, 1)?.unwrap();
        assert_eq!(plains.link, Some(image("1")));
        let night = store.card_art("XQA", "7", "Night", false, 1)?.unwrap();
        assert_eq!((night.face, night.link), (1, Some(image("2b"))));
        let elsewhere = store.card_art("XQA", "8", "Elsewhere", false, 1)?.unwrap();
        assert!(
            elsewhere.link.is_none(),
            "links off Scryfall's image host are dropped"
        );
        assert!(matches!(
            fetch_card_image("https://example.com/elsewhere.jpg"),
            Err(ImageFetchError::Failed(_))
        ));
        store.cache_image(&night.printing, night.face, b"cached")?;
        let cached = store.card_art("XQA", "7", "Night", false, 1)?.unwrap();
        assert_eq!(cached.bytes.as_deref(), Some(&b"cached"[..]));
        Ok(())
    }

    #[test]
    fn refreshed_catalogues_filter_and_keep_deck_rules() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        assert!(!store.has_card_rules()?);
        let record = |id: u32, name: &str, extra: &str| {
            format!(
                r#"{{"id":"00000000-0000-0000-0000-{id:012}","name":"{name}","set":"tst","set_name":"Test","collector_number":"{id}","layout":"normal"{extra}}}"#
            )
        };
        let lines = [
            record(
                1,
                "Lightning Bolt",
                r#","type_line":"Instant","mana_cost":"{R}","cmc":1.0,"colors":["R"],"color_identity":["R"],"rarity":"common","legalities":{"modern":"legal","standard":"not_legal"}"#,
            ),
            // An Art Series card of Lightning Bolt, after the card: no card of its own.
            r#"{"id":"00000000-0000-0000-0000-000000000006","name":"Lightning Bolt // Lightning Bolt","set":"atst","set_name":"Test Art Series","collector_number":"6","layout":"art_series","type_line":"Card // Card","cmc":0.0,"colors":[],"color_identity":[],"rarity":"common","legalities":{"modern":"not_legal","standard":"not_legal"},"card_faces":[{"name":"Lightning Bolt","type_line":"Card","image_uris":{"normal":"https://cards.scryfall.io/normal/front/a.jpg"}},{"name":"Lightning Bolt","type_line":"Card","image_uris":{"normal":"https://cards.scryfall.io/normal/back/a.jpg"}}]}"#.to_owned(),
            record(
                2,
                "Mountain",
                r#","type_line":"Basic Land — Mountain","cmc":0.0,"colors":[],"color_identity":["R"],"rarity":"common","legalities":{"modern":"legal","standard":"legal"}"#,
            ),
            record(
                3,
                "Relentless Rats",
                r#","type_line":"Creature — Rat","mana_cost":"{1}{B}{B}","cmc":3.0,"colors":["B"],"color_identity":["B"],"rarity":"uncommon","oracle_text":"A deck can have any number of cards named Relentless Rats.","legalities":{"modern":"legal"}"#,
            ),
            record(
                4,
                "Seven Dwarves",
                r#","type_line":"Creature — Dwarf","cmc":3.0,"colors":["R"],"rarity":"common","oracle_text":"A deck can have up to seven cards named Seven Dwarves.","legalities":{}"#,
            ),
            record(
                5,
                "Lurrus of the Dream-Den",
                r#","type_line":"Legendary Creature — Cat Nightmare","cmc":3.0,"colors":["W","B"],"color_identity":["B","W"],"rarity":"rare","oracle_text":"Companion — Each permanent card in your starting deck has mana value 2 or less.","legalities":{"modern":"banned"}"#,
            ),
        ];
        let path = directory.path().join("catalogue.json");
        fs::write(&path, lines.join("\n"))?;
        store.import_file(&path)?;
        assert!(store.has_card_rules()?);

        let names = |filter: SearchFilter| -> Result<Vec<String>> {
            Ok(store
                .search("", &filter, 0)?
                .0
                .into_iter()
                .map(|printing| printing.name)
                .collect())
        };
        let filter = |build: fn(&mut SearchFilter)| {
            let mut filter = SearchFilter::default();
            build(&mut filter);
            filter
        };
        assert_eq!(
            names(filter(|f| f.colours = "B".into()))?,
            ["Lurrus of the Dream-Den", "Relentless Rats"]
        );
        assert_eq!(names(filter(|f| f.colours = "C".into()))?, ["Mountain"]);
        assert_eq!(names(filter(|f| f.types = vec!["Land"]))?, ["Mountain"]);
        assert_eq!(
            names(filter(|f| f.mana_values = vec![1]))?,
            ["Lightning Bolt"]
        );
        assert_eq!(
            names(filter(|f| f.rarities = vec!["rare", "uncommon"]))?,
            ["Lurrus of the Dream-Den", "Relentless Rats"]
        );
        assert_eq!(
            names(filter(|f| f.format = Some("modern")))?,
            ["Lightning Bolt", "Mountain", "Relentless Rats"],
            "banned and unlisted cards drop out"
        );
        assert_eq!(
            names(filter(|f| f.set = Some("TST".into())))?,
            [
                "Lightning Bolt",
                "Mountain",
                "Relentless Rats",
                "Seven Dwarves",
                "Lurrus of the Dream-Den"
            ],
            "one set comes in collector-number order"
        );
        assert!(names(filter(|f| f.set = Some("xyz".into())))?.is_empty());
        assert_eq!(
            store.sets_newest_first()?,
            [("TST".to_owned(), "Test".to_owned())]
        );

        let rules = |name: &str| store.card_rules(name).map(Option::unwrap_or_default);
        assert_eq!(
            rules("Lightning Bolt")?
                .legal
                .get("modern")
                .map(String::as_str),
            Some("legal"),
            "an Art Series card of the same name leaves the card's rules"
        );
        assert_eq!(rules("Mountain")?.copies, Some(0), "basic lands");
        assert_eq!(rules("Relentless Rats")?.copies, Some(0));
        assert_eq!(rules("Seven Dwarves")?.copies, Some(7));
        assert_eq!(rules("Lightning Bolt")?.copies, None);
        let lurrus = rules("Lurrus of the Dream-Den")?;
        assert!(lurrus.companion);
        assert_eq!(lurrus.identity, "WB");
        assert_eq!(
            lurrus.legal.get("modern").map(String::as_str),
            Some("banned")
        );
        assert_eq!(
            rules("Lightning Bolt")?.legal.get("standard"),
            None,
            "not_legal is left out"
        );
        Ok(())
    }

    #[test]
    fn server_profiles_reopen_in_last_used_order() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        store.save_server_profile("one.example:17171", "FirstGuest")?;
        store.save_server_profile("two.example:17171", "SecondGuest")?;
        store.save_server_profile("ONE.example:17171", "LatestGuest")?;
        drop(store);

        let store = Store::open(directory.path())?;
        let profiles = store.server_profiles()?;
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].server, "one.example:17171");
        assert_eq!(profiles[0].username, "LatestGuest");
        assert_eq!(profiles[1].username, "SecondGuest");
        Ok(())
    }
}

pub fn default_directory() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    };
    Ok(base
        .context("could not find your local data directory; use --data-dir")?
        .join("xmage-rust"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KindFilter {
    #[default]
    All,
    Cards,
    Tokens,
}

/// Search filters beyond the text, as the stock card selector and MTG Arena's advanced filters
/// offer them. Each group narrows the results; within a group any choice matches. They need
/// the details a catalogue refresh stores.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchFilter {
    pub kind: KindFilter,
    /// Colour letters (WUBRG) and C for colourless; a card shows when it has any of them.
    pub colours: String,
    /// Card types, such as "Creature", matched in the type line.
    pub types: Vec<&'static str>,
    /// Scryfall's rarities: common, uncommon, rare, mythic.
    pub rarities: Vec<&'static str>,
    /// Mana values, 7 standing for 7 or more.
    pub mana_values: Vec<u8>,
    /// Scryfall's key for a format the card must be legal in.
    pub format: Option<&'static str>,
    /// One set's code in lower case, as the stock card viewer and MTG Arena's set filter
    /// browse a set; its cards then come in collector-number order.
    pub set: Option<String>,
}

impl SearchFilter {
    /// Whether any filter beyond the kind is on.
    pub fn narrows(&self) -> bool {
        !self.colours.is_empty()
            || !self.types.is_empty()
            || !self.rarities.is_empty()
            || !self.mana_values.is_empty()
            || self.format.is_some()
            || self.set.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printing {
    pub id: String,
    pub name: String,
    pub set_code: String,
    pub set_name: String,
    pub number: String,
    pub token: bool,
}

#[derive(Deserialize, Serialize)]
pub struct Face {
    pub name: String,
    pub type_line: String,
    pub mana_cost: String,
    pub rules: String,
    pub stats: String,
}

pub struct ServerProfile {
    pub server: String,
    pub username: String,
}

#[derive(Default, Deserialize)]
struct CardText {
    #[serde(default)]
    type_line: Option<String>,
    #[serde(default)]
    mana_cost: Option<String>,
    #[serde(default)]
    oracle_text: Option<String>,
    #[serde(default)]
    power: Option<String>,
    #[serde(default)]
    toughness: Option<String>,
    #[serde(default)]
    loyalty: Option<String>,
    #[serde(default)]
    defense: Option<String>,
}

impl CardText {
    fn into_face(self, name: String) -> Face {
        let stats = match (&self.power, &self.toughness, &self.loyalty, &self.defense) {
            (Some(power), Some(toughness), _, _) => format!("{power} / {toughness}"),
            (_, _, Some(loyalty), _) => format!("Loyalty {loyalty}"),
            (_, _, _, Some(defense)) => format!("Defense {defense}"),
            _ => String::new(),
        };
        Face {
            name,
            type_line: self.type_line.unwrap_or_default(),
            mana_cost: self.mana_cost.unwrap_or_default(),
            rules: self.oracle_text.unwrap_or_default(),
            stats,
        }
    }
}

#[derive(Deserialize)]
struct ImageUris {
    #[serde(default)]
    normal: Option<String>,
}

#[derive(Deserialize)]
struct SourceFace {
    name: String,
    #[serde(flatten)]
    text: CardText,
    #[serde(default)]
    image_uris: Option<ImageUris>,
    #[serde(default)]
    colors: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct SourcePrinting {
    id: String,
    name: String,
    set: String,
    set_name: String,
    collector_number: String,
    layout: String,
    #[serde(default)]
    card_faces: Vec<SourceFace>,
    #[serde(default)]
    image_uris: Option<ImageUris>,
    #[serde(flatten)]
    text: CardText,
    #[serde(default)]
    rarity: String,
    #[serde(default)]
    released_at: String,
    #[serde(default)]
    promo: bool,
    #[serde(default)]
    digital: bool,
    #[serde(default)]
    set_type: String,
    #[serde(default)]
    colors: Option<Vec<String>>,
    #[serde(default)]
    color_identity: Vec<String>,
    #[serde(default)]
    legalities: BTreeMap<String, String>,
    #[serde(default)]
    cmc: f64,
}

/// What a card allows in a deck, from Scryfall's legality data and the card's own text. It is
/// kept per card under XMage's name for the card.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct CardRules {
    /// Scryfall's formats where the card is "legal", "banned" or "restricted". Formats where it
    /// isn't legal at all are left out.
    pub legal: BTreeMap<String, String>,
    /// Colour identity letters in WUBRG order, such as "WU".
    pub identity: String,
    /// Copies allowed past the usual limit: 0 for any number (basic lands and cards that say a
    /// deck can have any number), or the card's own number, such as 7 for Seven Dwarves.
    pub copies: Option<u16>,
    pub companion: bool,
}

/// Details for sorting, filtering and picking a default printing.
struct PrintingDetails {
    released: String,
    /// 2 for core sets and expansions, 1 for other paper sets XMage prints from (masters,
    /// commander, duel decks…), 0 for promos, digital and other printings.
    preference: i64,
    rarity: String,
    /// Colour letters in WUBRG order.
    colors: String,
    mana_value: f64,
    type_line: String,
}

/// Colour letters in WUBRG order.
fn colour_letters<'a>(letters: impl IntoIterator<Item = &'a String>) -> String {
    let letters: HashSet<&str> = letters.into_iter().map(String::as_str).collect();
    ["W", "U", "B", "R", "G"]
        .into_iter()
        .filter(|letter| letters.contains(letter))
        .collect()
}

/// The copies rule a card's type line and text make: any number for basic lands and cards that
/// say so, or a number such as Seven Dwarves' seven.
fn copies_rule(type_line: &str, rules: &str) -> Option<u16> {
    if type_line.contains("Basic") && type_line.contains("Land") {
        return Some(0);
    }
    let text = rules.to_lowercase();
    if text.contains("a deck can have any number of cards named") {
        return Some(0);
    }
    let word = text
        .split("a deck can have up to ")
        .nth(1)?
        .split_whitespace()
        .next()?;
    const NUMBERS: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    NUMBERS
        .iter()
        .position(|number| *number == word)
        .map(|index| index as u16 + 1)
        .or_else(|| word.parse().ok())
}

/// Where the board can get a card's picture: a saved or cached image, or Scryfall's link for it.
pub struct CardArt {
    pub printing: String,
    pub face: usize,
    pub bytes: Option<Vec<u8>>,
    pub link: Option<String>,
}

pub enum ImageFetchError {
    /// Scryfall answered 429 Too Many Requests and must not be asked again for 30 seconds.
    RateLimited,
    Failed(anyhow::Error),
}

struct ImportedPrinting {
    printing: Printing,
    search: String,
    faces: Vec<Face>,
    images: Vec<Option<String>>,
    details: PrintingDetails,
    /// XMage's name for the card and its deck rules, for cards rather than tokens.
    rules: Option<(String, CardRules)>,
}

impl SourcePrinting {
    /// Returns the printing, its search text, its faces, each face's image link, its details, and
    /// the card's deck rules.
    fn into_printing(self) -> Result<ImportedPrinting> {
        let id = Uuid::parse_str(&self.id)
            .context("invalid printing ID")?
            .to_string();
        let search = format!(
            "{} {} {} {} {}",
            self.name,
            self.set,
            self.set_name,
            self.collector_number,
            self.text.type_line.as_deref().unwrap_or_default(),
        )
        .to_lowercase();
        let colors = match &self.colors {
            Some(colors) => colour_letters(colors),
            None => colour_letters(
                self.card_faces
                    .iter()
                    .flat_map(|face| face.colors.iter().flatten()),
            ),
        };
        let type_line = self.text.type_line.clone().unwrap_or_else(|| {
            self.card_faces
                .iter()
                .filter_map(|face| face.text.type_line.as_deref())
                .collect::<Vec<_>>()
                .join(" // ")
        });
        let preference = if self.promo || self.digital {
            0
        } else {
            match self.set_type.as_str() {
                "core" | "expansion" => 2,
                "masters" | "draft_innovation" | "commander" | "starter" | "duel_deck"
                | "planechase" | "archenemy" | "box" | "from_the_vault" | "spellbook"
                | "premium_deck" | "arsenal" => 1,
                _ => 0,
            }
        };
        let details = PrintingDetails {
            released: self.released_at.clone(),
            preference,
            rarity: self.rarity.clone(),
            colors,
            mana_value: self.cmc,
            type_line,
        };
        let legal = self
            .legalities
            .iter()
            .filter(|(_, status)| status.as_str() != "not_legal")
            .map(|(format, status)| (format.clone(), status.clone()))
            .collect();
        let identity = colour_letters(&self.color_identity);
        let printing = Printing {
            id,
            name: self.name,
            set_code: self.set,
            set_name: self.set_name,
            number: self.collector_number,
            token: matches!(
                self.layout.as_str(),
                "token" | "double_faced_token" | "emblem"
            ),
        };

        // Split and adventure cards may have several text blocks on one physical face.
        let (faces, images) = if self.card_faces.iter().any(|face| face.image_uris.is_some()) {
            self.card_faces
                .into_iter()
                .map(|face| {
                    let link = face.image_uris.and_then(|uris| uris.normal);
                    (face.text.into_face(face.name), link)
                })
                .unzip()
        } else {
            let mut face = self.text.into_face(printing.name.clone());
            if face.rules.is_empty() && !self.card_faces.is_empty() {
                face.rules = self
                    .card_faces
                    .iter()
                    .filter_map(|part| {
                        Some(format!(
                            "{}\n{}",
                            part.name,
                            part.text.oracle_text.as_ref()?
                        ))
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
            }
            (
                vec![face],
                vec![self.image_uris.and_then(|uris| uris.normal)],
            )
        };
        let rules = (!printing.token).then(|| {
            let text: String = faces
                .iter()
                .map(|face| face.rules.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (
                xmage_card_name(&printing.name, &faces).to_owned(),
                CardRules {
                    legal,
                    identity,
                    copies: copies_rule(&details.type_line, &text),
                    companion: text.contains("Companion —"),
                },
            )
        });
        Ok(ImportedPrinting {
            printing,
            search,
            faces,
            images,
            details,
            rules,
        })
    }
}

pub struct Store(Connection);

pub struct DeckSummary {
    pub id: String,
    pub name: String,
}

impl Store {
    pub fn open(directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory).with_context(|| {
            format!("opening local catalogue directory {}", directory.display())
        })?;
        let connection = Connection::open(directory.join("catalogue.sqlite3"))?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS printings (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                set_code TEXT NOT NULL,
                set_name TEXT NOT NULL,
                number TEXT NOT NULL,
                token INTEGER NOT NULL,
                search_text TEXT NOT NULL,
                faces TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS printings_by_name
                ON printings (name COLLATE NOCASE, set_code, number, id);
            CREATE TABLE IF NOT EXISTS artwork (
                printing_id TEXT NOT NULL REFERENCES printings(id),
                face INTEGER NOT NULL,
                bytes BLOB NOT NULL,
                PRIMARY KEY (printing_id, face)
            );
            CREATE INDEX IF NOT EXISTS printings_by_set_number ON printings (set_code, number);
            CREATE TABLE IF NOT EXISTS image_links (
                printing_id TEXT NOT NULL REFERENCES printings(id),
                face INTEGER NOT NULL,
                uri TEXT NOT NULL,
                PRIMARY KEY (printing_id, face)
            );
            CREATE TABLE IF NOT EXISTS image_cache (
                printing_id TEXT NOT NULL REFERENCES printings(id),
                face INTEGER NOT NULL,
                bytes BLOB NOT NULL,
                PRIMARY KEY (printing_id, face)
            );
            CREATE TABLE IF NOT EXISTS decks (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                contents TEXT NOT NULL,
                revision INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS active_deck (
                slot INTEGER PRIMARY KEY CHECK (slot = 1),
                deck_id TEXT NOT NULL REFERENCES decks(id)
            );
            CREATE TABLE IF NOT EXISTS game_preferences (
                slot INTEGER PRIMARY KEY CHECK (slot = 1),
                contents TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                contents TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS card_rules (
                name TEXT PRIMARY KEY COLLATE NOCASE,
                rules TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS server_profiles (
                server TEXT PRIMARY KEY COLLATE NOCASE,
                username TEXT NOT NULL,
                last_used INTEGER NOT NULL
            );",
        )?;
        // Columns added after the first release; a catalogue refresh fills them.
        ensure_columns(
            &connection,
            "printings",
            &[
                ("released", "TEXT NOT NULL DEFAULT ''"),
                ("preference", "INTEGER NOT NULL DEFAULT 0"),
                ("rarity", "TEXT NOT NULL DEFAULT ''"),
                ("colors", "TEXT NOT NULL DEFAULT ''"),
                ("mana_value", "REAL NOT NULL DEFAULT 0"),
                ("type_line", "TEXT NOT NULL DEFAULT ''"),
            ],
        )?;
        Ok(Self(connection))
    }

    /// The folder holding the catalogue, where the client keeps its other files.
    pub fn directory(&self) -> Option<PathBuf> {
        self.0
            .path()
            .map(Path::new)
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    }

    pub fn game_preferences(&self) -> Result<GamePreferences> {
        let contents: Option<String> = self
            .0
            .query_row(
                "SELECT contents FROM game_preferences WHERE slot = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match contents {
            Some(contents) => Ok(serde_json::from_str(&contents)?),
            None => Ok(GamePreferences::default()),
        }
    }

    pub fn save_game_preferences(&self, preferences: GamePreferences) -> Result<()> {
        let contents = serde_json::to_string(&preferences)?;
        self.0.execute(
            "INSERT INTO game_preferences (slot, contents) VALUES (1, ?)
             ON CONFLICT(slot) DO UPDATE SET contents = excluded.contents",
            [contents],
        )?;
        Ok(())
    }

    /// A setting saved as JSON under `key`, such as the last match form.
    pub fn setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let contents: Option<String> = self
            .0
            .query_row(
                "SELECT contents FROM settings WHERE key = ?",
                [key],
                |row| row.get(0),
            )
            .optional()?;
        contents
            .map(|contents| serde_json::from_str(&contents).map_err(Into::into))
            .transpose()
    }

    pub fn save_setting<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.0.execute(
            "INSERT INTO settings (key, contents) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET contents = excluded.contents",
            [key, &serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn server_profiles(&self) -> Result<Vec<ServerProfile>> {
        let mut statement = self
            .0
            .prepare("SELECT server, username FROM server_profiles ORDER BY last_used DESC")?;
        let profiles = statement
            .query_map([], |row| {
                Ok(ServerProfile {
                    server: row.get(0)?,
                    username: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(profiles)
    }

    pub fn save_server_profile(&self, server: &str, username: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO server_profiles (server, username, last_used)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(last_used), 0) + 1 FROM server_profiles))
             ON CONFLICT(server) DO UPDATE SET username = excluded.username, last_used = excluded.last_used",
            params![server, username],
        )?;
        Ok(())
    }

    pub fn count(&self) -> Result<usize> {
        let count: i64 = self
            .0
            .query_row("SELECT COUNT(*) FROM printings", [], |row| row.get(0))?;
        Ok(usize::try_from(count)?)
    }

    pub fn search(
        &self,
        query: &str,
        filter: &SearchFilter,
        page: usize,
    ) -> Result<(Vec<Printing>, bool)> {
        let mut sql = String::from(
            "SELECT id, name, set_code, set_name, number, token FROM printings WHERE 1 = 1",
        );
        match filter.kind {
            KindFilter::All => {}
            KindFilter::Cards => sql.push_str(" AND token = 0"),
            KindFilter::Tokens => sql.push_str(" AND token = 1"),
        }
        let mut terms = Vec::new();
        for term in query.split_whitespace() {
            sql.push_str(" AND instr(search_text, ?) > 0");
            terms.push(term.to_lowercase());
        }
        // Each group as "(this OR that)"; values bound in order.
        let group = |sql: &mut String, parts: Vec<String>| {
            if !parts.is_empty() {
                sql.push_str(&format!(" AND ({})", parts.join(" OR ")));
            }
        };
        let mut colours = Vec::new();
        for letter in filter.colours.chars() {
            if letter == 'C' {
                colours.push("colors = ''".to_owned());
            } else {
                colours.push("instr(colors, ?) > 0".to_owned());
                terms.push(letter.to_string());
            }
        }
        group(&mut sql, colours);
        let mut types = Vec::new();
        for kind in &filter.types {
            types.push("instr(type_line, ?) > 0".to_owned());
            terms.push((*kind).to_owned());
        }
        group(&mut sql, types);
        let mut rarities = Vec::new();
        for rarity in &filter.rarities {
            rarities.push("rarity = ?".to_owned());
            terms.push((*rarity).to_owned());
        }
        group(&mut sql, rarities);
        let mut values = Vec::new();
        for value in &filter.mana_values {
            if *value >= 7 {
                values.push("mana_value >= 7".to_owned());
            } else {
                values.push("CAST(mana_value AS INTEGER) = ?".to_owned());
                terms.push(value.to_string());
            }
        }
        group(&mut sql, values);
        if let Some(format) = filter.format {
            // Rules are kept under XMage's name: the whole name, or a two-faced card's front.
            sql.push_str(
                " AND EXISTS (SELECT 1 FROM card_rules WHERE card_rules.name IN (printings.name,
                     substr(printings.name, 1, instr(printings.name || ' // ', ' // ') - 1))
                     AND json_extract(card_rules.rules, ?) IN ('legal', 'restricted'))",
            );
            terms.push(format!("$.legal.{format}"));
        }
        if let Some(set) = &filter.set {
            sql.push_str(" AND set_code = ?");
            terms.push(set.to_lowercase());
            sql.push_str(
                " ORDER BY CAST(number AS INTEGER), number, name COLLATE NOCASE, id LIMIT ? OFFSET ?",
            );
        } else {
            sql.push_str(" ORDER BY name COLLATE NOCASE, set_code, number, id LIMIT ? OFFSET ?");
        }
        let mut parameters: Vec<&dyn rusqlite::ToSql> = terms
            .iter()
            .map(|term| term as &dyn rusqlite::ToSql)
            .collect();
        let limit = PAGE_SIZE as i64 + 1;
        let offset = i64::try_from(page)?
            .checked_mul(PAGE_SIZE as i64)
            .context("search page is too large")?;
        parameters.extend([&limit as &dyn rusqlite::ToSql, &offset]);
        let mut statement = self.0.prepare(&sql)?;
        let mut matches = statement
            .query_map(params_from_iter(parameters), |row| {
                Ok(Printing {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    set_code: row.get(2)?,
                    set_name: row.get(3)?,
                    number: row.get(4)?,
                    token: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let has_next = matches.len() > PAGE_SIZE;
        matches.truncate(PAGE_SIZE);
        Ok((matches, has_next))
    }

    pub fn faces(&self, printing: &str) -> Result<Vec<Face>> {
        let json: String = self.0.query_row(
            "SELECT faces FROM printings WHERE id = ?",
            [printing],
            |row| row.get(0),
        )?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn card_by_printing(&self, set: &str, number: &str) -> Result<Option<(String, Vec<Face>)>> {
        let mut statement = self.0.prepare_cached(
            "SELECT name, faces FROM printings
             WHERE set_code = ? AND number = ? AND token = 0 ORDER BY id LIMIT 1",
        )?;
        let card: Option<(String, String)> = statement
            .query_row(params![set.to_ascii_lowercase(), number], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        card.map(|(name, faces)| {
            let faces: Vec<Face> = serde_json::from_str(&faces)?;
            Ok((xmage_card_name(&name, &faces).to_owned(), faces))
        })
        .transpose()
    }

    /// A printing of the card with this name, XMage's or Scryfall's, for showing a card XMage
    /// names without a printing (such as the items of a "choose a card name" choice). Two-face
    /// cards match their front name too. `tokens` also finds tokens and dungeons.
    pub fn card_named(&self, name: &str, tokens: bool) -> Result<Option<(Printing, Vec<Face>)>> {
        let mut statement = self.0.prepare_cached(
            "SELECT id, name, set_code, set_name, number, token, faces FROM printings
             WHERE (name = ?1 COLLATE NOCASE OR name LIKE ?1 || ' // %') AND (?2 OR token = 0)
             ORDER BY name = ?1 COLLATE NOCASE DESC, token, set_code, number LIMIT 1",
        )?;
        let card: Option<(Printing, String)> = statement
            .query_row(params![name, tokens], |row| {
                Ok((
                    Printing {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        set_code: row.get(2)?,
                        set_name: row.get(3)?,
                        number: row.get(4)?,
                        token: row.get(5)?,
                    },
                    row.get(6)?,
                ))
            })
            .optional()?;
        card.map(|(printing, faces)| Ok((printing, serde_json::from_str(&faces)?)))
            .transpose()
    }

    /// The printing a deck gets for a card named without one. Like XMage, prefer the newest core
    /// set or expansion, then other paper sets, then anything.
    pub fn preferred_printing(&self, name: &str) -> Result<Option<(Printing, Vec<Face>)>> {
        self.printing_where(
            "name = ?1 COLLATE NOCASE AND token = 0
             ORDER BY preference DESC, released DESC, set_code, number",
            params![name],
        )
    }

    /// The printing with this set and collector number.
    pub fn card_by_printing_full(
        &self,
        set: &str,
        number: &str,
    ) -> Result<Option<(Printing, Vec<Face>)>> {
        self.printing_where(
            "set_code = lower(?1) AND number = ?2 AND token = 0 ORDER BY id",
            params![set, number],
        )
    }

    /// A printing of the card from one set, the lowest collector number first.
    pub fn printing_in_set(&self, name: &str, set: &str) -> Result<Option<(Printing, Vec<Face>)>> {
        self.printing_where(
            "name = ?1 COLLATE NOCASE AND set_code = lower(?2) AND token = 0
             ORDER BY length(number), number",
            params![name, set],
        )
    }

    fn printing_where(
        &self,
        condition: &str,
        parameters: impl rusqlite::Params,
    ) -> Result<Option<(Printing, Vec<Face>)>> {
        let mut statement = self.0.prepare_cached(&format!(
            "SELECT id, name, set_code, set_name, number, token, faces FROM printings
             WHERE {condition} LIMIT 1"
        ))?;
        let card: Option<(Printing, String)> = statement
            .query_row(parameters, |row| {
                Ok((
                    Printing {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        set_code: row.get(2)?,
                        set_name: row.get(3)?,
                        number: row.get(4)?,
                        token: row.get(5)?,
                    },
                    row.get(6)?,
                ))
            })
            .optional()?;
        card.map(|(printing, faces)| Ok((printing, serde_json::from_str(&faces)?)))
            .transpose()
    }

    /// Every card legal in a format (a Scryfall legality key such as "modern"), each by its
    /// preferred printing, for the deck generator. Needs the deck rules a refresh stores.
    pub fn generator_pool(&self, legality: &str) -> Result<Vec<crate::deck_generator::PoolCard>> {
        let mut statement = self.0.prepare(
            "SELECT p.name, p.set_code, p.number, p.type_line, p.mana_value,
                    coalesce(json_extract(p.faces, '$[0].mana_cost'), ''),
                    coalesce(json_extract(r.rules, '$.identity'), '')
             FROM (SELECT name, set_code, number, type_line, mana_value, faces,
                          ROW_NUMBER() OVER (
                              PARTITION BY name
                              ORDER BY preference DESC, released DESC, set_code, number
                          ) AS rank
                   FROM printings WHERE token = 0) AS p
             JOIN card_rules AS r ON r.name = p.name
             WHERE p.rank = 1
               AND json_extract(r.rules, '$.legal.' || ?1) IN ('legal', 'restricted')",
        )?;
        let cards = statement
            .query_map([legality], |row| {
                Ok(crate::deck_generator::PoolCard {
                    name: row.get(0)?,
                    set: row.get(1)?,
                    number: row.get(2)?,
                    type_line: row.get(3)?,
                    mana_value: row.get(4)?,
                    cost: row.get(5)?,
                    identity: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(cards)
    }

    /// Every card's name, for matching names from deck lists.
    pub fn card_names(&self) -> Result<Vec<String>> {
        let mut statement = self
            .0
            .prepare("SELECT DISTINCT name FROM printings WHERE token = 0")?;
        let names = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }

    /// A card's deck rules by XMage's name for it, once a catalogue refresh has stored them.
    pub fn card_rules(&self, name: &str) -> Result<Option<CardRules>> {
        let mut statement = self
            .0
            .prepare_cached("SELECT rules FROM card_rules WHERE name = ?")?;
        let rules: Option<String> = statement.query_row([name], |row| row.get(0)).optional()?;
        rules
            .map(|rules| Ok(serde_json::from_str(&rules)?))
            .transpose()
    }

    /// Whether the catalogue holds deck rules and printing details yet; catalogues from before
    /// they existed get them at the next refresh.
    pub fn has_card_rules(&self) -> Result<bool> {
        Ok(self
            .0
            .query_row("SELECT EXISTS (SELECT 1 FROM card_rules)", [], |row| {
                row.get(0)
            })?)
    }

    /// Sets with all five basic lands, newest first, for adding lands to a deck.
    pub fn basic_land_sets(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self.0.prepare(
            "SELECT upper(set_code), MAX(set_name) FROM printings
             WHERE token = 0 AND name IN ('Plains', 'Island', 'Swamp', 'Mountain', 'Forest')
             GROUP BY set_code HAVING COUNT(DISTINCT name) = 5
             ORDER BY MAX(released) DESC, MAX(set_name)",
        )?;
        let sets = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(sets)
    }

    /// Every set in the catalogue, tokens' sets included, newest first as MTG Arena lists
    /// them: the code in upper case and the name.
    pub fn sets_newest_first(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self.0.prepare(
            "SELECT upper(set_code), MAX(set_name) FROM printings
             GROUP BY set_code ORDER BY MAX(released) DESC, MAX(set_name) COLLATE NOCASE",
        )?;
        let sets = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(sets)
    }

    pub fn catalogue_sets(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self.0.prepare(
            "SELECT upper(set_code), MAX(set_name) FROM printings
             WHERE token = 0 GROUP BY set_code ORDER BY MAX(set_name) COLLATE NOCASE",
        )?;
        let sets = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(sets)
    }

    pub fn has_printing(&self, entry: &Entry) -> Result<bool> {
        let mut statement = self.0.prepare_cached(
            "SELECT name, faces FROM printings WHERE set_code = ? AND number = ? AND token = 0",
        )?;
        let mut matches =
            statement.query(params![entry.set_code.to_ascii_lowercase(), entry.number])?;
        let name = entry.name.to_lowercase();
        while let Some(row) = matches.next()? {
            let catalogue_name: String = row.get(0)?;
            if catalogue_name.to_lowercase() == name {
                return Ok(true);
            }
            if catalogue_name.contains(" // ") {
                let faces: Vec<Face> = serde_json::from_str(&row.get::<_, String>(1)?)?;
                if xmage_card_name(&catalogue_name, &faces).to_lowercase() == name {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn decks(&self) -> Result<Vec<DeckSummary>> {
        let mut statement = self
            .0
            .prepare("SELECT id, name FROM decks ORDER BY name COLLATE NOCASE, id")?;
        let rows = statement.query_map([], |row| {
            Ok(DeckSummary {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn active_deck(&self) -> Result<Option<(Deck, i64)>> {
        let result: Option<(String, i64)> = self.0.query_row(
            "SELECT contents, revision FROM decks JOIN active_deck ON deck_id = id WHERE slot = 1",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        result
            .map(|(contents, revision)| Ok((serde_json::from_str(&contents)?, revision)))
            .transpose()
    }

    pub fn load_deck(&self, id: &str) -> Result<(Deck, i64)> {
        let (contents, revision): (String, i64) = self.0.query_row(
            "SELECT contents, revision FROM decks WHERE id = ?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((serde_json::from_str(&contents)?, revision))
    }

    pub fn open_deck(&self, id: &str) -> Result<(Deck, i64)> {
        let deck = self.load_deck(id)?;
        record_active_deck(&self.0, id)?;
        Ok(deck)
    }

    pub fn save_deck(&self, deck: &Deck, revision: Option<i64>) -> Result<i64> {
        let name = deck.name.trim();
        ensure!(!name.is_empty(), "give the deck a name before saving");
        let contents = serde_json::to_string(deck)?;
        let transaction = self.0.unchecked_transaction()?;
        let next_revision = if let Some(previous) = revision {
            let next = previous.checked_add(1).context("deck revision overflow")?;
            let changed = transaction.execute(
                "UPDATE decks SET name = ?, contents = ?, revision = ? WHERE id = ? AND revision = ?",
                params![name, contents, next, deck.id, previous],
            )?;
            ensure!(
                changed == 1,
                "another window saved this deck. Open its latest version before editing"
            );
            next
        } else {
            transaction.execute(
                "INSERT INTO decks (id, name, contents, revision) VALUES (?, ?, ?, 1)",
                params![deck.id, name, contents],
            )?;
            1
        };
        record_active_deck(&transaction, &deck.id)?;
        transaction.commit()?;
        Ok(next_revision)
    }

    pub fn image(&self, printing: &str, face: usize) -> Result<Option<RgbaImage>> {
        let bytes: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT bytes FROM artwork WHERE printing_id = ? AND face = ?",
                params![printing, i64::try_from(face)?],
                |row| row.get(0),
            )
            .optional()?;
        bytes.map(|bytes| decode_image(&bytes)).transpose()
    }

    /// Finds the printing face XMage means by set, collector number and name. Tokens may also
    /// live in Scryfall's token set, which prefixes the set code with `t`. XMage sends many
    /// tokens without a collector number but with a 1-based art `variant`, which is matched
    /// against the set's tokens of that name in collector-number order. XMage's variant numbers
    /// end in `*` or `+` where Scryfall's end in ★ or †, and what is kept elsewhere on Scryfall
    /// (emblems, planes, dungeons, some backs and variants) is found through the stock client's
    /// table of Scryfall pictures (`data/xmage-picture-links.tsv`).
    pub fn card_art(
        &self,
        set: &str,
        number: &str,
        name: &str,
        token: bool,
        variant: usize,
    ) -> Result<Option<CardArt>> {
        if set.is_empty() || name.is_empty() || (number.is_empty() && !token) {
            return Ok(None);
        }
        if let Some(art) = self.art_by_name(set, number, name, token, variant)? {
            return Ok(Some(art));
        }
        if let Some(scryfall) = scryfall_number(number)
            && let Some(art) = self.art_by_name(set, &scryfall, name, token, variant)?
        {
            return Ok(Some(art));
        }
        match picture_link(set, number, name, token, variant) {
            Some((scryfall_set, scryfall_number, face)) => {
                self.art_at(scryfall_set, scryfall_number, face)
            }
            None => Ok(None),
        }
    }

    fn art_by_name(
        &self,
        set: &str,
        number: &str,
        name: &str,
        token: bool,
        variant: usize,
    ) -> Result<Option<CardArt>> {
        // XMage names tokens "Wizard Token" where Scryfall says "Wizard", and writes names
        // without accents ("Anduril" for "Andúril") or as one half of a split card.
        let names: Vec<String> = std::iter::once(name)
            .chain(token.then(|| name.strip_suffix(" Token")).flatten())
            .map(plain_name)
            .collect();
        let named = |candidate: &str| {
            let candidate = plain_name(candidate);
            names.contains(&candidate)
                || candidate
                    .split(" // ")
                    .any(|part| names.iter().any(|name| name == part))
        };
        let row = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
        let mut candidates: Vec<(String, String, String)> = if number.is_empty() {
            self.0
                .prepare_cached(
                    "SELECT id, name, faces FROM printings
                     WHERE token = 1 AND (set_code = 't' || ?1 OR set_code = ?1)
                     ORDER BY set_code = ?1, CAST(number AS INTEGER), number, id",
                )?
                .query_map([set.to_ascii_lowercase()], row)?
                .collect::<rusqlite::Result<_>>()?
        } else {
            self.0
                .prepare_cached(
                    "SELECT id, name, faces FROM printings
                     WHERE number = ?2 AND token = ?3
                         AND (set_code = ?1 OR (token = 1 AND set_code = 't' || ?1))
                     ORDER BY set_code = ?1 DESC, id",
                )?
                .query_map(params![set.to_ascii_lowercase(), number, token], row)?
                .collect::<rusqlite::Result<_>>()?
        };
        if number.is_empty() {
            candidates.retain(|(_, printing_name, _)| named(printing_name));
            let chosen = variant
                .saturating_sub(1)
                .min(candidates.len().saturating_sub(1));
            candidates = candidates.into_iter().skip(chosen).take(1).collect();
        }
        for (printing, printing_name, faces) in candidates {
            let faces: Vec<Face> = serde_json::from_str(&faces)?;
            let face = if named(&printing_name) || named(xmage_card_name(&printing_name, &faces)) {
                // A two-faced card's back is its second face.
                faces
                    .iter()
                    .position(|entry| plain_name(&entry.name) == names[0])
                    .or(Some(0))
            } else {
                faces.iter().position(|entry| named(&entry.name))
            };
            let Some(face) = face else {
                continue;
            };
            return self.art_of(printing, face).map(Some);
        }
        Ok(None)
    }

    /// The face of the printing with this Scryfall set and collector number.
    fn art_at(&self, set: &str, number: &str, face: usize) -> Result<Option<CardArt>> {
        let printing: Option<(String, String)> = self
            .0
            .prepare_cached(
                "SELECT id, faces FROM printings WHERE set_code = ? AND number = ? ORDER BY id",
            )?
            .query_row(params![set, number], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((printing, faces)) = printing else {
            return Ok(None);
        };
        let faces: Vec<Face> = serde_json::from_str(&faces)?;
        let face = if face < faces.len() { face } else { 0 };
        self.art_of(printing, face).map(Some)
    }

    /// A printing face's picture: the one saved by hand, the cached one, and its link.
    fn art_of(&self, printing: String, face: usize) -> Result<CardArt> {
        let index = i64::try_from(face)?;
        // An image the player saved by hand wins over one cached from Scryfall.
        let bytes = self
            .0
            .prepare_cached(
                "SELECT bytes FROM (
                     SELECT bytes, 0 AS preference FROM artwork WHERE printing_id = ?1 AND face = ?2
                     UNION ALL
                     SELECT bytes, 1 FROM image_cache WHERE printing_id = ?1 AND face = ?2
                 ) ORDER BY preference LIMIT 1",
            )?
            .query_row(params![printing, index], |row| row.get(0))
            .optional()?;
        let link = self
            .0
            .prepare_cached("SELECT uri FROM image_links WHERE printing_id = ? AND face = ?")?
            .query_row(params![printing, index], |row| row.get(0))
            .optional()?;
        Ok(CardArt {
            printing,
            face,
            bytes,
            link,
        })
    }

    pub fn cache_image(&self, printing: &str, face: usize, bytes: &[u8]) -> Result<()> {
        self.0.execute(
            "INSERT INTO image_cache (printing_id, face, bytes) VALUES (?, ?, ?)
             ON CONFLICT (printing_id, face) DO UPDATE SET bytes = excluded.bytes",
            params![printing, i64::try_from(face)?, bytes],
        )?;
        Ok(())
    }

    pub fn save_image(&self, printing: &str, face: usize, url: &str) -> Result<RgbaImage> {
        ensure!(
            face < self.faces(printing)?.len(),
            "that printing face does not exist"
        );
        let url = url.trim();
        let uri: ureq::http::Uri = url
            .parse()
            .context("enter a complete HTTP or HTTPS image URL")?;
        ensure!(
            matches!(uri.scheme_str(), Some("http" | "https"))
                && uri
                    .authority()
                    .is_some_and(|authority| !authority.as_str().contains('@')),
            "enter an HTTP or HTTPS image URL without embedded credentials",
        );
        let response = http(Duration::from_secs(30), false)
            .get(url)
            .header("Accept", "image/*")
            .call()
            .context("downloading the image")?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take((MAX_IMAGE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= MAX_IMAGE_BYTES,
            "the download exceeds 12 MiB"
        );
        let image = decode_image(&bytes)?;
        self.0.execute(
            "INSERT INTO artwork (printing_id, face, bytes) VALUES (?, ?, ?)
             ON CONFLICT (printing_id, face) DO UPDATE SET bytes = excluded.bytes",
            params![printing, i64::try_from(face)?, bytes],
        )?;
        Ok(image)
    }

    pub fn import_file(&mut self, path: &Path) -> Result<usize> {
        let mut input = BufReader::new(
            File::open(path).with_context(|| format!("opening {}", path.display()))?,
        );
        if input.fill_buf()?.starts_with(&[0x1f, 0x8b]) {
            self.import_lines(BufReader::new(MultiGzDecoder::new(input)))
        } else {
            self.import_lines(input)
        }
    }

    pub fn sync(&mut self) -> Result<usize> {
        #[derive(Deserialize)]
        struct BulkFeed {
            jsonl_download_uri: String,
        }
        let agent = http(Duration::from_secs(600), true);
        let response = agent
            .get(BULK_ENDPOINT)
            .header("Accept", "application/json")
            .call()
            .context("looking up Scryfall's bulk catalogue")?;
        let feed: BulkFeed =
            serde_json::from_reader(response.into_body().into_reader().take(64 * 1024))
                .context("reading Scryfall's bulk catalogue metadata")?;
        let response = agent
            .get(&feed.jsonl_download_uri)
            .call()
            .context("downloading Scryfall's bulk catalogue")?;
        self.import_lines(BufReader::new(MultiGzDecoder::new(
            response.into_body().into_reader(),
        )))
    }

    fn import_lines(&mut self, mut reader: impl BufRead) -> Result<usize> {
        let transaction = self.0.transaction()?;
        let count = {
            let mut forget_links =
                transaction.prepare("DELETE FROM image_links WHERE printing_id = ?")?;
            let mut add_link = transaction
                .prepare("INSERT INTO image_links (printing_id, face, uri) VALUES (?, ?, ?)")?;
            let mut upsert = transaction.prepare(
                "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text,
                     faces, released, preference, rarity, colors, mana_value, type_line)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name,
                     set_code = excluded.set_code, set_name = excluded.set_name,
                     number = excluded.number, token = excluded.token,
                     search_text = excluded.search_text, faces = excluded.faces,
                     released = excluded.released, preference = excluded.preference,
                     rarity = excluded.rarity, colors = excluded.colors,
                     mana_value = excluded.mana_value, type_line = excluded.type_line",
            )?;
            let mut keep_rules = transaction.prepare(
                "INSERT INTO card_rules (name, rules) VALUES (?, ?)
                 ON CONFLICT (name) DO UPDATE SET rules = excluded.rules",
            )?;
            let mut forget_cache =
                transaction.prepare("DELETE FROM image_cache WHERE printing_id = ?")?;
            let mut forget_artwork =
                transaction.prepare("DELETE FROM artwork WHERE printing_id = ?")?;
            let mut forget_printing = transaction.prepare("DELETE FROM printings WHERE id = ?")?;
            let mut line = Vec::new();
            let mut number = 0;
            let mut count = 0;
            loop {
                line.clear();
                if (&mut reader)
                    .take(MAX_CATALOGUE_LINE + 1)
                    .read_until(b'\n', &mut line)?
                    == 0
                {
                    break;
                }
                number += 1;
                ensure!(
                    line.len() as u64 <= MAX_CATALOGUE_LINE,
                    "catalogue record {number} is too large"
                );
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let entry: SourcePrinting = serde_json::from_slice(&line)
                    .with_context(|| format!("reading catalogue record {number}"))?;
                // Art Series cards are art to collect, not cards to play, and carry their card's
                // name with no legality: kept, they showed in searches and their empty rules
                // replaced the card's, so a legal card failed every format. Catalogues made
                // before this kept them, so a refresh takes them out.
                if entry.layout == "art_series" {
                    let id = Uuid::parse_str(&entry.id)
                        .with_context(|| format!("reading catalogue record {number}"))?
                        .to_string();
                    for statement in [
                        &mut forget_cache,
                        &mut forget_artwork,
                        &mut forget_links,
                        &mut forget_printing,
                    ] {
                        statement.execute([&id])?;
                    }
                    continue;
                }
                let ImportedPrinting {
                    printing,
                    search,
                    faces,
                    images,
                    details,
                    rules,
                } = entry
                    .into_printing()
                    .with_context(|| format!("reading catalogue record {number}"))?;
                upsert.execute(params![
                    printing.id,
                    printing.name,
                    printing.set_code,
                    printing.set_name,
                    printing.number,
                    printing.token,
                    search,
                    serde_json::to_string(&faces)?,
                    details.released,
                    details.preference,
                    details.rarity,
                    details.colors,
                    details.mana_value,
                    details.type_line,
                ])?;
                if let Some((name, rules)) = rules {
                    keep_rules.execute(params![name, serde_json::to_string(&rules)?])?;
                }
                forget_links.execute([&printing.id])?;
                for (face, link) in images.iter().enumerate() {
                    if let Some(link) = link.as_deref().filter(|link| is_card_image_link(link)) {
                        add_link.execute(params![printing.id, i64::try_from(face)?, link])?;
                    }
                }
                count += 1;
            }
            count
        };
        ensure!(count > 0, "the catalogue contains no printings");
        transaction.commit()?;
        Ok(count)
    }
}

/// A card name without accents, case or stray spaces, for matching XMage's names to Scryfall's.
fn plain_name(name: &str) -> String {
    crate::deck_list::normal_name(name).to_lowercase()
}

/// Scryfall's collector number for XMage's variant numbers: `*` is ★ and `+` is †.
fn scryfall_number(number: &str) -> Option<String> {
    let scryfall = number.replace('*', "★").replace('+', "†");
    (scryfall != number).then_some(scryfall)
}

/// The stock client's table of pictures Scryfall keeps under another set or number, by
/// XMage's key: "SET/Name/number" or "SET/Name" for cards, "SET/Name/variant" or "SET/Name"
/// for tokens, emblems, planes and dungeons.
fn picture_links() -> &'static std::collections::HashMap<String, (String, String, usize)> {
    static LINKS: std::sync::OnceLock<std::collections::HashMap<String, (String, String, usize)>> =
        std::sync::OnceLock::new();
    LINKS.get_or_init(|| {
        include_str!("../data/xmage-picture-links.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let key = fields.next()?;
                let set = fields.next()?;
                let number = fields.next()?;
                let face = fields.next()?.parse().ok()?;
                Some((key.to_owned(), (set.to_owned(), number.to_owned(), face)))
            })
            .collect()
    })
}

/// The Scryfall set, collector number and face the stock client downloads for this card.
fn picture_link(
    set: &str,
    number: &str,
    name: &str,
    token: bool,
    variant: usize,
) -> Option<(&'static str, &'static str, usize)> {
    let set = set.to_ascii_uppercase();
    let links = picture_links();
    let names = std::iter::once(name).chain(token.then(|| name.strip_suffix(" Token")).flatten());
    let mut keys = Vec::new();
    for name in names {
        if token {
            if variant > 0 {
                keys.push(format!("{set}/{name}/{variant}"));
            }
        } else if !number.is_empty() {
            keys.push(format!("{set}/{name}/{number}"));
        }
        keys.push(format!("{set}/{name}"));
    }
    keys.iter().find_map(|key| {
        links
            .get(key)
            .map(|(set, number, face)| (set.as_str(), number.as_str(), *face))
    })
}

/// Adds the columns a table lacks, for catalogues made by earlier versions.
fn ensure_columns(connection: &Connection, table: &str, columns: &[(&str, &str)]) -> Result<()> {
    let existing: HashSet<String> = connection
        .prepare(&format!("PRAGMA table_info({table})"))?
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, declaration) in columns {
        if !existing.contains(*name) {
            connection.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {name} {declaration}"
            ))?;
        }
    }
    Ok(())
}

fn record_active_deck(connection: &Connection, id: &str) -> Result<()> {
    connection.execute(
        "INSERT INTO active_deck (slot, deck_id) VALUES (1, ?)
         ON CONFLICT (slot) DO UPDATE SET deck_id = excluded.deck_id",
        [id],
    )?;
    Ok(())
}

fn http(timeout: Duration, https_only: bool) -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .user_agent(concat!("xmage-rust/", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(timeout))
            .timeout_connect(Some(Duration::from_secs(10)))
            .https_only(https_only)
            .build(),
    )
}

fn is_card_image_link(link: &str) -> bool {
    link.parse::<ureq::http::Uri>()
        .is_ok_and(|uri| uri.scheme_str() == Some("https") && uri.host() == Some(CARD_IMAGE_HOST))
}

/// Downloads one card image from Scryfall's image host, the only host the board fetches from.
pub fn fetch_card_image(link: &str) -> std::result::Result<Vec<u8>, ImageFetchError> {
    if !is_card_image_link(link) {
        return Err(ImageFetchError::Failed(anyhow!(
            "card images are only fetched over HTTPS from {CARD_IMAGE_HOST}"
        )));
    }
    let response = match http(Duration::from_secs(30), true)
        .get(link)
        .header("Accept", "image/*")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(429)) => return Err(ImageFetchError::RateLimited),
        Err(error) => {
            return Err(ImageFetchError::Failed(
                anyhow::Error::new(error).context("downloading a card image"),
            ));
        }
    };
    let mut bytes = Vec::new();
    let read = response
        .into_body()
        .into_reader()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes);
    let checked = read.map_err(anyhow::Error::from).and_then(|_| {
        ensure!(
            bytes.len() <= MAX_IMAGE_BYTES,
            "the card image exceeds 12 MiB"
        );
        decode_image(&bytes).map(|_| ())
    });
    match checked {
        Ok(()) => Ok(bytes),
        Err(error) => Err(ImageFetchError::Failed(error)),
    }
}

pub fn decode_image(bytes: &[u8]) -> Result<RgbaImage> {
    let format = image::guess_format(bytes).context("the link did not return an image")?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
        ),
        "use a direct PNG, JPEG, WebP, or GIF image link",
    );
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode().context("decoding the image")?.into_rgba8())
}
