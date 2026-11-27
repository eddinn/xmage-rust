use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use flate2::read::MultiGzDecoder;
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::deck::{Deck, Entry, xmage_card_name};
use crate::game::GamePreferences;

const BULK_ENDPOINT: &str = "https://api.scryfall.com/bulk-data/default_cards";
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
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
        assert!(store.match_art("XQA", "1", "Front", false)?.is_none());
        assert_eq!(
            store
                .match_art("XQA", "1", "Reverse", false)?
                .unwrap()
                .get_pixel(0, 0),
            &pixel
        );
        assert!(store.match_art("XQA", "2", "Saproling", true)?.is_some());
        assert!(store.match_art("XQA", "2", "Saproling", false)?.is_none());
        assert!(store.match_art("", "", "Reverse", false)?.is_none());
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Cards,
    Tokens,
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
struct SourceFace {
    name: String,
    #[serde(flatten)]
    text: CardText,
    #[serde(default)]
    image_uris: Option<serde::de::IgnoredAny>,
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
    #[serde(flatten)]
    text: CardText,
}

impl SourcePrinting {
    fn into_printing(self) -> Result<(Printing, String, Vec<Face>)> {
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
        let faces = if self.card_faces.iter().any(|face| face.image_uris.is_some()) {
            self.card_faces
                .into_iter()
                .map(|face| face.text.into_face(face.name))
                .collect()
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
            vec![face]
        };
        Ok((printing, search, faces))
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
            CREATE TABLE IF NOT EXISTS server_profiles (
                server TEXT PRIMARY KEY COLLATE NOCASE,
                username TEXT NOT NULL,
                last_used INTEGER NOT NULL
            );",
        )?;
        Ok(Self(connection))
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
        filter: KindFilter,
        page: usize,
    ) -> Result<(Vec<Printing>, bool)> {
        let mut sql = String::from(
            "SELECT id, name, set_code, set_name, number, token FROM printings WHERE 1 = 1",
        );
        match filter {
            KindFilter::All => {}
            KindFilter::Cards => sql.push_str(" AND token = 0"),
            KindFilter::Tokens => sql.push_str(" AND token = 1"),
        }
        let mut terms = Vec::new();
        for term in query.split_whitespace() {
            sql.push_str(" AND instr(search_text, ?) > 0");
            terms.push(term.to_lowercase());
        }
        sql.push_str(" ORDER BY name COLLATE NOCASE, set_code, number, id LIMIT ? OFFSET ?");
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

    pub fn match_art(
        &self,
        set: &str,
        number: &str,
        name: &str,
        token: bool,
    ) -> Result<Option<RgbaImage>> {
        if set.is_empty() || number.is_empty() {
            return Ok(None);
        }
        let mut statement = self.0.prepare_cached(
            "SELECT p.name, p.faces, a.face, a.bytes
             FROM printings p JOIN artwork a ON p.id = a.printing_id
             WHERE p.number = ?2 AND p.token = ?3
                 AND (p.set_code = ?1 OR (p.token = 1 AND p.set_code = 't' || ?1))
             ORDER BY p.set_code = ?1 DESC, p.id, a.face",
        )?;
        let mut rows = statement.query(params![set.to_ascii_lowercase(), number, token])?;
        while let Some(row) = rows.next()? {
            let face = usize::try_from(row.get::<_, i64>(2)?)?;
            let printing_name: String = row.get(0)?;
            let faces: Vec<Face> = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if (face == 0 && printing_name.eq_ignore_ascii_case(name))
                || faces
                    .get(face)
                    .is_some_and(|entry| entry.name.eq_ignore_ascii_case(name))
            {
                let bytes: Vec<u8> = row.get(3)?;
                return decode_image(&bytes).map(Some);
            }
        }
        Ok(None)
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
            let mut upsert = transaction.prepare(
                "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text, faces)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name,
                     set_code = excluded.set_code, set_name = excluded.set_name,
                     number = excluded.number, token = excluded.token,
                     search_text = excluded.search_text, faces = excluded.faces",
            )?;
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
                let (printing, search, faces) = entry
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
                ])?;
                count += 1;
            }
            count
        };
        ensure!(count > 0, "the catalogue contains no printings");
        transaction.commit()?;
        Ok(count)
    }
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

fn decode_image(bytes: &[u8]) -> Result<RgbaImage> {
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
