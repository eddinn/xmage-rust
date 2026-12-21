use std::collections::{BTreeMap, HashMap, HashSet};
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

use crate::deck::{Deck, Entry, Zone, xmage_card_name};
use crate::game::GamePreferences;

const BULK_ENDPOINT: &str = "https://api.scryfall.com/bulk-data/default_cards";
/// Scryfall's list of sets, with each set's symbol as an SVG.
const SETS_ENDPOINT: &str = "https://api.scryfall.com/sets";
/// Scryfall's host for set symbols; nothing else is fetched for them.
const SET_ICON_HOST: &str = "svgs.scryfall.io";
const MAX_SET_ICON_BYTES: usize = 512 * 1024;
/// The picture index built by `tools/picture-links/build-index.py` and hosted on web1.
const HOSTED_PICTURES: &str = "https://mtg.eddinn.net/xmage-rust/xmage-pictures.tsv.gz";
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
// Scryfall serves card images from this host without rate limits; anything else is refused.
const CARD_IMAGE_HOST: &str = "cards.scryfall.io";
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_CATALOGUE_LINE: u64 = 512 * 1024;

pub const PAGE_SIZE: usize = 60;

#[cfg(test)]
mod tests {
    use super::*;

    /// Stock's `findCards` finds a card by any part of its name; a game log names a split
    /// card's half, an adventure spell or a back face on its own.
    #[test]
    fn a_card_is_found_by_any_part_of_its_name() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        for (id, name) in [
            ("split", "Fire // Ice"),
            ("adventure", "Bonecrusher Giant // Stomp"),
            (
                "omen",
                "Bloomvine Regent // Claim Territory // Bloomvine Regent",
            ),
            ("odd", "100% Pure_Ice"),
        ] {
            store.insert_test_printing(id, name, "tst", id, &[])?;
        }
        let found = |name: &str| -> Result<Option<String>> {
            Ok(store
                .preferred_printing_by_any_name(name)?
                .map(|(printing, _)| printing.name))
        };
        assert_eq!(found("Fire // Ice")?.as_deref(), Some("Fire // Ice"));
        assert_eq!(found("fire")?.as_deref(), Some("Fire // Ice"));
        assert_eq!(found("Ice")?.as_deref(), Some("Fire // Ice"));
        assert_eq!(
            found("Stomp")?.as_deref(),
            Some("Bonecrusher Giant // Stomp")
        );
        assert_eq!(
            found("Claim Territory")?.as_deref(),
            Some("Bloomvine Regent // Claim Territory // Bloomvine Regent")
        );
        // A part is a whole part, and LIKE's wildcards in a name are plain letters.
        assert_eq!(found("ce")?, None);
        assert_eq!(found("Fire // %")?, None);
        assert_eq!(found("I_e")?, None);
        // Kept for a while: asked again, the answer is the same.
        assert_eq!(found("Ice")?.as_deref(), Some("Fire // Ice"));
        assert_eq!(found("I_e")?, None);
        Ok(())
    }

    #[test]
    fn a_card_found_by_its_front_name_uses_the_name_index() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let plan: Vec<String> = store
            .0
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT id FROM printings WHERE {NAME_OR_FRONT} AND token = 0"
            ))?
            .query_map(["Bonecrusher Giant"], |row| row.get(3))?
            .collect::<rusqlite::Result<_>>()?;
        assert!(
            plan.iter().any(|step| step.contains("printings_by_name")),
            "{plan:?}"
        );
        Ok(())
    }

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
            (first.printing.as_deref(), second.printing.as_deref()),
            (Some("token"), Some("token-b"))
        );
        assert_eq!(beyond.printing.as_deref(), Some("token-b"));
        assert!(store.card_art("XQA", "", "Front", false, 1)?.is_none());
        Ok(())
    }

    #[test]
    fn picture_sources_build_their_addresses() {
        let facts = PictureFacts {
            id: "abc".into(),
            set: "m10".into(),
            number: "146".into(),
            name: "Lightning Bolt".into(),
            multiverse_id: Some(191089),
            token: false,
        };
        let link = "https://cards.scryfall.io/normal/front/a/b/abc.jpg?1";
        let address = |source: PictureSource| picture_address(&source, Some(link), &facts);
        assert_eq!(
            address(PictureSource::ScryfallNormal).as_deref(),
            Some(link)
        );
        assert_eq!(
            address(PictureSource::ScryfallLarge).as_deref(),
            Some("https://cards.scryfall.io/large/front/a/b/abc.jpg?1")
        );
        assert_eq!(
            address(PictureSource::ScryfallSmall).as_deref(),
            Some("https://cards.scryfall.io/small/front/a/b/abc.jpg?1")
        );
        assert_eq!(
            address(PictureSource::Gatherer).as_deref(),
            Some("https://gatherer.wizards.com/Handlers/Image.ashx?multiverseid=191089&type=card")
        );
        assert_eq!(
            address(PictureSource::Custom(
                "https://pics.example/{set}/{number}-{name}.jpg".into()
            ))
            .as_deref(),
            Some("https://pics.example/m10/146-Lightning%20Bolt.jpg")
        );
        assert_eq!(
            address(PictureSource::Custom("file:///{set}.jpg".into())),
            None,
            "only web addresses"
        );
        let no_gatherer = PictureFacts {
            multiverse_id: None,
            ..facts.clone()
        };
        let art = CardArt {
            printing: Some("abc".into()),
            face: 0,
            bytes: None,
            link: Some(link.into()),
            facts: no_gatherer,
            localized: None,
        };
        assert_eq!(
            art_address(&art, &PictureSource::Gatherer),
            Some((link.to_owned(), false)),
            "a printing Gatherer lacks, such as a token, comes from Scryfall"
        );
    }

    #[test]
    fn stock_cards_are_searchable_importable_and_keep_their_art_after_restart() -> Result<()> {
        use crate::deck_list::{self, Format};
        let directory = tempfile::tempdir()?;
        let store = Store::open_client(directory.path())?;
        let count = store.count()?;
        assert_eq!(count, 379);
        assert!(!store.has_download()?);
        assert!(!store.has_card_rules()?);
        let card = store
            .card_name_index()?
            .into_iter()
            .find(|c| c.name == "Admiral Ackbar")
            .unwrap();
        assert!(card.rules.contains("Starship"));
        let list = deck_list::parse(
            "1 Admiral Ackbar\n1 Blinding Radiance\n1 C-Pillar of the Paruns",
            Format::Text,
        );
        let resolved = deck_list::resolve(list, "Custom", &store)?;
        assert_eq!(resolved.cards, 3, "{:?}", resolved.problems);
        let first = &resolved.deck.section(Zone::Main).entries[0];
        assert_eq!((&*first.set_code, &*first.number), ("SWS", "35"));
        let art = store
            .card_art("SWS", "35", "Admiral Ackbar", false, 0)?
            .unwrap();
        assert!(art.link.as_deref().unwrap().contains("imgur"));
        store.cache_art(&art, b"preserved")?;
        drop(store);
        let store = Store::open_client(directory.path())?;
        assert_eq!(store.count()?, count);
        let art = store
            .card_art("SWS", "35", "Admiral Ackbar", false, 0)?
            .unwrap();
        assert_eq!(art.bytes.unwrap(), b"preserved");
        Ok(())
    }

    #[test]
    fn stock_upgrade_applies_to_existing_and_refreshed_printings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let line = br#"{"id":"00000000-0000-0000-0000-000000000057","name":"Lightning Bolt","set":"lea","set_name":"Alpha","collector_number":"161","layout":"normal","type_line":"Instant","legalities":{"historic":"legal"}}"#;
        store.import_lines(Cursor::new(line))?;
        store.0.execute(
            "UPDATE card_rules SET rules=json_set(rules, '$.legal.historic', 'legal')",
            [],
        )?;
        drop(store);
        let mut store = Store::open_client(dir.path())?;
        assert!(store.has_download()? && store.has_card_rules()?);
        let legacy = tempfile::tempdir()?;
        let mut old = Store::open(legacy.path())?;
        old.import_lines(Cursor::new(line))?;
        old.0.execute("DELETE FROM card_rules", [])?;
        drop(old);
        let mut upgraded = Store::open_client(legacy.path())?;
        assert!(upgraded.has_download()? && !upgraded.has_card_rules()?);
        upgraded.import_lines(Cursor::new(line))?;
        assert!(upgraded.has_card_rules()?);
        assert_eq!(
            store.card_rules("Lightning Bolt")?.unwrap().legal["historic"],
            "banned"
        );
        store.import_lines(Cursor::new(line))?;
        assert_eq!(
            store.card_rules("Lightning Bolt")?.unwrap().legal["historic"],
            "banned"
        );
        Ok(())
    }

    #[test]
    fn grabbag_pictures_and_the_hosted_index_fill_what_scryfall_lacks() -> Result<()> {
        assert!(
            grabbag_link("SWS", "Admiral Ackbar", 0)
                .is_some_and(|link| link.starts_with("https://i.imgur.com/"))
        );
        assert_ne!(
            grabbag_link("SWS", "Forest", 1),
            grabbag_link("SWS", "Forest", 2),
            "a basic land's arts by variant"
        );
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let ackbar = store
            .card_art("SWS", "1", "Admiral Ackbar", false, 0)?
            .unwrap();
        assert!(ackbar.printing.is_none());
        let address = ackbar.link.clone().unwrap();
        assert_eq!(
            art_address(&ackbar, &PictureSource::ScryfallLarge),
            Some((address.clone(), false))
        );
        store.cache_art(&ackbar, b"ackbar")?;
        let cached = store
            .card_art("SWS", "1", "Admiral Ackbar", false, 0)?
            .unwrap();
        assert_eq!(cached.bytes.as_deref(), Some(&b"ackbar"[..]));
        // The hosted index, as a refresh keeps it: one card no local rule finds.
        let index = "# header\ncard\tXYZ\t7\tOdd Card\thttps://cards.scryfall.io/normal/front/o/d/odd.jpg\t\t0\n";
        assert_eq!(store.import_hosted_pictures(Cursor::new(index))?, 1);
        let odd = store.card_art("XYZ", "7", "Odd Card", false, 0)?.unwrap();
        assert_eq!(
            odd.link.as_deref(),
            Some("https://cards.scryfall.io/normal/front/o/d/odd.jpg")
        );
        assert!(store.card_art("XYZ", "8", "Odd Card", false, 0)?.is_none());
        Ok(())
    }

    #[test]
    fn pictures_move_out_of_the_catalogue_and_to_a_chosen_folder() -> Result<()> {
        let data = tempfile::tempdir()?;
        // A catalogue from before: a picture kept inside it.
        {
            let old = Connection::open(data.path().join("catalogue.sqlite3"))?;
            old.execute_batch(
                "CREATE TABLE picture_cache (address TEXT PRIMARY KEY, bytes BLOB NOT NULL);
                 INSERT INTO picture_cache VALUES ('https://example.com/a.jpg', x'0102030405');
                 CREATE TABLE localized_pictures (printing_id TEXT NOT NULL, face INTEGER NOT NULL,
                     lang TEXT NOT NULL, bytes BLOB,
                     PRIMARY KEY (printing_id, face, lang));
                 INSERT INTO localized_pictures VALUES ('a', 0, 'de', x'01');",
            )?;
        }
        let store = Store::open(data.path())?;
        assert_eq!(store.picture_cache_bytes()?, 5, "moved over");
        // A picture in another language from before its quality was looked at goes, though it
        // was kept in the catalogue file.
        let localized: i64 = store.0.query_row(
            "SELECT COUNT(*) FROM pictures.localized_pictures",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(localized, 0);
        // As SQLite names the file: resolved, so macOS's /var reads as /private/var.
        assert!(same_path(
            &store.pictures_file()?,
            &data.path().join(PICTURES_FILE)
        ));
        let in_catalogue: bool = store.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_master WHERE name = 'picture_cache')",
            [],
            |row| row.get(0),
        )?;
        assert!(!in_catalogue, "gone from the catalogue file");
        // A folder of the player's choosing: copied there, used from the next start.
        let chosen = tempfile::tempdir()?;
        store.move_pictures(chosen.path())?;
        // A picture fetched after the move, before the restart, lands in the old file.
        store.0.execute(
            "INSERT INTO picture_cache (address, bytes) VALUES ('https://example.com/b.jpg', x'0607')",
            [],
        )?;
        assert!(store.move_pictures(chosen.path()).is_err(), "not twice");
        let other = tempfile::tempdir()?;
        assert!(store.move_pictures(other.path()).is_err(), "one move a run");
        // Another connection of the same run keeps the file in use.
        let loader = Store::open(data.path())?;
        assert!(same_path(
            &loader.pictures_file()?,
            &data.path().join(PICTURES_FILE)
        ));
        assert!(
            data.path().join(PICTURES_FILE).exists(),
            "not removed while in use"
        );
        drop((store, loader));
        forget_pictures_choice(data.path());
        let store = Store::open(data.path())?;
        assert!(same_path(
            &store.pictures_file()?,
            &chosen.path().join(PICTURES_FILE)
        ));
        assert_eq!(
            store.picture_cache_bytes()?,
            7,
            "the later picture came over too"
        );
        assert_eq!(store.next_picture_folder()?, None);
        assert!(
            !data.path().join(PICTURES_FILE).exists(),
            "the copy left behind is removed"
        );
        Ok(())
    }

    #[test]
    fn a_moved_catalogue_takes_the_changes_made_before_the_restart() -> Result<()> {
        let (old, new) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let store = Store::open(old.path())?;
        store.save_setting("deck-formats", &1)?;
        // As `move_catalogue` copies it (it needs the client's own folders to run).
        let old_file = store.catalogue_file()?;
        store.save_setting(CATALOGUE_LEFT_BEHIND, &old_file.to_string_lossy())?;
        store.save_setting(CATALOGUE_MOVE_PENDING, &true)?;
        let new_file = new.path().join("catalogue.sqlite3");
        store
            .0
            .execute("VACUUM main INTO ?1", [new_file.to_string_lossy()])?;
        store.0.execute(
            "DELETE FROM settings WHERE key IN (?, ?)",
            [CATALOGUE_LEFT_BEHIND, CATALOGUE_MOVE_PENDING],
        )?;
        // Used on until the restart: a change the copy doesn't have.
        store.save_setting("deck-formats", &2)?;
        drop(store);
        // A start cut off while copying left half a copy: this one copies again.
        fs::write(new.path().join("catalogue.sqlite3.moving"), b"half")?;
        let moved = Store::open(new.path())?;
        assert_eq!(moved.setting::<i32>("deck-formats")?, Some(2));
        assert!(!old_file.exists(), "the copy left behind is removed");
        assert_eq!(moved.setting::<bool>(CATALOGUE_MOVE_PENDING)?, None);
        // Changes in the new place are never replaced again.
        moved.save_setting("deck-formats", &3)?;
        drop(moved);
        take_moved_catalogue_into(&new_file)?;
        assert_eq!(
            Store::open(new.path())?.setting::<i32>("deck-formats")?,
            Some(3)
        );
        Ok(())
    }

    #[test]
    fn pictures_and_the_catalogue_moved_in_one_run_both_move() -> Result<()> {
        // Pictures first, then the catalogue, and the other way round.
        for pictures_first in [true, false] {
            let (old, new, chosen) = (
                tempfile::tempdir()?,
                tempfile::tempdir()?,
                tempfile::tempdir()?,
            );
            let store = Store::open(old.path())?;
            store.0.execute(
                "INSERT INTO picture_cache (address, bytes) VALUES ('https://example.com/a.jpg', x'0102')",
                [],
            )?;
            if pictures_first {
                store.move_pictures(chosen.path())?;
                store.copy_into(new.path())?;
                assert!(
                    store
                        .next_picture_folder()?
                        .is_some_and(|folder| same_path(&folder, chosen.path())),
                    "the pictures' choice still waits for the next start"
                );
            } else {
                store.copy_into(new.path())?;
                store.move_pictures(chosen.path())?;
            }
            drop(store);
            forget_pictures_choice(old.path());
            let moved = Store::open(new.path())?;
            assert!(
                same_path(&moved.pictures_file()?, &chosen.path().join(PICTURES_FILE)),
                "pictures first: {pictures_first}"
            );
            assert_eq!(moved.picture_cache_bytes()?, 2);
            assert_eq!(moved.next_picture_folder()?, None);
            assert!(!old.path().join(PICTURES_FILE).exists());
            assert!(!old.path().join("catalogue.sqlite3").exists());
        }
        Ok(())
    }

    #[test]
    fn pictures_in_use_while_their_folder_is_missing_stay_in_use_when_the_catalogue_moves()
    -> Result<()> {
        let (old, new) = (tempfile::tempdir()?, tempfile::tempdir()?);
        // Pictures kept on a drive that isn't there at this start: they fall back to the
        // catalogue's folder.
        let store = Store::open(old.path())?;
        store.save_setting(
            PICTURE_FOLDER,
            &old.path().join("unplugged").to_string_lossy(),
        )?;
        drop(store);
        forget_pictures_choice(old.path());
        let store = Store::open(old.path())?;
        assert_eq!(store.next_picture_folder()?, None);
        store.0.execute(
            "INSERT INTO picture_cache (address, bytes) VALUES ('https://example.com/a.jpg', x'0102')",
            [],
        )?;
        store.copy_into(new.path())?;
        drop(store);
        forget_pictures_choice(old.path());
        let moved = Store::open(new.path())?;
        assert!(same_path(
            &moved.pictures_file()?,
            &old.path().join(PICTURES_FILE)
        ));
        assert_eq!(moved.picture_cache_bytes()?, 2);
        Ok(())
    }

    #[test]
    fn a_catalogue_that_cant_be_copied_again_stays_where_it_was() -> Result<()> {
        let (old, new) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let store = Store::open(old.path())?;
        let old_file = store.catalogue_file()?;
        store.save_setting(CATALOGUE_LEFT_BEHIND, &old_file.to_string_lossy())?;
        store.save_setting(CATALOGUE_MOVE_PENDING, &true)?;
        store.0.execute(
            "VACUUM main INTO ?1",
            [new.path().join("catalogue.sqlite3").to_string_lossy()],
        )?;
        drop(store);
        // The fresh copy can't be written.
        fs::create_dir(new.path().join("catalogue.sqlite3.moving"))?;
        let moved = Store::open(new.path())?;
        assert!(old_file.exists(), "the catalogue left behind stays");
        assert_eq!(moved.setting::<String>(CATALOGUE_LEFT_BEHIND)?, None);
        assert_eq!(moved.setting::<bool>(CATALOGUE_MOVE_PENDING)?, None);
        Ok(())
    }

    #[test]
    fn verbatim_drive_paths_read_plainly() {
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\D:\Stuff\xmage\images")),
            PathBuf::from(r"D:\Stuff\xmage\images")
        );
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\?\UNC\server\share")
        );
        assert_eq!(
            plain_path(PathBuf::from("/home/player")),
            PathBuf::from("/home/player")
        );
    }

    #[test]
    fn decks_kept_in_the_catalogue_are_written_out_once() -> Result<()> {
        let data = tempfile::tempdir()?;
        let store = Store::open(data.path())?;
        let deck = Deck::parse("NAME:Old Elves\n4 [M10:146] Lightning Bolt\n", "x")?;
        store.0.execute(
            "INSERT INTO decks (id, name, contents, revision) VALUES (?, ?, ?, 3)",
            params![deck.id, deck.name, serde_json::to_string(&deck)?],
        )?;
        store.0.execute(
            "INSERT INTO active_deck (slot, deck_id) VALUES (1, ?)",
            [&deck.id],
        )?;
        let mut formats = HashMap::new();
        formats.insert(deck.id.clone(), "Modern".to_owned());
        store.save_setting("deck-formats", &formats)?;
        store.save_setting("play-deck", &deck.id)?;
        // As in a catalogue from before decks were files: not written out yet.
        store
            .0
            .execute("DELETE FROM settings WHERE key = ?", [DECKS_WRITTEN_OUT])?;
        // An empty deck (the old catalogue allowed one) is written out too.
        let empty = Deck::new("Empty one".to_owned());
        store.0.execute(
            "INSERT INTO decks (id, name, contents, revision) VALUES (?, ?, ?, 1)",
            params![empty.id, empty.name, serde_json::to_string(&empty)?],
        )?;
        let listed = store.decks()?;
        assert_eq!(
            listed.len(),
            2,
            "{:?}",
            listed.iter().map(|deck| &deck.id).collect::<Vec<_>>()
        );
        assert_eq!(
            (listed[1].id.as_str(), listed[1].name.as_str()),
            ("Old Elves.dck", "Old Elves")
        );
        assert!(
            store.load_deck("Empty one.dck").is_ok(),
            "an empty deck opens"
        );
        assert!(data.path().join("decks/Old Elves.dck").is_file());
        let (active, _) = store.active_deck()?.expect("the active deck follows");
        assert_eq!(active.id, "Old Elves.dck");
        let formats: HashMap<String, String> = store.setting("deck-formats")?.unwrap();
        assert_eq!(
            formats.get("Old Elves.dck").map(String::as_str),
            Some("Modern")
        );
        assert_eq!(
            store.setting::<String>("play-deck")?.as_deref(),
            Some("Old Elves.dck")
        );
        // Once only: a second listing writes nothing more.
        assert_eq!(store.decks()?.len(), 2);
        assert!(
            store.load_deck("../outside.dck").is_err(),
            "no way out of the folder"
        );
        Ok(())
    }

    #[test]
    fn network_folders_are_told_apart() {
        assert!(is_network_folder(Path::new(r"\\server\share\pictures")));
        assert!(is_network_folder(Path::new(r"\\?\UNC\server\share")));
        assert!(is_network_folder(Path::new("//server/share")));
        assert!(!is_network_folder(Path::new(r"\\?\C:\pictures")));
        assert!(!is_network_folder(Path::new("/home/player/pictures")));
    }

    #[test]
    fn only_scryfalls_file_hosts_go_without_a_pause() {
        assert!(is_unlimited_picture_host(
            "https://cards.scryfall.io/normal/front/a/b/ab.jpg"
        ));
        assert!(!is_unlimited_picture_host(
            "https://api.scryfall.com/cards/m10/146/de"
        ));
        assert!(!is_unlimited_picture_host(
            "http://cards.scryfall.io/normal/a.jpg"
        ));
        assert!(!is_unlimited_picture_host("https://evilscryfall.io/a.jpg"));
        assert!(!is_unlimited_picture_host("https://i.imgur.com/a.jpg"));
    }

    #[test]
    fn a_size_limit_removes_the_pictures_shown_longest_ago() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let ackbar = store
            .card_art("SWS", "1", "Admiral Ackbar", false, 0)?
            .unwrap();
        let mut other = ackbar.clone();
        other.link = Some("https://example.com/other.jpg".to_owned());
        store.cache_art(&ackbar, &[1; 600])?;
        store.cache_art(&other, &[2; 600])?;
        assert_eq!(store.picture_cache_bytes()?, 1_200);
        // Ackbar was shown long ago, the other just now.
        store.0.execute(
            "UPDATE picture_cache SET used = 1 WHERE address = ?",
            [ackbar.link.as_deref().unwrap()],
        )?;
        store.touch_picture(&other, "en")?;
        assert_eq!(store.trim_picture_cache(0)?, 0, "no limit");
        assert_eq!(store.trim_picture_cache(2_000)?, 0, "under the limit");
        assert_eq!(store.trim_picture_cache(1_000)?, 600);
        assert!(
            store
                .card_art("SWS", "1", "Admiral Ackbar", false, 0)?
                .unwrap()
                .bytes
                .is_none(),
            "the one shown longest ago went"
        );
        assert_eq!(store.picture_cache_bytes()?, 600);
        assert_eq!(store.clear_picture_cache()?, (600, true));
        assert_eq!(store.picture_cache_bytes()?, 0);
        Ok(())
    }

    #[test]
    fn deck_settings_follow_a_new_deck_whatever_deck_is_played() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let mut formats = HashMap::new();
        formats.insert("new-deck".to_owned(), "Modern".to_owned());
        store.save_setting("deck-formats", &formats)?;
        // Play vs computer set to the deck open in the editor, as the lobby saves it.
        store.save_setting(PLAY_DECK_SETTING, &None::<String>)?;
        store.rename_deck_settings("new-deck", "Tron.dck")?;
        let formats: HashMap<String, String> = store.setting("deck-formats")?.unwrap();
        assert_eq!(formats.get("Tron.dck").map(String::as_str), Some("Modern"));
        assert_eq!(
            store.setting::<Option<String>>(PLAY_DECK_SETTING)?,
            Some(None)
        );
        // A deck chosen to play follows its new file.
        store.save_setting(PLAY_DECK_SETTING, &Some("Tron.dck"))?;
        store.rename_deck_settings("Tron.dck", "Tron (2).dck")?;
        assert_eq!(
            store
                .setting::<Option<String>>(PLAY_DECK_SETTING)?
                .flatten()
                .as_deref(),
            Some("Tron (2).dck")
        );
        Ok(())
    }

    #[test]
    fn a_deleted_deck_leaves_its_file_and_settings_behind() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let deck = |name: &str| Deck::parse(&format!("NAME:{name}\n4 [QAC:1] Main\n"), name);
        let (tron, _) = store.save_deck(&deck("Tron")?, None)?;
        let (elves, _) = store.save_deck(&deck("Elves")?, None)?;
        let mut formats = HashMap::new();
        formats.insert(tron.clone(), "Modern".to_owned());
        formats.insert(elves.clone(), "Pauper".to_owned());
        store.save_setting("deck-formats", &formats)?;
        let mut covers = serde_json::Map::new();
        covers.insert(tron.clone(), serde_json::json!(["QAC", "1", "Main"]));
        covers.insert(elves.clone(), serde_json::json!(["QAC", "1", "Main"]));
        store.save_setting("deck-covers", &covers)?;
        store.save_setting(PLAY_DECK_SETTING, &Some(&tron))?;
        store.save_setting(TABLE_DECK_SETTING, &Some(&tron))?;
        store.open_deck(&tron)?;
        store.delete_deck(&tron)?;
        assert!(
            store.setting::<String>(ACTIVE_DECK)?.is_none(),
            "no longer the deck open last"
        );
        assert!(!directory.path().join("decks").join(&tron).exists());
        let left: Vec<String> = store.decks()?.into_iter().map(|deck| deck.id).collect();
        assert_eq!(left, vec![elves.clone()]);
        let formats: HashMap<String, String> = store.setting("deck-formats")?.unwrap();
        assert_eq!(formats.get(&tron), None);
        assert_eq!(formats.get(&elves).map(String::as_str), Some("Pauper"));
        let covers: serde_json::Map<String, serde_json::Value> =
            store.setting("deck-covers")?.unwrap();
        assert_eq!(covers.keys().collect::<Vec<_>>(), vec![&elves]);
        assert_eq!(
            store.setting::<Option<String>>(PLAY_DECK_SETTING)?,
            Some(None),
            "Play vs computer goes back to the deck open in Decks"
        );
        assert_eq!(
            store.setting::<Option<String>>(TABLE_DECK_SETTING)?,
            Some(None),
            "the next table doesn't start at the deleted deck"
        );
        // A new deck saved as the same file starts with nothing of the old one's.
        let (again, _) = store.save_deck(&deck("Tron")?, None)?;
        assert_eq!(again, tron);
        let formats: HashMap<String, String> = store.setting("deck-formats")?.unwrap();
        assert_eq!(formats.get(&again), None);
        assert_eq!(
            store.setting::<Option<String>>(TABLE_DECK_SETTING)?,
            Some(None)
        );
        store.delete_deck(&again)?;
        // The other deck chosen to play stays chosen; a file gone already counts as deleted.
        store.save_setting(PLAY_DECK_SETTING, &Some(&elves))?;
        store.delete_deck(&tron)?;
        assert_eq!(
            store
                .setting::<Option<String>>(PLAY_DECK_SETTING)?
                .flatten()
                .as_deref(),
            Some(elves.as_str())
        );
        // Nothing outside the decks folder is touched.
        assert!(store.delete_deck("../catalogue.sqlite3.dck").is_err());
        // A file that can't be removed (here a folder named like a deck) keeps its settings.
        fs::create_dir(directory.path().join("decks").join("Stuck.dck"))?;
        store.save_setting(
            "deck-formats",
            &HashMap::from([("Stuck.dck".to_owned(), "Legacy".to_owned())]),
        )?;
        store.save_setting(PLAY_DECK_SETTING, &Some("Stuck.dck"))?;
        assert!(store.delete_deck("Stuck.dck").is_err());
        let formats: HashMap<String, String> = store.setting("deck-formats")?.unwrap();
        assert_eq!(formats.get("Stuck.dck").map(String::as_str), Some("Legacy"));
        assert_eq!(
            store
                .setting::<Option<String>>(PLAY_DECK_SETTING)?
                .flatten()
                .as_deref(),
            Some("Stuck.dck")
        );
        Ok(())
    }

    #[test]
    fn a_windows_place_counts_only_right_inside_its_folder() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let decks = wide(r"\Device\HarddiskVolume3\Library\decks");
        let child = |place: &str, name: &str| is_child_place(&decks, &wide(place), &wide(name));
        assert!(child(
            r"\Device\HarddiskVolume3\Library\decks\archive",
            "archive"
        ));
        // The name as the deck list has it may differ in case from the file's own.
        assert!(child(
            r"\Device\HarddiskVolume3\Library\decks\Elves.dck",
            "elves.dck"
        ));
        // A folder beside it differing only in case (as in a case-sensitive folder) is not it.
        assert!(!child(
            r"\Device\HarddiskVolume3\Library\DECKS\archive",
            "archive"
        ));
        // Nor a name further down, a different name, a longer folder name or the folder itself.
        assert!(!child(
            r"\Device\HarddiskVolume3\Library\decks\a\archive",
            "archive"
        ));
        assert!(!child(
            r"\Device\HarddiskVolume3\Library\decks\archived",
            "archive"
        ));
        assert!(!child(
            r"\Device\HarddiskVolume3\Library\decks2\archive",
            "archive"
        ));
        assert!(!child(r"\Device\HarddiskVolume3\Library\decks", "decks"));
        assert!(!child(r"\Device\HarddiskVolume3\Library\decks\", ""));
        // A drive's top folder, given with its separator, takes its entries the same way.
        let top = wide(r"\Device\HarddiskVolume3\");
        assert!(is_child_place(
            &top,
            &wide(r"\Device\HarddiskVolume3\decks"),
            &wide("decks")
        ));
    }

    #[test]
    fn a_windows_path_is_made_long_as_std_makes_it() {
        let made = |path: &str| {
            String::from_utf16_lossy(&verbatim(&path.encode_utf16().collect::<Vec<u16>>()))
        };
        assert_eq!(made(r"C:\Library\decks"), r"\\?\C:\Library\decks");
        assert_eq!(made(r"\\server\share\decks"), r"\\?\UNC\server\share\decks");
        assert_eq!(made(r"\\.\C:\decks"), r"\\?\C:\decks");
        // A volume without a drive letter, by its name, stays as it is.
        assert_eq!(made(r"\\?\Volume{1b3c}\decks"), r"\\?\Volume{1b3c}\decks");
        assert_eq!(made(r"\??\C:\decks"), r"\??\C:\decks");
    }

    #[test]
    fn a_transaction_whose_commit_fails_is_rolled_back() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        // A deferred foreign key fails only at COMMIT, which leaves the transaction open.
        store.0.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE parent (id INTEGER PRIMARY KEY);
             CREATE TABLE child (parent INTEGER REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED);",
        )?;
        let done = store.immediate(|| {
            store.save_setting("kept", &1)?;
            store.0.execute("INSERT INTO child VALUES (1)", [])?;
            Ok(())
        });
        assert!(done.is_err(), "the commit fails");
        assert!(
            store.0.is_autocommit(),
            "no transaction left open (Fable, review of 7b156df)"
        );
        assert_eq!(store.setting::<i32>("kept")?, None, "rolled back");
        store.save_setting("after", &2)?;
        assert_eq!(store.setting::<i32>("after")?, Some(2));
        Ok(())
    }

    /// A junction (a folder link anyone may make on Windows) at `link`, leading to `target`.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) -> Result<()> {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()?;
        ensure!(made.status.success(), "mklink /J: {made:?}");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn deleting_a_deck_on_windows_never_follows_a_junction_out_of_the_decks_folder() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let (kept, _) = store.save_deck(&Deck::parse("4 [QAC:1] Main\n", "Kept")?, None)?;
        let decks = directory.path().join("decks");
        let outside = tempfile::tempdir()?;
        let sentinel = outside.path().join("Sentinel.dck");
        fs::write(&sentinel, "NAME:Sentinel\n1 [QAC:1] Main\n")?;
        // A junction to a folder outside, in the store's own delete and in the removal itself.
        junction(&decks.join("linked"), outside.path())?;
        assert!(store.delete_deck("linked/Sentinel.dck").is_err());
        assert!(remove_deck_file(&decks, Path::new("linked/Sentinel.dck")).is_err());
        assert!(sentinel.is_file(), "the file outside is kept");
        // A deck in a folder, a read-only deck and one whose path passes 260 characters go.
        fs::create_dir(decks.join("sub"))?;
        fs::write(decks.join("sub").join("Nested.dck"), "NAME:Nested\n")?;
        remove_deck_file(&decks, Path::new("sub/Nested.dck"))?;
        assert!(!decks.join("sub").join("Nested.dck").exists());
        let read_only = decks.join("Burn.dck");
        fs::write(&read_only, "NAME:Burn\n")?;
        let mut permissions = fs::metadata(&read_only)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&read_only, permissions)?;
        remove_deck_file(&decks, Path::new("Burn.dck"))?;
        assert!(fs::symlink_metadata(&read_only).is_err());
        let deep = ["a"; 5].map(|letter| letter.repeat(60)).join("/");
        let long = decks.join(&deep).join("Long.dck");
        fs::create_dir_all(decks.join(&deep))?;
        fs::write(&long, "NAME:Long\n")?;
        assert!(long.as_os_str().len() > 260);
        remove_deck_file(&decks, &Path::new(&deep).join("Long.dck"))?;
        assert!(fs::symlink_metadata(&long).is_err());
        // A file not there is "not found"; a decks folder that is itself a junction works.
        let missing = remove_deck_file(&decks, Path::new("Gone.dck")).unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        let chosen = directory.path().join("chosen");
        junction(&chosen, &decks)?;
        fs::write(decks.join("Via.dck"), "NAME:Via\n")?;
        remove_deck_file(&chosen, Path::new("Via.dck"))?;
        assert!(!decks.join("Via.dck").exists());
        store.delete_deck(&kept)?;
        assert!(!decks.join(&kept).exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_deck_never_follows_a_link_out_of_the_decks_folder() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let (kept, _) = store.save_deck(&Deck::parse("4 [QAC:1] Main\n", "Kept")?, None)?;
        let outside = tempfile::tempdir()?;
        let sentinel = outside.path().join("Sentinel.dck");
        fs::write(&sentinel, "NAME:Sentinel\n1 [QAC:1] Main\n")?;
        let decks = directory.path().join("decks");
        std::os::unix::fs::symlink(outside.path(), decks.join("linked"))?;
        std::os::unix::fs::symlink(&sentinel, decks.join("Linked.dck"))?;
        assert!(store.delete_deck("linked/Sentinel.dck").is_err());
        assert!(store.delete_deck("Linked.dck").is_err());
        assert!(sentinel.is_file(), "the file outside is kept");
        assert!(fs::symlink_metadata(decks.join("Linked.dck")).is_ok());
        // A folder swapped for a link after the check is still not followed (Codex, review of
        // 7b156df): the removal itself refuses it.
        assert!(remove_deck_file(&decks, Path::new("linked/Sentinel.dck")).is_err());
        assert!(remove_deck_file(&decks, Path::new("Linked.dck")).is_err());
        assert!(sentinel.is_file(), "the file outside is kept");
        fs::create_dir(decks.join("sub"))?;
        fs::write(decks.join("sub").join("Nested.dck"), "NAME:Nested\n")?;
        remove_deck_file(&decks, Path::new("sub/Nested.dck"))?;
        assert!(!decks.join("sub").join("Nested.dck").exists());
        // A folder you may write in and pass through but not list: removing a file by its
        // name works there, as it did by its path (Codex, reviews of 35a74d4 and 6820efa).
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir(decks.join("unlisted"))?;
            fs::write(decks.join("unlisted").join("Hidden.dck"), "NAME:Hidden\n")?;
            fs::set_permissions(decks.join("unlisted"), fs::Permissions::from_mode(0o300))?;
            let removed = remove_deck_file(&decks, Path::new("unlisted/Hidden.dck"));
            fs::set_permissions(decks.join("unlisted"), fs::Permissions::from_mode(0o755))?;
            removed?;
            assert!(!decks.join("unlisted").join("Hidden.dck").exists());
        }
        // A decks folder that is itself a link, chosen so, works.
        let chosen = directory.path().join("chosen");
        std::os::unix::fs::symlink(&decks, &chosen)?;
        fs::write(decks.join("Via.dck"), "NAME:Via\n")?;
        remove_deck_file(&chosen, Path::new("Via.dck"))?;
        assert!(!decks.join("Via.dck").exists());
        store.delete_deck(&kept)?;
        assert!(!decks.join(&kept).exists());
        Ok(())
    }

    #[test]
    fn finished_games_make_a_record() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let game = |deck: &str, format: &str, won: bool| GameRecord {
            finished: 1,
            deck: deck.into(),
            format: format.into(),
            opponents: "Computer 1".into(),
            won,
            turns: 7,
            seconds: 300,
        };
        store.record_game(&game("Burn", "Constructed - Modern", true))?;
        store.record_game(&game("Burn", "Constructed - Modern", false))?;
        store.record_game(&game("Elves", "Constructed - Pauper", true))?;
        let decks = store.game_tallies(RecordBy::Deck)?;
        assert_eq!(decks[0], ("Burn".to_owned(), Tally { games: 2, wins: 1 }));
        assert_eq!(decks[0].1.text(), "1 of 2 won (50 %)");
        assert_eq!(store.game_tallies(RecordBy::Format)?.len(), 2);
        assert_eq!(
            store.game_tallies(RecordBy::Opponents)?,
            [("Computer 1".to_owned(), Tally { games: 3, wins: 2 })]
        );
        Ok(())
    }

    #[test]
    fn generated_decks_draw_only_cards_xmage_has() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        for (id, name, set, number) in [
            ("bolt-m11", "Lightning Bolt", "m11", "149"),
            ("bolt-2xm", "Lightning Bolt", "2xm", "129"),
            ("quark", "Unreleased Card", "xyz", "1"),
        ] {
            store.0.execute(
                "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text,
                     faces, type_line, mana_value)
                 VALUES (?, ?, ?, 'Fixture', ?, 0, '', '[]', 'Instant', 1)",
                params![id, name, set, number],
            )?;
            store.0.execute(
                "INSERT OR IGNORE INTO card_rules (name, rules)
                 VALUES (?, '{\"legal\":{\"vintage\":\"legal\"}}')",
                [name],
            )?;
        }
        let pool = |store: &Store| -> Result<Vec<(String, String)>> {
            let mut cards: Vec<(String, String)> = store
                .generator_pool(Some("vintage"), &[])?
                .into_iter()
                .map(|card| (card.name, card.set.to_ascii_uppercase()))
                .collect();
            cards.sort();
            Ok(cards)
        };
        assert_eq!(
            pool(&store)?.len(),
            2,
            "every card before XMage's list is here"
        );
        let index = "card\tM11\t149\tLightning Bolt\thttps://cards.scryfall.io/normal/front/a/b/x.jpg\tbolt-m11\t0\n";
        store.import_hosted_pictures(Cursor::new(index))?;
        assert_eq!(
            pool(&store)?,
            [("Lightning Bolt".to_owned(), "M11".to_owned())],
            "only XMage's printings, so the server takes the deck"
        );
        // A joke card, legal in no format: "Any format" takes it from its set, as stock does.
        store.0.execute(
            "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text,
                 faces, type_line, mana_value)
             VALUES ('joke', 'Joke Card', 'unh', 'Fixture', '1', 0, '', '[]', 'Instant', 1)",
            [],
        )?;
        store.0.execute(
            "INSERT INTO card_rules (name, rules)
             VALUES ('Joke Card', '{\"legal\":{\"vintage\":\"not_legal\"}}')",
            [],
        )?;
        let index = "card\tUNH\t1\tJoke Card\thttps://cards.scryfall.io/j.jpg\tjoke\t0\n";
        store.import_hosted_pictures(Cursor::new(index))?;
        let unh = ["unh".to_owned()];
        assert!(store.generator_pool(Some("vintage"), &unh)?.is_empty());
        let any: Vec<String> = store
            .generator_pool(None, &unh)?
            .into_iter()
            .map(|card| card.name)
            .collect();
        assert_eq!(any, ["Joke Card"]);
        Ok(())
    }

    #[test]
    fn decks_are_checked_against_xmages_cards() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let deck = || {
            let mut deck = Deck::new("Burn".into());
            for (zone, set, number, name, quantity) in [
                (Zone::Main, "M11", "149", "Lightning Bolt", 1),
                (Zone::Main, "2XM", "129", "Lightning Bolt", 3),
                (Zone::Sideboard, "XYZ", "1", "Unreleased Card", 2),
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
            deck
        };
        assert_eq!(store.xmage_missing(&deck())?, None, "no index yet");
        let line = |set: &str, number: &str| {
            format!(
                "card\t{set}\t{number}\tLightning Bolt\thttps://cards.scryfall.io/normal/front/a/b/{set}.jpg\tid-{set}\t0\n"
            )
        };
        // XMage has the Bolt in two core sets and a promotional set, not in 2XM.
        let index = [line("M10", "146"), line("M11", "149"), line("SLZ", "7")].concat();
        store.import_hosted_pictures(Cursor::new(index))?;
        let missing = store.xmage_missing(&deck())?.unwrap();
        assert_eq!(missing.len(), 2);
        assert_eq!(
            (missing[0].set.as_str(), missing[0].replacement.clone()),
            ("2XM", Some(("M11".to_owned(), "149".to_owned()))),
            "the newest core set or expansion, not the newer promotion"
        );
        assert_eq!(
            (missing[1].zone, missing[1].replacement.clone()),
            (Zone::Sideboard, None),
            "not in XMage at all"
        );
        let mut fixed = deck();
        for card in &missing {
            if let Some((set, number)) = &card.replacement {
                fixed.reprint(card.zone, (&card.set, &card.number), (set, number))?;
            }
        }
        assert_eq!(fixed.section(Zone::Main).entries.len(), 1, "joined");
        assert_eq!(fixed.count_printing(Zone::Main, "M11", "149"), 4);
        assert_eq!(store.xmage_missing(&fixed)?.unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn download_lists_follow_the_stock_dialog() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        let image = |id: &str| format!("https://cards.scryfall.io/normal/front/a/b/{id}.jpg");
        let printing = |id: u32, name: &str, set: &str, layout: &str, multiverse: Option<u32>| {
            serde_json::json!({
                "id": format!("00000000-0000-0000-0000-{id:012}"), "name": name, "set": set,
                "set_name": "Fixture", "collector_number": id.to_string(), "layout": layout,
                "multiverse_ids": multiverse.into_iter().collect::<Vec<u32>>(),
                "image_uris": { "normal": image(&id.to_string()) },
            })
            .to_string()
        };
        let lines = [
            printing(1, "Plains", "dom", "normal", Some(443285)),
            printing(2, "Llanowar Elves", "dom", "normal", None),
            printing(3, "Soldier", "tdom", "token", None),
        ]
        .join("\n");
        store.import_lines(Cursor::new(lines))?;
        let id = |n: u32| format!("00000000-0000-0000-0000-{n:012}");
        let index = format!(
            "card\tDOM\t250\tPlains\t{}\t{}\t0\ncard\tDOM\t168\tLlanowar Elves\t{}\t{}\t0\ntoken\tDOM\t1\tSoldier\t{}\t{}\t0\ncard\tSWS\t1\tAdmiral Ackbar\thttps://i.imgur.com/JdGpP3p.jpeg\t\t0\n",
            image("1"),
            id(1),
            image("2"),
            id(2),
            image("3"),
            id(3)
        );
        store.import_hosted_pictures(Cursor::new(index))?;
        let queue = |list: PictureList, source: PictureSource| -> Result<(usize, usize)> {
            let queue = store.download_queue(&list, &source, "en", false)?;
            Ok((queue.cards, queue.tokens))
        };
        assert_eq!(
            queue(PictureList::All, PictureSource::ScryfallNormal)?,
            (2, 1)
        );
        assert_eq!(
            queue(PictureList::BasicLands, PictureSource::ScryfallNormal)?,
            (1, 0)
        );
        assert_eq!(
            queue(PictureList::Tokens, PictureSource::ScryfallNormal)?,
            (0, 1)
        );
        assert_eq!(
            queue(PictureList::Set("DOM".into()), PictureSource::ScryfallLarge)?,
            (2, 1)
        );
        assert_eq!(
            queue(PictureList::All, PictureSource::Gatherer)?,
            (1, 0),
            "wizards.com: cards with a multiverse ID only, no tokens"
        );
        assert_eq!(
            queue(PictureList::All, PictureSource::GrabBag)?,
            (1, 0),
            "its own sets"
        );
        let missing = store.download_queue(
            &PictureList::All,
            &PictureSource::ScryfallNormal,
            "en",
            false,
        )?;
        assert_eq!((missing.missing_cards, missing.missing_tokens), (3, 1));
        store.cache_art(&missing.arts[0], b"kept")?;
        assert_eq!(queue(PictureList::All, PictureSource::ScryfallNormal)?.0, 1);
        assert_eq!(
            store
                .download_queue(
                    &PictureList::All,
                    &PictureSource::ScryfallNormal,
                    "en",
                    true
                )?
                .cards,
            2,
            "re-downloading takes what is kept too"
        );
        // In German, Scryfall's cards wait for their German pictures; tokens stay English.
        let german =
            |source: PictureSource| store.download_queue(&PictureList::All, &source, "de", false);
        let queue_de = german(PictureSource::ScryfallNormal)?;
        assert_eq!(
            (queue_de.cards, queue_de.tokens),
            (2, 1),
            "the Llanowar Elves kept in English is wanted in German"
        );
        let named = |name: &str| {
            queue_de
                .arts
                .iter()
                .find(|art| art.facts.name == name)
                .cloned()
                .unwrap()
        };
        let (elves, plains) = (named("Llanowar Elves"), named("Plains"));
        assert_eq!(plains.localized.as_deref(), Some("de"));
        assert_eq!(named("Soldier").localized, None);
        assert_eq!(
            localized_address(&plains, &PictureSource::ScryfallLarge),
            Some((
                "https://api.scryfall.com/cards/dom/1/de".to_owned(),
                "large"
            ))
        );
        // The language's picture is taken only when it is a high-resolution scan.
        let entry = |highres: bool, faces: bool| {
            let uris = |side: &str| {
                format!(r#"{{"large": "https://cards.scryfall.io/large/{side}/a/b/x.jpg"}}"#)
            };
            if faces {
                format!(
                    r#"{{"highres_image": {highres}, "card_faces": [{{"image_uris": {}}}, {{"image_uris": {}}}]}}"#,
                    uris("front"),
                    uris("back")
                )
            } else {
                format!(
                    r#"{{"highres_image": {highres}, "image_uris": {}}}"#,
                    uris("front")
                )
            }
        };
        assert_eq!(
            sharp_picture_link(entry(true, false).as_bytes(), 0, "large"),
            Some(Some(
                "https://cards.scryfall.io/large/front/a/b/x.jpg".to_owned()
            ))
        );
        assert_eq!(
            sharp_picture_link(entry(true, true).as_bytes(), 1, "large"),
            Some(Some(
                "https://cards.scryfall.io/large/back/a/b/x.jpg".to_owned()
            ))
        );
        assert_eq!(
            sharp_picture_link(entry(false, false).as_bytes(), 0, "large"),
            Some(None)
        );
        assert_eq!(sharp_picture_link(b"not json", 0, "large"), None);
        assert_eq!(localized_address(&plains, &PictureSource::Gatherer), None);
        assert!(
            german(PictureSource::Gatherer)?
                .arts
                .iter()
                .all(|art| art.localized.is_none()),
            "wizards.com gives English pictures"
        );
        store.cache_localized(&elves, None)?;
        store.cache_localized(&plains, Some(b"plains de"))?;
        assert_eq!(
            german(PictureSource::ScryfallNormal)?.cards,
            0,
            "Plains kept in German; no German Llanowar Elves, and the English one is kept"
        );
        let mut art = store.card_art("DOM", "250", "Plains", false, 0)?.unwrap();
        store.localize(&mut art, &PictureSource::ScryfallNormal, "de")?;
        assert_eq!(art.bytes.as_deref(), Some(&b"plains de"[..]));
        let mut art = store.card_art("DOM", "250", "Plains", false, 0)?.unwrap();
        store.localize(&mut art, &PictureSource::ScryfallNormal, "fr")?;
        assert_eq!(
            (art.localized.as_deref(), art.bytes.is_none()),
            (Some("fr"), true),
            "not looked for in French yet"
        );
        let mut art = store.card_art("DOM", "250", "Plains", false, 0)?.unwrap();
        store.localize(&mut art, &PictureSource::Gatherer, "de")?;
        assert_eq!(art.localized, None);
        assert_eq!(language_name("zhs"), "Chinese Simplified");
        assert_eq!(language_name("xx"), "English");
        let offered = PictureList::offered(&PictureSource::Gatherer);
        assert_eq!(
            offered[0].1,
            "- ALL images from selected source (can be slow)"
        );
        assert!(!offered.iter().any(|(list, _)| *list == PictureList::Tokens));
        assert!(
            offered
                .iter()
                .any(|(_, label)| label == "Dominaria (DOM, 2018)")
        );
        let grabbag: Vec<String> = PictureList::offered(&PictureSource::GrabBag)
            .into_iter()
            .map(|(_, label)| label)
            .collect();
        assert!(grabbag.contains(&"- TOKEN images".to_owned()));
        assert!(grabbag.iter().any(|label| label.starts_with("Star Wars")));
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
            card(5, "Plague Sliver", "sld", "633Φ", "normal"),
            serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000006", "name": "Commit // Memory",
                "set": "akh", "set_name": "Amonkhet", "collector_number": "211",
                "layout": "split", "image_uris": { "normal": image("6") },
                "card_faces": [
                    { "name": "Commit", "oracle_text": "Put target spell or nonland permanent into its owner's library second from the top." },
                    { "name": "Memory", "oracle_text": "Aftermath (Cast this spell only from your graveyard. Then exile it.)\nEach player shuffles their hand and graveyard into their library, then draws seven cards." }
                ],
            })
            .to_string(),
        ]
        .join("\n");
        assert_eq!(store.import_lines(Cursor::new(lines))?, 6);
        // As XMage's `CardView.rotate`: a split card lies on its side when enlarged; an
        // aftermath card, Scryfall's split layout too, and any other card don't.
        let sideways = |set: &str, number: &str| -> Result<bool> {
            Ok(store
                .card_by_printing(set, number)?
                .is_some_and(|(_, faces)| faces.first().is_some_and(|face| face.sideways)))
        };
        assert!(sideways("DGM", "121")?, "Alive // Well");
        assert!(!sideways("AKH", "211")?, "Commit // Memory");
        assert!(!sideways("LTR", "236")?);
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
            link("SLD", "633Ph", "Plague Sliver", false)?,
            Some(image("5")),
            "XMage's Ph is Scryfall's Φ"
        );
        assert_eq!(
            imgur_referer("https://i.imgur.com/4B4lBl5.jpeg").as_deref(),
            Some("https://imgur.com/4B4lBl5"),
            "the stock GrabBag source's Referer"
        );
        assert_eq!(
            imgur_referer("https://cards.scryfall.io/normal/a.jpg"),
            None
        );
        assert_eq!(imgur_referer("https://i.imgur.com/"), None);
        // Only at the end, as the stock client turns them.
        assert_eq!(scryfall_number("633Ph").as_deref(), Some("633Φ"));
        assert_eq!(scryfall_number("184*").as_deref(), Some("184★"));
        assert_eq!(scryfall_number("5+").as_deref(), Some("5†"));
        assert_eq!(scryfall_number("5+*").as_deref(), Some("5+★"));
        assert_eq!(scryfall_number("*5"), None);
        assert_eq!(scryfall_number("12"), None);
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
        assert_eq!((night.face, night.link.clone()), (1, Some(image("2b"))));
        let elsewhere = store.card_art("XQA", "8", "Elsewhere", false, 1)?.unwrap();
        assert!(
            elsewhere.link.is_none(),
            "links off Scryfall's image host are dropped"
        );
        assert!(
            matches!(
                fetch_picture("https://example.com/elsewhere.jpg", false),
                Err(ImageFetchError::Failed(_))
            ),
            "only Scryfall, Gatherer and imgur, unless the player typed the address"
        );
        assert!(matches!(
            fetch_picture("http://cards.scryfall.io/normal/a.jpg", false),
            Err(ImageFetchError::Failed(_))
        ));
        store.cache_art(&night, b"cached")?;
        let cached = store.card_art("XQA", "7", "Night", false, 1)?.unwrap();
        assert_eq!(cached.bytes.as_deref(), Some(&b"cached"[..]));
        // The back of a two-faced card has a picture of its own; a one-faced card has none past
        // its front.
        let day = "00000000-0000-0000-0000-000000000002";
        assert!(store.has_face_picture(day, 1)?);
        assert!(store.has_face_picture(day, 0)?);
        assert!(!store.has_face_picture("00000000-0000-0000-0000-000000000001", 1)?);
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
            [
                "Lightning Bolt",
                "Mountain",
                "Relentless Rats",
                "Seven Dwarves"
            ],
            "stock includes Seven Dwarves even when the feed omits its legality"
        );
        assert_eq!(
            names(filter(|f| f.sets = vec!["TST".into()]))?,
            [
                "Lightning Bolt",
                "Mountain",
                "Relentless Rats",
                "Seven Dwarves",
                "Lurrus of the Dream-Den"
            ],
            "one set comes in collector-number order"
        );
        assert!(names(filter(|f| f.sets = vec!["xyz".into()]))?.is_empty());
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
    /// Scryfall's rarities: common, uncommon, rare, mythic, and special, which takes in
    /// Scryfall's bonus as the stock Special toggle takes XMage's Bonus.
    pub rarities: Vec<&'static str>,
    /// Mana values, 7 standing for 7 or more.
    pub mana_values: Vec<u8>,
    /// Scryfall's key for a format the card must be legal in.
    pub format: Option<&'static str>,
    /// Only cards legal in Penny Dreadful, as the stock selector's "Penny Dreadful Only".
    pub penny: bool,
    /// The sets' codes in lower case, as the stock selector's set, format, block or several
    /// sets choose; one set's cards come in collector-number order, as the stock card viewer
    /// and MTG Arena's set filter browse a set.
    pub sets: Vec<String>,
}

impl SearchFilter {
    /// Whether any filter beyond the kind is on.
    pub fn narrows(&self) -> bool {
        !self.colours.is_empty()
            || !self.types.is_empty()
            || !self.rarities.is_empty()
            || !self.mana_values.is_empty()
            || self.format.is_some()
            || self.penny
            || !self.sets.is_empty()
    }

    /// The one set chosen, when only one is.
    pub fn one_set(&self) -> Option<&str> {
        match self.sets.as_slice() {
            [set] => Some(set),
            _ => None,
        }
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

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Face {
    pub name: String,
    pub type_line: String,
    pub mana_cost: String,
    pub rules: String,
    pub stats: String,
    /// A split card (Fire // Ice; not an aftermath card), which the stock client's enlarged view
    /// shows turned a quarter clockwise (`CardView.rotate`). Kept on its one face; catalogues
    /// made before it read false until they are updated.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sideways: bool,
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
            sideways: false,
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
    #[serde(default)]
    multiverse_ids: Vec<u32>,
    /// Scryfall's mark for full-art printings, such as the full-art basics of ZEN, UST or HOU.
    #[serde(default)]
    full_art: bool,
}

/// What a card allows in a deck, from Scryfall's legality data and the card's own text. It is
/// kept per card under XMage's name for the card.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct CardRules {
    /// Formats where the card is "legal", "banned" or "restricted". Formats where it
    /// isn't legal at all are left out.
    pub legal: BTreeMap<String, String>,
    /// Colour identity letters in WUBRG order, such as "WU".
    pub identity: String,
    /// Copies allowed past the usual limit: 0 for any number (basic lands and cards that say a
    /// deck can have any number), or the card's own number, such as 7 for Seven Dwarves.
    pub copies: Option<u16>,
    pub companion: bool,
    /// How the card may lead a Commander or Brawl deck; none in rules kept by clients before
    /// 2026-12-06 until **Refresh catalogue** supplies the leader data.
    #[serde(default)]
    pub leader: Option<Leader>,
    /// The sets the card is printed in, by upper-case code, for the formats checked here by
    /// XMage's set rules. None means no catalogue evidence. An empty list means the
    /// local XMage list has no matching printing. Read with the deck's rules.
    #[serde(skip)]
    pub sets: Option<Vec<String>>,
}

impl CardRules {
    fn use_stock(&mut self, card: &crate::stock_cards::Card) {
        for format in crate::legality::FORMATS.iter().filter(|f| f.searchable()) {
            self.legal.remove(format.legality);
        }
        self.legal.extend(card.legal.clone());
        self.identity.clone_from(&card.identity);
    }
}

/// How a card may lead a Commander or Brawl deck, from its type line and text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Leader {
    /// A legendary creature or Vehicle (or Spacecraft with power and toughness), or a card that
    /// says it can be your commander.
    pub commander: bool,
    /// Brawl's leaders: those and legendary planeswalkers.
    pub brawler: bool,
    /// Its kind of partner, which only some others share the lead with (`Leader::pairs`):
    /// "Partner", "Partner—Survivors"…, "with:" and the one card it names, "Friends forever",
    /// "Doctor's companion", or "Doctor" for a Time Lord Doctor.
    pub partner: Option<String>,
    /// "Choose a Background": it may lead beside a Background.
    pub chooses_background: bool,
    /// A Background, which leads only beside a commander that chooses one.
    pub background: bool,
}

impl Leader {
    /// `stats` are the front face's, as `Face::stats` ("5 / 5"): a Spacecraft's power and
    /// toughness are there, not in its rules text.
    pub fn of(type_line: &str, text: &str, stats: &str) -> Self {
        let front = type_line.split(" // ").next().unwrap_or(type_line);
        let legendary = front.contains("Legendary");
        // Grist is a creature everywhere but on the battlefield.
        let creature = front.contains("Creature")
            || (text.contains("isn't on the battlefield, it's a")
                && text.contains("creature in addition to its other types"));
        // Commander also takes a Vehicle, and a Spacecraft with power and toughness; Brawl not.
        let vehicle =
            front.contains("Vehicle") || (front.contains("Spacecraft") && stats.contains(" / "));
        let named = text.contains("can be your commander");
        let commander = (legendary && (creature || vehicle)) || named;
        let line = |start: &str| {
            text.lines()
                .any(|line| line.trim_start().starts_with(start))
        };
        // The partner keyword's line without its reminder text.
        let keyword = text
            .lines()
            .map(|line| line.split(" (").next().unwrap_or(line).trim())
            .find(|line| {
                line.starts_with("Partner")
                    || *line == "Friends forever"
                    || *line == "Doctor's companion"
            });
        let partner = match keyword {
            Some(line) => Some(match line.strip_prefix("Partner with ") {
                Some(name) => format!("with:{name}"),
                None => line.to_owned(),
            }),
            None => front
                .contains("Time Lord Doctor")
                .then(|| "Doctor".to_owned()),
        };
        Self {
            commander,
            brawler: (legendary && creature) || named || front.contains("Planeswalker"),
            partner,
            chooses_background: line("Choose a Background"),
            background: front.contains("Background"),
        }
    }

    /// Whether this card, named `name`, shares the lead with `other` as partners: the same
    /// kind of partner, each other's "Partner with", or a Doctor's companion with a Doctor.
    pub fn pairs(&self, name: &str, other: &Leader, other_name: &str) -> bool {
        let (Some(a), Some(b)) = (self.partner.as_deref(), other.partner.as_deref()) else {
            return false;
        };
        match (a.strip_prefix("with:"), b.strip_prefix("with:")) {
            (Some(a), Some(b)) => a == other_name && b == name,
            (None, None) => match (a, b) {
                ("Doctor's companion", "Doctor") | ("Doctor", "Doctor's companion") => true,
                ("Doctor", _) | ("Doctor's companion", _) => false,
                _ => a == b,
            },
            _ => false,
        }
    }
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
    multiverse_id: Option<u32>,
    full_art: bool,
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

/// A game you finished as a player, kept for your record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameRecord {
    /// When it ended, as seconds since 1970.
    pub finished: i64,
    pub deck: String,
    pub format: String,
    pub opponents: String,
    pub won: bool,
    pub turns: i64,
    pub seconds: i64,
}

/// Games played and won.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub games: u32,
    pub wins: u32,
}

impl Tally {
    /// "3 of 5 won (60 %)".
    pub fn text(self) -> String {
        let share = (self.wins * 100 + self.games / 2)
            .checked_div(self.games)
            .unwrap_or(0);
        format!("{} of {} won ({share} %)", self.wins, self.games)
    }
}

/// What your record is grouped by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordBy {
    Deck,
    Format,
    Opponents,
}

/// A deck printing XMage's card list lacks, and a printing of the same card it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingPrinting {
    pub zone: Zone,
    pub name: String,
    pub set: String,
    pub number: String,
    /// XMage's set code and collector number of another printing of the card.
    pub replacement: Option<(String, String)>,
}

/// Where the board can get a card's picture: a saved or cached image, or Scryfall's link for it.
#[derive(Clone, Debug)]
pub struct CardArt {
    /// The catalogue's printing, or none for a picture known only by its address (`link`).
    pub printing: Option<String>,
    pub face: usize,
    pub bytes: Option<Vec<u8>>,
    pub link: Option<String>,
    /// What another picture source's address is built from.
    pub facts: PictureFacts,
    /// The language to fetch the picture in first (a Scryfall code), when the player chose one
    /// other than English and it hasn't been looked for yet; `bytes` then hold the English one.
    pub localized: Option<String>,
}

pub enum ImageFetchError {
    /// Scryfall answered 429 Too Many Requests and must not be asked again for 30 seconds.
    RateLimited,
    /// The address has no picture (404), as for a card never printed in a language.
    NotFound,
    /// The server answered, but not with the picture (another status, or not an image).
    Failed(anyhow::Error),
    /// No answer: the name lookup or the connection failed, it timed out, or the address or a
    /// redirect couldn't be followed: everything but a server's status. The stock download
    /// counts these, its exceptions, as errors, apart from a server's answers.
    Unreachable(anyhow::Error),
    /// The server answered 200, which ends the stock download's run of failures, but the body
    /// couldn't be read (`read`: an error, as stock counts one) or isn't a picture.
    Broken { error: anyhow::Error, read: bool },
}

/// What a failed request to a picture or Scryfall's API means for the download.
fn fetch_failure(error: ureq::Error, doing: &'static str) -> ImageFetchError {
    match error {
        ureq::Error::StatusCode(429) => ImageFetchError::RateLimited,
        ureq::Error::StatusCode(404) => ImageFetchError::NotFound,
        ureq::Error::StatusCode(_) => {
            ImageFetchError::Failed(anyhow::Error::new(error).context(doing))
        }
        _ => ImageFetchError::Unreachable(anyhow::Error::new(error).context(doing)),
    }
}

/// The languages the stock client offers card pictures in, by Scryfall's codes for them.
pub const PICTURE_LANGUAGES: [(&str, &str); 11] = [
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("zhs", "Chinese Simplified"),
    ("zht", "Chinese Traditional"),
];

/// A language's name, English for a code not offered.
pub fn language_name(code: &str) -> &'static str {
    PICTURE_LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or("English", |(_, name)| name)
}

/// Scryfall's API host, which answers a printing's picture in a language with a redirect to
/// its image host.
const CARD_API_HOST: &str = "api.scryfall.com";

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
            multiverse_id: self.multiverse_ids.first().copied(),
            full_art: self.full_art,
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
            let split = self.layout == "split";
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
            // As XMage's `CardView`: a split card turns, an aftermath card (Scryfall's split
            // layout too, its second half cast from the graveyard) doesn't.
            face.sideways = split && !face.rules.contains("Aftermath");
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
                    leader: Some(Leader::of(
                        &details.type_line,
                        &text,
                        faces.first().map_or("", |face| face.stats.as_str()),
                    )),
                    sets: None,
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

pub struct Store(Connection, PartNames);

/// Cards found by a later part of their name ("Ice" for Fire // Ice), each with when it was
/// looked up, misses too: that search reads every name, too slow to run on each frame a card
/// link's pop-up draws.
#[derive(Default)]
struct PartNames(std::cell::RefCell<HashMap<String, (std::time::Instant, FoundCard)>>);

/// A printing and its faces, or none.
type FoundCard = Option<(Printing, Vec<Face>)>;

/// How long a card found by a part of its name is kept: a catalogue updated meanwhile shows
/// within it.
const PART_NAMES_FOR: Duration = Duration::from_secs(60);

/// The order a card's printings are preferred in when none is asked for: one XMage has (by its
/// card list, the hosted picture index), so the server finds it; then, like XMage, the newest
/// core set or expansion, then other paper sets, then anything.
const PREFERRED_ORDER: &str =
    "ORDER BY EXISTS (SELECT 1 FROM hosted_pictures h WHERE h.kind = 'card'
                              AND h.set_code = upper(printings.set_code)
                              AND h.number = printings.number) DESC,
                 preference DESC, released DESC, set_code, number";

pub struct DeckSummary {
    pub id: String,
    pub name: String,
}

/// A printing XMage has, by XMage's card list (the hosted picture index) and the set and
/// number the server looks a card up by. While the index isn't fetched yet, a printing with
/// a plain number (Scryfall's ★ and lettered variants are mostly not XMage's); the callers
/// keep XMage's sets with [`in_xmage_sets`].
const XMAGE_HAS: &str = "(NOT EXISTS (SELECT 1 FROM hosted_pictures WHERE kind = 'card')
         AND number NOT GLOB '*[^0-9]*'
     OR EXISTS (SELECT 1 FROM hosted_pictures h WHERE h.kind = 'card'
                AND h.set_code = upper(printings.set_code) AND h.number = printings.number))";

/// A card by its name or, for a two-faced, split or adventure card, its front name ("Bonecrusher
/// Giant" for "Bonecrusher Giant // Stomp"). The range keeps it on the name index; the test
/// inside picks the matches.
const NAME_OR_FRONT: &str = "name >= ?1 COLLATE NOCASE AND name < ?1 || ' //!' COLLATE NOCASE
     AND (name = ?1 COLLATE NOCASE OR name LIKE ?1 || ' // %')";

/// Whether a set is one of XMage's (any set, should the bundled list be empty).
fn in_xmage_sets(set: &str) -> bool {
    let sets = xmage_sets();
    sets.is_empty()
        || sets
            .iter()
            .any(|known| known.code.eq_ignore_ascii_case(set))
}

impl Store {
    /// A printing with the faces given, for tests elsewhere in the client.
    #[cfg(test)]
    pub fn insert_test_printing(
        &self,
        id: &str,
        name: &str,
        set: &str,
        number: &str,
        faces: &[Face],
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text, faces)
             VALUES (?, ?, ?, 'Fixture', ?, 0, '', ?)",
            params![
                id,
                name,
                set.to_ascii_lowercase(),
                number,
                serde_json::to_string(faces)?
            ],
        )?;
        Ok(())
    }

    /// Makes a fixture printing a token, for tests elsewhere in the client.
    #[cfg(test)]
    pub fn set_test_token(&self, id: &str) -> Result<()> {
        self.0
            .execute("UPDATE printings SET token = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// A printing's type line and full-art mark, for tests elsewhere in the client.
    #[cfg(test)]
    pub fn set_test_details(&self, id: &str, type_line: &str, full_art: bool) -> Result<()> {
        self.0.execute(
            "UPDATE printings SET type_line = ?2, full_art = ?3 WHERE id = ?1",
            params![id, type_line, full_art],
        )?;
        Ok(())
    }

    /// Open the desktop catalogue, upgrading earlier catalogues once, before the search
    /// index and the background image readers start. A fresh install can search the stock
    /// custom sets even before its first download.
    pub fn open_client(directory: &Path) -> Result<Self> {
        let mut store = Self::open(directory)?;
        const RELEASE: &str = crate::client::VERSION;
        const KEY: &str = "stock-card-release";
        if store.setting::<String>(KEY)?.as_deref() != Some(RELEASE) {
            let bytes = include_bytes!("../data/xmage-custom.json.gz");
            store.import_records(BufReader::new(MultiGzDecoder::new(&bytes[..])), true)?;
            let tx = store.0.transaction()?;
            {
                let mut read = tx.prepare("SELECT name, rules FROM card_rules")?;
                let mut write = tx.prepare("UPDATE card_rules SET rules = ?1 WHERE name = ?2")?;
                let mut rows = read.query([])?;
                while let Some(row) = rows.next()? {
                    let name: String = row.get(0)?;
                    let json: String = row.get(1)?;
                    let mut rules: CardRules = serde_json::from_str(&json)?;
                    if let Some(card) = crate::stock_cards::find(&name) {
                        rules.use_stock(card);
                        write.execute(params![serde_json::to_string(&rules)?, name])?;
                    }
                }
            }
            tx.commit()?;
            store.save_setting(KEY, &RELEASE)?;
        }
        Ok(store)
    }

    pub fn open(directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory).with_context(|| {
            format!("opening local catalogue directory {}", directory.display())
        })?;
        take_moved_catalogue(directory);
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
            CREATE TABLE IF NOT EXISTS stock_printings (
                id TEXT PRIMARY KEY REFERENCES printings(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS card_rules (
                name TEXT PRIMARY KEY COLLATE NOCASE,
                rules TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS server_profiles (
                server TEXT PRIMARY KEY COLLATE NOCASE,
                username TEXT NOT NULL,
                last_used INTEGER NOT NULL
            );
            -- Each set's symbol: Scryfall's address for it, and the SVG once fetched.
            CREATE TABLE IF NOT EXISTS set_icons (
                set_code TEXT PRIMARY KEY,
                uri TEXT NOT NULL,
                svg BLOB
            );
            -- The picture index hosted at mtg.eddinn.net: XMage's cards and tokens with the
            -- address of their pictures, refreshed with the catalogue.
            CREATE TABLE IF NOT EXISTS hosted_pictures (
                kind TEXT NOT NULL,
                set_code TEXT NOT NULL,
                number TEXT NOT NULL,
                name TEXT NOT NULL,
                picture TEXT NOT NULL,
                printing_id TEXT NOT NULL,
                face INTEGER NOT NULL,
                PRIMARY KEY (kind, set_code, number, name)
            );
            CREATE INDEX IF NOT EXISTS hosted_pictures_by_name ON hosted_pictures (kind, name);
            -- Every game you finished as a player, for your record by deck, format and
            -- opponent; kept on this device only.
            CREATE TABLE IF NOT EXISTS game_history (
                id INTEGER PRIMARY KEY,
                finished INTEGER NOT NULL,
                deck TEXT NOT NULL,
                format TEXT NOT NULL,
                opponents TEXT NOT NULL,
                won INTEGER NOT NULL,
                turns INTEGER NOT NULL,
                seconds INTEGER NOT NULL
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
                // Gatherer's ID for the printing, for pictures from Wizards' Gatherer.
                ("multiverse_id", "INTEGER"),
                // Whether the printing is full art, for the land dialog's full-art basics.
                ("full_art", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        attach_pictures(&connection, directory)?;
        let store = Self(connection, PartNames::default());
        // Decks kept by earlier versions become files before anything reads the deck settings.
        if let Err(error) = store.write_out_decks() {
            eprintln!("Writing out the saved decks: {error:#}");
        }
        Ok(store)
    }

    /// The file downloaded pictures are kept in.
    pub fn pictures_file(&self) -> Result<PathBuf> {
        let file: String = self.0.query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'pictures'",
            [],
            |row| row.get(0),
        )?;
        Ok(plain_path(PathBuf::from(file)))
    }

    /// The folder for decks, draft logs or replays: the one chosen, else the client's own
    /// beside the catalogue's home (`draft-logs` in an install from before the folders).
    pub fn folder(&self, place: crate::locations::Place) -> Result<PathBuf> {
        use crate::locations::Place;
        if place == Place::Pictures {
            let file = self.pictures_file()?;
            return Ok(file.parent().map_or(file.clone(), Path::to_path_buf));
        }
        if let Some(kept) = self.setting::<String>(place.setting())? {
            return Ok(crate::locations::resolve(&kept));
        }
        let directory = self.directory().context("the catalogue has no folder")?;
        let home = crate::locations::home().map_or(directory.clone(), Path::to_path_buf);
        Ok(match place {
            Place::Logs if directory.join(crate::draft_log::FOLDER).is_dir() => {
                directory.join(crate::draft_log::FOLDER)
            }
            _ => home.join(place.folder_name()),
        })
    }

    /// The catalogue's own file.
    pub fn catalogue_file(&self) -> Result<PathBuf> {
        let file: String = self.0.query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'main'",
            [],
            |row| row.get(0),
        )?;
        Ok(plain_path(PathBuf::from(file)))
    }

    /// Copies the catalogue into `folder` and points the pointer file at it, used from the next
    /// start, when the copy left behind is removed. Every folder is kept as a setting first, so
    /// those that followed the catalogue's folder stay where they are. Refused without a
    /// pointer file, as with `--data-dir`.
    pub fn move_catalogue(&self, folder: &Path) -> Result<PathBuf> {
        let current = self.catalogue_file()?;
        let target = folder.join("catalogue.sqlite3");
        ensure!(
            !same_path(&target, &current),
            "the catalogue is in that folder already"
        );
        ensure!(
            !target.exists(),
            "{} holds a catalogue already; choose another folder",
            target.display()
        );
        ensure!(
            !is_network_folder(folder),
            "choose a folder on this computer: the catalogue can't be kept on a network share"
        );
        ensure!(
            crate::locations::home()
                .and_then(crate::locations::pointer_in)
                .is_some(),
            "started with --data-dir, the catalogue stays in that folder"
        );
        self.copy_into(folder)?;
        crate::locations::point_to(folder)?;
        Ok(target)
    }

    /// Copies the catalogue into `folder` as `move_catalogue` does, without pointing to it.
    fn copy_into(&self, folder: &Path) -> Result<()> {
        let current = self.catalogue_file()?;
        let target = folder.join("catalogue.sqlite3");
        self.keep_folders()?;
        self.save_setting(CATALOGUE_LEFT_BEHIND, &current.to_string_lossy())?;
        self.save_setting(CATALOGUE_MOVE_PENDING, &true)?;
        fs::create_dir_all(folder)?;
        if let Err(error) = self
            .0
            .execute("VACUUM main INTO ?1", [target.to_string_lossy()])
        {
            let _ = fs::remove_file(&target);
            let _ = self.0.execute(
                "DELETE FROM settings WHERE key IN (?, ?)",
                [CATALOGUE_LEFT_BEHIND, CATALOGUE_MOVE_PENDING],
            );
            return Err(anyhow::Error::new(error)
                .context(format!("copying the catalogue to {}", folder.display())));
        }
        // The copy in use now notes nothing left behind: it is the one left.
        let _ = self.0.execute(
            "DELETE FROM settings WHERE key IN (?, ?)",
            [CATALOGUE_LEFT_BEHIND, CATALOGUE_MOVE_PENDING],
        );
        Ok(())
    }

    /// Keeps each folder in use as a setting, so those that follow the catalogue's folder stay
    /// where they are when it moves. A pictures' folder chosen for the next start stays chosen;
    /// one that isn't there (a drive unplugged) gives way to the folder whose pictures are in
    /// use, as they would be left behind otherwise.
    fn keep_folders(&self) -> Result<()> {
        use crate::locations::Place;
        let waiting = self.next_picture_folder().ok().flatten().is_some();
        for place in Place::ALL {
            if place == Place::Pictures && waiting {
                continue;
            }
            let now = self.folder(place)?;
            self.set_folder(place, &now)?;
        }
        Ok(())
    }

    /// Keeps a folder for decks, draft logs or replays (pictures move with `move_pictures`).
    pub fn set_folder(&self, place: crate::locations::Place, folder: &Path) -> Result<()> {
        self.save_setting(place.setting(), &crate::locations::to_kept(folder))
    }

    /// The folder chosen for downloaded pictures, when it differs from where they are now: they
    /// are kept there from the next start.
    pub fn next_picture_folder(&self) -> Result<Option<PathBuf>> {
        let now = self.pictures_file()?;
        // Compared as resolved paths, so a link or another spelling of the same folder counts
        // as the same; a chosen folder that isn't there now waits for nothing.
        Ok(self
            .setting::<String>(PICTURE_FOLDER)?
            .map(|kept| crate::locations::resolve(&kept))
            .filter(|folder| folder.is_dir())
            .filter(|folder| !same_path(&folder.join(PICTURES_FILE), &now))
            .map(plain_path))
    }

    /// Copies the downloaded pictures into `folder` and keeps them there from the next start;
    /// the copy in use now is removed then. Returns the new file.
    pub fn move_pictures(&self, folder: &Path) -> Result<PathBuf> {
        ensure!(
            self.next_picture_folder()?.is_none(),
            "restart the client first: the last move takes effect at the next start"
        );
        // SQLite's write-ahead log isn't safe on a network share.
        ensure!(
            !is_network_folder(folder),
            "choose a folder on this computer: pictures can't be kept on a network share"
        );
        let target = folder.join(PICTURES_FILE);
        let current = self.pictures_file()?;
        ensure!(
            target != current,
            "the pictures are kept in that folder already"
        );
        ensure!(
            !target.exists(),
            "{} holds pictures already; choose another folder, or remove that file first",
            target.display()
        );
        // A compact copy, made while the client goes on reading the one in use; a copy that
        // fails half way is removed.
        if let Err(error) = self
            .0
            .execute("VACUUM pictures INTO ?1", [target.to_string_lossy()])
        {
            let _ = fs::remove_file(&target);
            return Err(anyhow::Error::new(error)
                .context(format!("copying the pictures to {}", folder.display())));
        }
        let folder = fs::canonicalize(folder)
            .map(plain_path)
            .unwrap_or_else(|_| folder.to_owned());
        self.save_setting(PICTURE_FOLDER, &crate::locations::to_kept(&folder))?;
        self.save_setting(PICTURES_LEFT_BEHIND, &current.to_string_lossy())?;
        Ok(target)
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

    /// Bundled cards are searchable before the first download and can change between
    /// releases. Even a small user-supplied catalogue counts as a download.
    pub fn has_download(&self) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM printings WHERE id NOT IN (SELECT id FROM stock_printings))",
            [], |row| row.get(0))?)
    }

    pub fn count(&self) -> Result<usize> {
        let count: i64 = self
            .0
            .query_row("SELECT COUNT(*) FROM printings", [], |row| row.get(0))?;
        Ok(usize::try_from(count)?)
    }

    /// Printings whose search text holds every typed word, as the catalogue first searched;
    /// the catalogue now searches by card (`card_search`), and tests use this to find printings.
    #[cfg(test)]
    pub fn search(
        &self,
        query: &str,
        filter: &SearchFilter,
        page: usize,
    ) -> Result<(Vec<Printing>, bool)> {
        let mut sql = String::from(
            "SELECT id, name, set_code, set_name, number, token FROM printings WHERE 1 = 1",
        );
        let mut terms = Vec::new();
        for term in query.split_whitespace() {
            sql.push_str(" AND instr(search_text, ?) > 0");
            terms.push(term.to_lowercase());
        }
        let (conditions, values) = filter_conditions(filter, false);
        sql.push_str(&conditions);
        terms.extend(values);
        if let Some(set) = filter.one_set() {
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

    /// What the stock sorts read of one printing, tokens included: its faces, rarity and
    /// colours.
    pub fn printing_sort_source(&self, id: &str) -> Result<Option<(Vec<Face>, String, String)>> {
        let mut statement = self.0.prepare_cached(
            "SELECT faces, coalesce(rarity, ''), coalesce(colors, '') FROM printings WHERE id = ?",
        )?;
        let found: Option<(String, String, String)> = statement
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        found
            .map(|(faces, rarity, colours)| Ok((serde_json::from_str(&faces)?, rarity, colours)))
            .transpose()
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

    /// For local deck statistics only. The exact printing may not have
    /// downloaded yet. A different printing can still supply the rules text.
    pub fn deck_printing(&self, set: &str, number: &str, name: &str) -> (String, Vec<Face>) {
        if let Ok(Some(card)) = self.card_by_printing(set, number) {
            return card;
        }
        if !name.starts_with('[')
            && let Ok(Some((printing, faces))) = self.preferred_printing(name)
        {
            return (printing.name, faces);
        }
        let basic = name.strip_prefix("Snow-Covered ").unwrap_or(name);
        let faces = if crate::lands::BASICS
            .iter()
            .any(|b| basic.eq_ignore_ascii_case(b))
            || name.eq_ignore_ascii_case("Wastes")
        {
            vec![Face {
                name: name.into(),
                type_line: if basic == name {
                    "Basic Land"
                } else {
                    "Basic Snow Land"
                }
                .into(),
                ..Default::default()
            }]
        } else {
            Vec::new()
        };
        (name.to_owned(), faces)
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

    /// The printing a deck gets for a card named without one: one XMage has (by its card list,
    /// the hosted picture index), so the server finds it; then, like XMage, the newest core set
    /// or expansion, then other paper sets, then anything.
    pub fn preferred_printing(&self, name: &str) -> Result<Option<(Printing, Vec<Face>)>> {
        self.printing_where(
            &format!("name = ?1 COLLATE NOCASE AND token = 0 {PREFERRED_ORDER}"),
            params![name],
        )
    }

    /// The preferred printing (see [`Self::preferred_printing`]) of the card with this name or,
    /// as stock's `CardRepository.findCards` finds a card, with it as a part of its name: a
    /// split card's half, an adventure or omen spell, a flip card's flipped side or a
    /// double-faced card's back ("Ice", "Stomp" and "Valakut Stoneforge" find their cards).
    pub fn preferred_printing_by_any_name(
        &self,
        name: &str,
    ) -> Result<Option<(Printing, Vec<Face>)>> {
        if let Some(card) = self.preferred_printing(name)? {
            return Ok(Some(card));
        }
        if let Some(card) = self.printing_where(
            &format!("{NAME_OR_FRONT} AND token = 0 {PREFERRED_ORDER}"),
            params![name],
        )? {
            return Ok(Some(card));
        }
        let key = name.to_lowercase();
        let now = std::time::Instant::now();
        if let Some((_, card)) = (self.1)
            .0
            .borrow()
            .get(&key)
            .filter(|(when, _)| now.duration_since(*when) < PART_NAMES_FOR)
        {
            return Ok(card.clone());
        }
        // A later part: after the first " // ", at the end or before another one.
        let escaped = name
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let card = self.printing_where(
            &format!(
                "(name LIKE '% // ' || ?1 ESCAPE '\\'
                  OR name LIKE '% // ' || ?1 || ' // %' ESCAPE '\\')
                 AND token = 0 {PREFERRED_ORDER}"
            ),
            params![escaped],
        )?;
        let mut kept = (self.1).0.borrow_mut();
        kept.retain(|_, (when, _)| now.duration_since(*when) < PART_NAMES_FOR);
        kept.insert(key, (now, card.clone()));
        Ok(card)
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
    /// With sets (lower-case codes), only cards printed in them, each by a printing from
    /// them, as stock's generator takes cards from the format, block or set chosen.
    pub fn generator_pool(
        &self,
        legality: Option<&str>,
        sets: &[String],
    ) -> Result<Vec<crate::deck_generator::PoolCard>> {
        // Like the stock generator, which draws from XMage's own card list: only printings
        // XMage has (the hosted picture index) once that index is here.
        let unchecked = self.hosted_picture_count()? == 0;
        let in_sets = if sets.is_empty() {
            String::new()
        } else {
            // Numbered after the legality (?1) and the picture check (?2).
            let numbers: Vec<String> = (3..3 + sets.len()).map(|n| format!("?{n}")).collect();
            format!(" AND set_code IN ({})", numbers.join(", "))
        };
        let mut statement = self.0.prepare(&format!(
            "SELECT p.name, p.set_code, p.number, p.type_line, p.mana_value,
                    coalesce(json_extract(p.faces, '$[0].mana_cost'), ''),
                    coalesce(json_extract(r.rules, '$.identity'), '')
             FROM (SELECT name, set_code, number, type_line, mana_value, faces,
                          ROW_NUMBER() OVER (
                              PARTITION BY name
                              ORDER BY preference DESC, released DESC, set_code, number
                          ) AS rank
                   FROM printings
                   WHERE token = 0{in_sets}
                     AND (?2 OR EXISTS (SELECT 1 FROM hosted_pictures h WHERE h.kind = 'card'
                                        AND h.set_code = upper(printings.set_code)
                                        AND h.number = printings.number))) AS p
             JOIN card_rules AS r ON r.name = p.name
             WHERE p.rank = 1
               AND (?1 IS NULL
                    OR json_extract(r.rules, '$.legal.' || ?1) IN ('legal', 'restricted'))"
        ))?;
        let mut parameters: Vec<&dyn rusqlite::ToSql> = vec![&legality, &unchecked];
        parameters.extend(sets.iter().map(|set| set as &dyn rusqlite::ToSql));
        let cards = statement
            .query_map(params_from_iter(parameters), |row| {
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
        Ok(self.has_download()?
            && self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM card_rules) AND NOT EXISTS(
                SELECT 1 FROM settings WHERE key='legacy-catalogue-without-rules')",
                [],
                |row| row.get(0),
            )?)
    }

    /// Sets with all five basic lands, newest first, for adding lands to a deck: the code in
    /// upper case, the name, and whether the set has snow-covered basics. A set of only
    /// snow-covered basics counts when `snow` is on, as stock's land dialog takes them in
    /// free building; with it off, sets with snow basics are left out, as stock leaves them
    /// out of limited building.
    pub fn basic_land_sets(&self, snow: bool) -> Result<Vec<(String, String, bool)>> {
        let mut statement = self.0.prepare(
            "SELECT upper(set_code), MAX(set_name),
                    COUNT(DISTINCT CASE WHEN name LIKE 'Snow-Covered %' THEN name END) > 0
             FROM printings
             WHERE token = 0 AND name IN ('Plains', 'Island', 'Swamp', 'Mountain', 'Forest',
                 'Snow-Covered Plains', 'Snow-Covered Island', 'Snow-Covered Swamp',
                 'Snow-Covered Mountain', 'Snow-Covered Forest')
               AND type_line LIKE 'Basic %'
             GROUP BY set_code
             HAVING COUNT(DISTINCT CASE WHEN name NOT LIKE 'Snow-Covered %' THEN name END) = 5
                 OR (?1 AND COUNT(DISTINCT CASE WHEN name LIKE 'Snow-Covered %' THEN name END) = 5)
             ORDER BY MAX(released) DESC, MAX(set_name)",
        )?;
        let sets: Vec<(String, String, bool)> = statement
            .query_map([snow], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(sets
            .into_iter()
            .filter(|(_, _, has_snow)| snow || !has_snow)
            .collect())
    }

    /// Whether any printing is marked full art. A catalogue made before the mark was kept
    /// has none until its next refresh.
    pub fn has_full_art_marks(&self) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM printings WHERE full_art = 1)",
            [],
            |row| row.get(0),
        )?)
    }

    /// A basic land's printings for the land dialog, each with whether it is full art: those
    /// of one set (with its snow-covered ones too when `snow` is on), or with no set, those of
    /// every set without snow basics, as stock's "<Random lands>". Only printings XMage has,
    /// as stock picks from XMage's own cards, so the server finds each one.
    pub fn basic_printings(
        &self,
        name: &str,
        set: Option<&str>,
        snow: bool,
    ) -> Result<Vec<(Printing, bool)>> {
        let snowy = format!("Snow-Covered {name}");
        let mut statement = self.0.prepare_cached(&format!(
            "SELECT id, name, set_code, set_name, number, token, full_art FROM printings
             WHERE token = 0 AND type_line LIKE 'Basic %'
               AND (name = ?1 OR (?3 AND name = ?2))
               AND (?4 IS NULL AND set_code NOT IN (
                        SELECT set_code FROM printings
                        WHERE token = 0 AND name LIKE 'Snow-Covered %' AND type_line LIKE 'Basic %')
                    OR set_code = lower(?4))
               AND {XMAGE_HAS}
             ORDER BY set_code, CAST(number AS INTEGER), number"
        ))?;
        let printings = statement
            .query_map(params![name, snowy, snow, set], |row| {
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
            })?
            .filter(|row| {
                row.as_ref()
                    .map_or(true, |(printing, _): &(Printing, bool)| {
                        in_xmage_sets(&printing.set_code)
                    })
            })
            .collect::<rusqlite::Result<_>>()?;
        Ok(printings)
    }

    /// Every printing the filter lets through, each judged by itself (a set's Bird tokens can
    /// differ in type), cards before tokens, in collector-number order.
    pub fn printings_matching(&self, filter: &SearchFilter) -> Result<Vec<Printing>> {
        let (conditions, terms) = filter_conditions(filter, true);
        let mut statement = self.0.prepare(&format!(
            "SELECT id, name, set_code, set_name, number, token FROM printings
             WHERE 1 = 1{conditions}
             ORDER BY token, CAST(number AS INTEGER), number"
        ))?;
        let rows = statement.query_map(params_from_iter(terms.iter()), |row| {
            Ok(Printing {
                id: row.get(0)?,
                name: row.get(1)?,
                set_code: row.get(2)?,
                set_name: row.get(3)?,
                number: row.get(4)?,
                token: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

    /// The saved decks: every `.dck` file in the decks folder and the folders inside it, by
    /// name (the file's `NAME:` line, else its file name). A deck's id is its path inside the
    /// folder, as `Elves.dck` or `2023/Tron.dck`.
    pub fn decks(&self) -> Result<Vec<DeckSummary>> {
        self.write_out_decks()?;
        let folder = self.folder(crate::locations::Place::Decks)?;
        let mut decks = Vec::new();
        collect_decks(&folder, &folder, &mut decks);
        decks.sort_by(|a: &DeckSummary, b: &DeckSummary| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(decks)
    }

    /// The deck open last, while its file is there.
    pub fn active_deck(&self) -> Result<Option<(Deck, i64)>> {
        self.write_out_decks()?;
        let Some(id) = self.setting::<String>(ACTIVE_DECK)? else {
            return Ok(None);
        };
        // A file that's gone or can't be read leaves no deck open, rather than an editor that
        // never opens.
        match self.deck_path(&id) {
            Ok(path) if path.is_file() => Ok(self.load_deck(&id).ok()),
            _ => Ok(None),
        }
    }

    /// A saved deck by its id, with its revision, so a save notices a change made elsewhere
    /// meanwhile (another window, the stock client, an editor).
    pub fn load_deck(&self, id: &str) -> Result<(Deck, i64)> {
        let path = self.deck_path(id)?;
        // One read for the deck and its revision, so a change between them can't slip by.
        let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut deck = Deck::parse_saved(&String::from_utf8_lossy(&bytes), &stem)
            .with_context(|| format!("reading {}", path.display()))?;
        deck.id = id.to_owned();
        Ok((deck, digest(&bytes)))
    }

    pub fn open_deck(&self, id: &str) -> Result<(Deck, i64)> {
        let deck = self.load_deck(id)?;
        self.save_setting(ACTIVE_DECK, &id)?;
        Ok(deck)
    }

    /// Saves a deck as its `.dck` file in the decks folder: a deck read from a file goes back to
    /// it, a new one gets a file named after it. Refused when the file changed since `revision`
    /// was read. Returns the deck's id (its file) and new revision.
    pub fn save_deck(&self, deck: &Deck, revision: Option<i64>) -> Result<(String, i64)> {
        let name = deck.name.trim();
        ensure!(!name.is_empty(), "give the deck a name before saving");
        self.write_out_decks()?;
        let folder = self.folder(crate::locations::Place::Decks)?;
        fs::create_dir_all(&folder)
            .with_context(|| format!("making the decks folder {}", folder.display()))?;
        let new = !is_deck_file(&deck.id);
        let id = if new {
            unused_deck_file(&folder, name)
        } else {
            deck.id.clone()
        };
        let path = self.deck_path(&id)?;
        if let (Some(previous), true) = (revision, path.exists()) {
            ensure!(
                deck_revision(&path)? == previous,
                "{} changed since it was opened (another window, the stock client or an \
                 editor). Open it again before saving",
                path.display()
            );
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // A new deck's file never replaces one made meanwhile.
        crate::deck::write_text(&path, &deck.dck_text(), !new)?;
        self.save_setting(ACTIVE_DECK, &id)?;
        Ok((id.clone(), deck_revision(&path)?))
    }

    /// Deletes a saved deck: its file in the decks folder and what is kept by its id (its format
    /// and cover card, the deck to play, the last table's deck and the deck open last when it
    /// was this one). A file already gone counts as deleted, as by another program meanwhile.
    /// The settings change in one transaction that commits only once the file is removed, so a
    /// file that can't be removed keeps them all.
    pub fn delete_deck(&self, id: &str) -> Result<()> {
        let path = self.deck_path(id)?;
        let folder = self.folder(crate::locations::Place::Decks)?;
        self.immediate(|| {
            self.forget_deck_settings(id)?;
            // The deck list leaves out links, so a link (to a folder or a file) on the way to
            // this file is not a deck of the list, and removing through it could reach outside.
            // Checked once the transaction holds the lock, right before the file goes.
            let mut place = folder.clone();
            for part in Path::new(id).components() {
                place.push(part);
                match fs::symlink_metadata(&place) {
                    Ok(metadata) => ensure!(
                        !metadata.file_type().is_symlink(),
                        "{id} is not a deck file in the decks folder"
                    ),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                    Err(error) => {
                        return Err(error).with_context(|| format!("reading {}", place.display()));
                    }
                }
            }
            match remove_deck_file(&folder, Path::new(id)) {
                Ok(()) => Ok(()),
                // Gone already, as by another program meanwhile, when the file itself isn't
                // there (not only a call that couldn't find it).
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && self.deck_file_gone(id) =>
                {
                    Ok(())
                }
                Err(error) => Err(error).with_context(|| format!("deleting {}", path.display())),
            }
        })
    }

    /// Whether a deck's file is gone from the decks folder (not only left out of the list, as a
    /// link is).
    pub fn deck_file_gone(&self, id: &str) -> bool {
        self.deck_path(id).is_ok_and(|path| {
            matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        })
    }

    /// Runs `work` in a transaction that takes the write lock at once, so one connection at a
    /// time does it; rolled back when `work` or the commit fails, never left open.
    fn immediate<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.0.execute_batch("BEGIN IMMEDIATE")?;
        let done = work().and_then(|value| {
            self.0.execute_batch("COMMIT")?;
            Ok(value)
        });
        if done.is_err() && !self.0.is_autocommit() {
            let _ = self.0.execute_batch("ROLLBACK");
        }
        done
    }

    fn forget_deck_settings(&self, id: &str) -> Result<()> {
        for key in DECK_KEYED_SETTINGS {
            if let Some(mut map) =
                self.setting::<serde_json::Map<String, serde_json::Value>>(key)?
                && map.remove(id).is_some()
            {
                self.save_setting(key, &map)?;
            }
        }
        for key in [PLAY_DECK_SETTING, TABLE_DECK_SETTING] {
            if self.setting::<Option<String>>(key)?.flatten().as_deref() == Some(id) {
                self.save_setting(key, &None::<String>)?;
            }
        }
        // No longer the deck open last, which a deck of the same file saved later would be.
        if self.setting::<String>(ACTIVE_DECK)?.as_deref() == Some(id) {
            self.0
                .execute("DELETE FROM settings WHERE key = ?", [ACTIVE_DECK])?;
        }
        Ok(())
    }

    /// A deck file's place, refused when the id would lead out of the decks folder.
    fn deck_path(&self, id: &str) -> Result<PathBuf> {
        let relative = Path::new(id);
        ensure!(
            is_deck_file(id)
                && relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "{id} is not a deck file in the decks folder"
        );
        Ok(self.folder(crate::locations::Place::Decks)?.join(relative))
    }

    /// Moves settings kept by deck id (each deck's format and cover card, the deck to play)
    /// from one id to another, as when a new deck first gets its file.
    pub fn rename_deck_settings(&self, from: &str, to: &str) -> Result<()> {
        self.carry_deck_settings(from, to, true)
    }

    /// Gives a deck saved as another file the first one's format and cover card, keeping
    /// the first's and anything the other file had of its own.
    pub fn copy_deck_settings(&self, from: &str, to: &str) -> Result<()> {
        self.carry_deck_settings(from, to, false)
    }

    fn carry_deck_settings(&self, from: &str, to: &str, moving: bool) -> Result<()> {
        if from == to {
            return Ok(());
        }
        for key in DECK_KEYED_SETTINGS {
            let Some(mut map) = self.setting::<serde_json::Map<String, serde_json::Value>>(key)?
            else {
                continue;
            };
            let value = if moving {
                map.remove(from)
            } else {
                map.get(from).cloned()
            };
            if let Some(value) = value {
                if !map.contains_key(to) {
                    map.insert(to.to_owned(), value);
                }
                self.save_setting(key, &map)?;
            }
        }
        // The lobby keeps the deck to play as none ("the deck open in the editor") or an id.
        let play_deck = self.setting::<Option<String>>(PLAY_DECK_SETTING)?.flatten();
        if moving && play_deck.as_deref() == Some(from) {
            self.save_setting(PLAY_DECK_SETTING, &to)?;
        }
        Ok(())
    }

    /// Writes the decks kept in the catalogue by earlier versions out as `.dck` files, once,
    /// and moves the settings kept by their ids to the files. The catalogue keeps its copies.
    fn write_out_decks(&self) -> Result<()> {
        if self.setting::<bool>(DECKS_WRITTEN_OUT)?.unwrap_or(false) {
            return Ok(());
        }
        // One connection at a time writes them, the others then finding it done.
        self.immediate(|| {
            if self.setting::<bool>(DECKS_WRITTEN_OUT)?.unwrap_or(false) {
                return Ok(());
            }
            self.write_out_deck_rows()
        })
    }

    fn write_out_deck_rows(&self) -> Result<()> {
        let folder = self.folder(crate::locations::Place::Decks)?;
        let saved: Vec<(String, String)> = self
            .0
            .prepare("SELECT id, contents FROM decks ORDER BY name COLLATE NOCASE")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if !saved.is_empty() {
            fs::create_dir_all(&folder)
                .with_context(|| format!("making the decks folder {}", folder.display()))?;
        }
        let active: Option<String> = self
            .0
            .query_row(
                "SELECT deck_id FROM active_deck WHERE slot = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        for (old_id, contents) in saved {
            let deck = match serde_json::from_str::<Deck>(&contents) {
                Ok(deck) => deck,
                Err(error) => {
                    eprintln!("A saved deck couldn't be read and stays in the catalogue: {error}");
                    continue;
                }
            };
            let text = deck.dck_text();
            // A file holding the same deck already (an earlier, interrupted run) is reused.
            let id = same_deck_file(&folder, &deck.name, &text)
                .unwrap_or_else(|| unused_deck_file(&folder, &deck.name));
            let path = folder.join(&id);
            if !path.exists()
                && let Err(error) = crate::deck::write_text(&path, &text, false)
            {
                eprintln!(
                    "The deck {} couldn't be written to {}: {error:#}",
                    deck.name,
                    path.display()
                );
                continue;
            }
            self.rename_deck_settings(&old_id, &id)?;
            if active.as_deref() == Some(old_id.as_str()) {
                self.save_setting(ACTIVE_DECK, &id)?;
            }
        }
        // Done, even with a deck that couldn't be written: the catalogue keeps its copy.
        self.save_setting(DECKS_WRITTEN_OUT, &true)?;
        Ok(())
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

    /// Whether a printing's face has a picture of its own: a link to it, or one kept or saved.
    pub fn has_face_picture(&self, printing: &str, face: usize) -> Result<bool> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM image_links WHERE printing_id = ?1 AND face = ?2)
                 OR EXISTS (SELECT 1 FROM artwork WHERE printing_id = ?1 AND face = ?2)
                 OR EXISTS (SELECT 1 FROM image_cache WHERE printing_id = ?1 AND face = ?2)",
            )?
            .query_row(params![printing, i64::try_from(face)?], |row| row.get(0))?)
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
        if let Some((scryfall_set, scryfall_number, face)) =
            picture_link(set, number, name, token, variant)
            && let Some(art) = self.art_at(scryfall_set, scryfall_number, face)?
        {
            return Ok(Some(art));
        }
        if let Some(art) = self.hosted_art(set, number, name, token, variant)? {
            return Ok(Some(art));
        }
        match grabbag_link(set, name, variant) {
            Some(address) => self.art_by_address(address, set, number, name).map(Some),
            None => Ok(None),
        }
    }

    /// The hosted picture index's entry for the card, when a refresh has fetched the index.
    fn hosted_art(
        &self,
        set: &str,
        number: &str,
        name: &str,
        token: bool,
        variant: usize,
    ) -> Result<Option<CardArt>> {
        let (kinds, number) = if token {
            ("'token', 'emblem', 'plane', 'dungeon'", variant.to_string())
        } else {
            ("'card'", number.to_owned())
        };
        let names: Vec<String> = std::iter::once(name)
            .chain(token.then(|| name.strip_suffix(" Token")).flatten())
            .map(plain_name)
            .collect();
        for wanted in names {
            let found: Option<(String, String, i64)> = self
                .0
                .prepare_cached(&format!(
                    "SELECT picture, printing_id, face FROM hosted_pictures
                     WHERE kind IN ({kinds}) AND set_code = ?1 AND number = ?2 AND name = ?3"
                ))?
                .query_row(params![set.to_ascii_uppercase(), number, wanted], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .optional()?;
            let Some((picture, printing, face)) = found else {
                continue;
            };
            let known: bool = self
                .0
                .prepare_cached("SELECT EXISTS (SELECT 1 FROM printings WHERE id = ?)")?
                .query_row([&printing], |row| row.get(0))?;
            return if known {
                self.art_of(printing, usize::try_from(face).unwrap_or(0))
                    .map(Some)
            } else {
                self.art_by_address(&picture, set, &number, name).map(Some)
            };
        }
        Ok(None)
    }

    /// A picture known only by its address, with its cached bytes.
    fn art_by_address(
        &self,
        address: &str,
        set: &str,
        number: &str,
        name: &str,
    ) -> Result<CardArt> {
        let bytes = self
            .0
            .prepare_cached("SELECT bytes FROM picture_cache WHERE address = ?")?
            .query_row([address], |row| row.get(0))
            .optional()?;
        Ok(CardArt {
            printing: None,
            face: 0,
            bytes,
            link: Some(address.to_owned()),
            facts: PictureFacts {
                id: String::new(),
                set: set.to_ascii_lowercase(),
                number: number.to_owned(),
                name: name.to_owned(),
                multiverse_id: None,
                token: false,
            },
            localized: None,
        })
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
            let art = self.art_of(printing, face)?;
            // Custom printings now have catalogue ids. Retain the stock GrabBag cache
            // (keyed by URL), with manually saved art still taking priority.
            if matches!(art.facts.set.as_str(), "sws" | "atc" | "calc")
                && art.bytes.is_none()
                && art.link.is_none()
            {
                let variant = number
                    .as_bytes()
                    .last()
                    .filter(|c| (b'a'..=b'd').contains(*c))
                    .map_or(variant, |c| usize::from(*c - b'a') + 1);
                if let Some(address) = grabbag_link(set, name, variant) {
                    return self.art_by_address(address, set, number, name).map(Some);
                }
                continue;
            }
            return Ok(Some(art));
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
        let facts = self
            .0
            .prepare_cached(
                "SELECT set_code, number, name, multiverse_id, token FROM printings WHERE id = ?",
            )?
            .query_row([&printing], |row| {
                Ok(PictureFacts {
                    id: printing.clone(),
                    set: row.get(0)?,
                    number: row.get(1)?,
                    name: row.get(2)?,
                    multiverse_id: row.get(3)?,
                    token: row.get(4)?,
                })
            })?;
        Ok(CardArt {
            printing: Some(printing),
            face,
            bytes,
            link,
            facts,
            localized: None,
        })
    }

    /// The deck's printings XMage's card list (the hosted picture index) doesn't have, each with
    /// a printing of the same card XMage has, if any. The server finds a deck's cards by set
    /// and collector number only and refuses a deck with any it can't find ("Card not found").
    /// None while the index isn't here.
    pub fn xmage_missing(&self, deck: &Deck) -> Result<Option<Vec<MissingPrinting>>> {
        if self.hosted_picture_count()? == 0 {
            return Ok(None);
        }
        let mut missing = Vec::new();
        for zone in [Zone::Main, Zone::Sideboard] {
            for entry in &deck.section(zone).entries {
                let known: bool = self
                    .0
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM hosted_pictures
                         WHERE kind = 'card' AND set_code = ?1 AND number = ?2)",
                    )?
                    .query_row(
                        params![entry.set_code.to_ascii_uppercase(), entry.number],
                        |row| row.get(0),
                    )?;
                if !known {
                    missing.push(MissingPrinting {
                        zone,
                        name: entry.name.clone(),
                        set: entry.set_code.clone(),
                        number: entry.number.clone(),
                        replacement: self.xmage_printing(&entry.name)?,
                    });
                }
            }
        }
        Ok(Some(missing))
    }

    /// A printing of the card XMage has, by set and collector number: from a core set or an
    /// expansion before other kinds, the newest first. None when XMage hasn't the card.
    pub fn xmage_printing(&self, name: &str) -> Result<Option<(String, String)>> {
        let front = name.split(" // ").next().unwrap_or(name);
        let sets: HashMap<&str, &XmageSet> = xmage_sets()
            .iter()
            .map(|set| (set.code.as_str(), set))
            .collect();
        let mut best: Option<((bool, String), (String, String))> = None;
        for wanted in [plain_name(name), plain_name(front)] {
            let mut statement = self.0.prepare_cached(
                "SELECT set_code, number FROM hosted_pictures WHERE kind = 'card' AND name = ?",
            )?;
            let rows = statement.query_map([&wanted], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (set, number) = row?;
                let rank = sets
                    .get(set.as_str())
                    .map_or((false, String::new()), |known| {
                        (
                            matches!(known.kind.as_str(), "CORE" | "EXPANSION"),
                            known.released.clone(),
                        )
                    });
                if best.as_ref().is_none_or(|(kept, _)| rank > *kept) {
                    best = Some((rank, (set, number)));
                }
            }
            if best.is_some() {
                break;
            }
        }
        Ok(best.map(|(_, printing)| printing))
    }

    /// Keeps a finished game for your record.
    pub fn record_game(&self, record: &GameRecord) -> Result<()> {
        self.0.execute(
            "INSERT INTO game_history (finished, deck, format, opponents, won, turns, seconds)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                record.finished,
                record.deck,
                record.format,
                record.opponents,
                record.won,
                record.turns,
                record.seconds
            ],
        )?;
        Ok(())
    }

    /// Your record grouped by deck, format or opponents, the most played first.
    pub fn game_tallies(&self, by: RecordBy) -> Result<Vec<(String, Tally)>> {
        let column = match by {
            RecordBy::Deck => "deck",
            RecordBy::Format => "format",
            RecordBy::Opponents => "opponents",
        };
        let mut statement = self.0.prepare(&format!(
            "SELECT {column}, count(*), sum(won) FROM game_history
             GROUP BY {column} ORDER BY count(*) DESC, {column}"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Tally {
                    games: row.get(1)?,
                    wins: row.get(2)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many pictures the hosted index lists here; none before a refresh fetched it.
    pub fn hosted_picture_count(&self) -> Result<usize> {
        let count: i64 = self
            .0
            .prepare_cached("SELECT count(*) FROM hosted_pictures")?
            .query_row([], |row| row.get(0))?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Keeps a downloaded picture: under its printing face, or its address for a picture known
    /// only by that.
    pub fn cache_art(&self, art: &CardArt, bytes: &[u8]) -> Result<()> {
        match (&art.printing, &art.link) {
            (Some(printing), _) => {
                self.0.execute(
                    "INSERT INTO image_cache (printing_id, face, bytes, used)
                     VALUES (?, ?, ?, CAST(strftime('%s', 'now') AS INTEGER))
                     ON CONFLICT (printing_id, face)
                     DO UPDATE SET bytes = excluded.bytes, used = excluded.used",
                    params![printing, i64::try_from(art.face)?, bytes],
                )?;
            }
            (None, Some(address)) => {
                self.0.execute(
                    "INSERT INTO picture_cache (address, bytes, used) VALUES (?, ?, CAST(strftime('%s', 'now') AS INTEGER))
                     ON CONFLICT (address) DO UPDATE SET bytes = excluded.bytes, used = excluded.used",
                    params![address, bytes],
                )?;
            }
            (None, None) => {}
        }
        Ok(())
    }

    /// Prepares a picture for the player's language: its kept picture in that language, or a
    /// mark that it should be fetched in it first (`localized`). Nothing changes for English,
    /// for a source other than Scryfall's, for tokens (the stock client fetches them in English
    /// only), for a picture saved by hand, or when Scryfall has none in that language.
    pub fn localize(
        &self,
        art: &mut CardArt,
        source: &PictureSource,
        language: &str,
    ) -> Result<()> {
        let Some(printing) = &art.printing else {
            return Ok(());
        };
        if language == "en" || art.facts.token || !source.is_scryfall() || !source.provides(art) {
            return Ok(());
        }
        let face = i64::try_from(art.face)?;
        let saved: bool = self
            .0
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM artwork WHERE printing_id = ? AND face = ?)",
            )?
            .query_row(params![printing, face], |row| row.get(0))?;
        if saved {
            return Ok(());
        }
        let kept: Option<Option<Vec<u8>>> = self
            .0
            .prepare_cached(
                "SELECT bytes FROM localized_pictures
                 WHERE printing_id = ? AND face = ? AND lang = ?",
            )?
            .query_row(params![printing, face, language], |row| row.get(0))
            .optional()?;
        match kept {
            Some(Some(bytes)) => art.bytes = Some(bytes),
            Some(None) => {}
            None => art.localized = Some(language.to_owned()),
        }
        Ok(())
    }

    /// Whether a picture was saved by hand for the art's printing face.
    pub fn saved_by_hand(&self, art: &CardArt) -> Result<bool> {
        let Some(printing) = &art.printing else {
            return Ok(false);
        };
        Ok(self
            .0
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM artwork WHERE printing_id = ? AND face = ?)",
            )?
            .query_row(params![printing, i64::try_from(art.face)?], |row| {
                row.get(0)
            })?)
    }

    /// Whether the art's printing face has a picture kept in `language`.
    pub fn has_localized(&self, art: &CardArt, language: &str) -> Result<bool> {
        let Some(printing) = &art.printing else {
            return Ok(false);
        };
        Ok(self
            .0
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM localized_pictures
                 WHERE printing_id = ? AND face = ? AND lang = ? AND bytes IS NOT NULL)",
            )?
            .query_row(
                params![printing, i64::try_from(art.face)?, language],
                |row| row.get(0),
            )?)
    }

    /// The picture kept for the art's printing face, saved by hand or cached, in English.
    pub fn kept_picture(&self, art: &CardArt) -> Result<Option<Vec<u8>>> {
        let Some(printing) = &art.printing else {
            return Ok(None);
        };
        Ok(self
            .0
            .prepare_cached(
                "SELECT bytes FROM (
                     SELECT bytes, 0 AS preference FROM artwork WHERE printing_id = ?1 AND face = ?2
                     UNION ALL
                     SELECT bytes, 1 FROM image_cache WHERE printing_id = ?1 AND face = ?2
                 ) ORDER BY preference LIMIT 1",
            )?
            .query_row(params![printing, i64::try_from(art.face)?], |row| {
                row.get(0)
            })
            .optional()?)
    }

    /// Keeps a picture fetched in the art's language, or that Scryfall has none in it.
    pub fn cache_localized(&self, art: &CardArt, bytes: Option<&[u8]>) -> Result<()> {
        let (Some(printing), Some(language)) = (&art.printing, &art.localized) else {
            return Ok(());
        };
        self.0.execute(
            "INSERT INTO localized_pictures (printing_id, face, lang, bytes, used)
             VALUES (?, ?, ?, ?, CAST(strftime('%s', 'now') AS INTEGER))
             ON CONFLICT (printing_id, face, lang)
             DO UPDATE SET bytes = excluded.bytes, used = excluded.used",
            params![printing, i64::try_from(art.face)?, language, bytes],
        )?;
        Ok(())
    }

    /// Notes that the art's downloaded picture was shown now, in English and in `language`.
    pub fn touch_picture(&self, art: &CardArt, language: &str) -> Result<()> {
        match (&art.printing, &art.link) {
            (Some(printing), _) => {
                let face = i64::try_from(art.face)?;
                self.0
                    .prepare_cached(
                        "UPDATE image_cache SET used = CAST(strftime('%s', 'now') AS INTEGER)
                         WHERE printing_id = ? AND face = ?",
                    )?
                    .execute(params![printing, face])?;
                self.0
                    .prepare_cached(
                        "UPDATE localized_pictures SET used = CAST(strftime('%s', 'now') AS INTEGER)
                         WHERE printing_id = ? AND face = ? AND lang = ?",
                    )?
                    .execute(params![printing, face, language])?;
            }
            (None, Some(address)) => {
                self.0
                    .prepare_cached("UPDATE picture_cache SET used = CAST(strftime('%s', 'now') AS INTEGER) WHERE address = ?")?
                    .execute([address])?;
            }
            (None, None) => {}
        }
        Ok(())
    }

    /// How many bytes the downloaded pictures take; pictures saved by hand don't count.
    pub fn picture_cache_bytes(&self) -> Result<u64> {
        let total: i64 = self.0.query_row(
            "SELECT (SELECT COALESCE(SUM(length(bytes)), 0) FROM image_cache)
                  + (SELECT COALESCE(SUM(length(bytes)), 0) FROM picture_cache)
                  + (SELECT COALESCE(SUM(length(bytes)), 0) FROM localized_pictures)",
            [],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(total).unwrap_or(0))
    }

    /// Removes the downloaded pictures shown longest ago until they take no more than nine
    /// tenths of `limit` bytes, once they take more than `limit`. Pictures saved by hand stay.
    /// Returns the bytes removed.
    pub fn trim_picture_cache(&mut self, limit: u64) -> Result<u64> {
        let total = self.picture_cache_bytes()?;
        if limit == 0 || total <= limit {
            return Ok(0);
        }
        let goal = total - limit / 10 * 9;
        let transaction = self.0.transaction()?;
        let mut removed = 0_u64;
        {
            let mut oldest = transaction.prepare(
                "SELECT 'card', printing_id, face, '', length(bytes), used FROM image_cache
                 UNION ALL
                 SELECT 'address', address, 0, '', length(bytes), used FROM picture_cache
                 UNION ALL
                 SELECT 'language', printing_id, face, lang, length(bytes), used
                   FROM localized_pictures WHERE bytes IS NOT NULL
                 ORDER BY used",
            )?;
            let mut rows = oldest.query([])?;
            let mut card = transaction
                .prepare("DELETE FROM image_cache WHERE printing_id = ? AND face = ?")?;
            let mut address = transaction.prepare("DELETE FROM picture_cache WHERE address = ?")?;
            let mut language = transaction.prepare(
                "DELETE FROM localized_pictures WHERE printing_id = ? AND face = ? AND lang = ?",
            )?;
            while removed < goal {
                let Some(row) = rows.next()? else { break };
                let kind: String = row.get(0)?;
                let key: String = row.get(1)?;
                let face: i64 = row.get(2)?;
                let lang: String = row.get(3)?;
                let size: i64 = row.get(4)?;
                match kind.as_str() {
                    "card" => card.execute(params![key, face])?,
                    "address" => address.execute([&key])?,
                    _ => language.execute(params![key, face, lang])?,
                };
                removed += u64::try_from(size).unwrap_or(0);
            }
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Removes every downloaded picture, keeping those saved by hand, and gives the space back
    /// to the disk where it can. Returns the bytes removed and whether the file shrank.
    pub fn clear_picture_cache(&self) -> Result<(u64, bool)> {
        let total = self.picture_cache_bytes()?;
        self.0.execute_batch(
            "DELETE FROM image_cache; DELETE FROM picture_cache;
             DELETE FROM localized_pictures;",
        )?;
        // Another window reading the catalogue can keep the file from shrinking now; the
        // space is then reused by later downloads.
        let shrank = self.0.execute_batch("VACUUM pictures").is_ok();
        Ok((total, shrank))
    }

    /// The pictures to download for a list and source, as the stock client's Download images
    /// builds its queue: every XMage card and token the picture index lists, those not kept yet
    /// unless `redownload`; tokens only from a token source and cards only from a card source,
    /// each only when the source has its picture; the list's sets only; basic lands only for
    /// BASIC LAND images, tokens only for TOKEN images. Also counts what is missing in all, as
    /// the stock dialog's "Missing: N card images / M token images". In a `language` other
    /// than English, a card from Scryfall is missing until it is kept in that language, or
    /// Scryfall is known to have none in it and the English one is kept.
    pub fn download_queue(
        &self,
        list: &PictureList,
        source: &PictureSource,
        language: &str,
        redownload: bool,
    ) -> Result<DownloadQueue> {
        let sets: HashSet<&str> = xmage_sets()
            .iter()
            .filter(|set| source.supports(set))
            .filter(|set| match list {
                PictureList::All | PictureList::BasicLands | PictureList::Tokens => true,
                PictureList::Modern => set.modern,
                PictureList::Standard => set.standard,
                PictureList::Set(code) => set.code.eq_ignore_ascii_case(code),
            })
            .map(|set| set.code.as_str())
            .collect();
        let mut statement = self.0.prepare(
            "SELECT h.kind, h.set_code, h.number, h.name, h.picture, p.id, h.face,
                 p.set_code, p.number, p.name, p.multiverse_id,
                 CASE WHEN p.id IS NULL
                     THEN EXISTS (SELECT 1 FROM picture_cache c WHERE c.address = h.picture)
                     ELSE EXISTS (SELECT 1 FROM image_cache c
                                  WHERE c.printing_id = p.id AND c.face = h.face)
                          OR EXISTS (SELECT 1 FROM artwork a
                                     WHERE a.printing_id = p.id AND a.face = h.face)
                 END,
                 (SELECT l.bytes IS NOT NULL FROM localized_pictures l
                  WHERE l.printing_id = p.id AND l.face = h.face AND l.lang = ?1),
                 EXISTS (SELECT 1 FROM artwork a WHERE a.printing_id = p.id AND a.face = h.face)
             FROM hosted_pictures h LEFT JOIN printings p ON p.id = h.printing_id
             ORDER BY h.set_code, h.kind, h.number, h.name",
        )?;
        let mut rows = statement.query([language])?;
        let mut queue = DownloadQueue::default();
        let stock = crate::stock_pictures::in_use() && !redownload;
        while let Some(row) = rows.next()? {
            let kind: String = row.get(0)?;
            let set: String = row.get(1)?;
            let name: String = row.get(3)?;
            let english_kept: bool = row.get(11)?;
            let in_language: Option<bool> = row.get(12)?;
            let saved: bool = row.get(13)?;
            let token = kind != "card";
            let printing: Option<String> = row.get(5)?;
            // Fetched in the language first unless Scryfall is known to have none in it.
            let localize = language != "en"
                && source.is_scryfall()
                && !token
                && printing.is_some()
                && !saved
                && in_language != Some(false);
            // An English picture the stock client's folder has needs no download (kept there,
            // read from there).
            let kept = match (localize, in_language) {
                (true, kept) => kept == Some(true),
                (false, _) => {
                    english_kept
                        || (stock && {
                            // The index numbers a token of the token list by its image number,
                            // as the stock client names its file; a card by collector number.
                            let number: String = row.get(2)?;
                            if token {
                                crate::stock_pictures::has(
                                    &set,
                                    "",
                                    &name,
                                    true,
                                    number.parse().unwrap_or(0),
                                )
                            } else {
                                crate::stock_pictures::has(&set, &number, &name, false, 0)
                            }
                        })
                }
            };
            if kept && !redownload {
                continue;
            }
            if token {
                queue.missing_tokens += 1;
            } else {
                queue.missing_cards += 1;
            }
            let wanted = if token {
                !matches!(list, PictureList::BasicLands) && source.gives_tokens()
            } else {
                !matches!(list, PictureList::Tokens)
                    && source.gives_cards()
                    && (!matches!(list, PictureList::BasicLands)
                        || BASIC_NAMES
                            .iter()
                            .any(|basic| basic.eq_ignore_ascii_case(&name)))
            };
            if !wanted || !sets.contains(set.as_str()) {
                continue;
            }
            let picture: String = row.get(4)?;
            let face: i64 = row.get(6)?;
            let art = match printing {
                Some(printing) => CardArt {
                    printing: Some(printing.clone()),
                    face: usize::try_from(face).unwrap_or(0),
                    bytes: None,
                    link: Some(picture),
                    facts: PictureFacts {
                        id: printing,
                        set: row.get(7)?,
                        number: row.get(8)?,
                        name: row.get(9)?,
                        multiverse_id: row.get(10)?,
                        token,
                    },
                    localized: localize.then(|| language.to_owned()),
                },
                None => CardArt {
                    printing: None,
                    face: 0,
                    bytes: None,
                    link: Some(picture),
                    facts: PictureFacts {
                        id: String::new(),
                        set: set.to_ascii_lowercase(),
                        number: row.get(2)?,
                        name,
                        multiverse_id: None,
                        token,
                    },
                    localized: None,
                },
            };
            // Only what the source has a picture of.
            if !source.provides(&art) {
                continue;
            }
            if token {
                queue.tokens += 1;
            } else {
                queue.cards += 1;
            }
            queue.arts.push(art);
        }
        Ok(queue)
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

    /// Refreshes the catalogue from Scryfall, or from `address` when the player gave one: a
    /// file of Scryfall card objects, one a line, plain or gzipped, as Scryfall's bulk files are.
    pub fn sync_from(&mut self, address: &str) -> Result<usize> {
        let address = address.trim();
        if address.is_empty() {
            return self.sync();
        }
        let response = http(Duration::from_secs(600), false)
            .get(address)
            .call()
            .with_context(|| format!("downloading the catalogue from {address}"))?;
        let mut input = BufReader::new(response.into_body().into_reader());
        if input.fill_buf()?.starts_with(&[0x1f, 0x8b]) {
            self.import_lines(BufReader::new(MultiGzDecoder::new(input)))
        } else {
            self.import_lines(input)
        }
    }

    /// Keeps the address of each set's symbol from Scryfall's list of sets. A symbol already
    /// fetched stays unless its address changed. Returns how many sets have one.
    pub fn sync_set_icons(&mut self) -> Result<usize> {
        #[derive(Deserialize)]
        struct SetList {
            data: Vec<SetEntry>,
        }
        #[derive(Deserialize)]
        struct SetEntry {
            code: String,
            #[serde(default)]
            icon_svg_uri: Option<String>,
        }
        let response = http(Duration::from_secs(60), true)
            .get(SETS_ENDPOINT)
            .header("Accept", "application/json")
            .call()
            .context("downloading Scryfall's list of sets")?;
        let sets: SetList =
            serde_json::from_reader(response.into_body().into_reader().take(16 * 1024 * 1024))
                .context("reading Scryfall's list of sets")?;
        let transaction = self.0.transaction()?;
        let mut count = 0;
        {
            let mut keep = transaction.prepare(
                "INSERT INTO set_icons (set_code, uri, svg) VALUES (?1, ?2, NULL)
                 ON CONFLICT (set_code) DO UPDATE SET uri = excluded.uri,
                     svg = CASE WHEN set_icons.uri = excluded.uri THEN set_icons.svg END",
            )?;
            for set in sets.data {
                let Some(uri) = set.icon_svg_uri.filter(|uri| is_set_icon_link(uri)) else {
                    continue;
                };
                keep.execute(params![set.code.to_ascii_lowercase(), uri])?;
                count += 1;
            }
        }
        transaction.commit()?;
        Ok(count)
    }

    /// A set's symbol: its address, and the SVG when fetched before. None for a set without
    /// one, or before Refresh catalogue fetched the list.
    pub fn set_icon(&self, set: &str) -> Result<Option<(String, Option<Vec<u8>>)>> {
        Ok(self
            .0
            .prepare_cached("SELECT uri, svg FROM set_icons WHERE set_code = ?")?
            .query_row([set.to_ascii_lowercase()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?)
    }

    pub fn cache_set_icon(&self, set: &str, svg: &[u8]) -> Result<()> {
        self.0.execute(
            "UPDATE set_icons SET svg = ? WHERE set_code = ?",
            params![svg, set.to_ascii_lowercase()],
        )?;
        Ok(())
    }

    /// The rarity of the printing with this set and collector number, as Scryfall writes it
    /// (common, uncommon, rare, mythic, special, bonus).
    pub fn rarity_of(&self, set: &str, number: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT rarity FROM printings WHERE set_code = ? AND number = ? LIMIT 1",
            )?
            .query_row(params![set.to_ascii_lowercase(), number], |row| row.get(0))
            .optional()?)
    }

    /// The colours of the printing with this set and collector number, as WUBRG letters ("UR"),
    /// empty for a colourless card: the card's own colours, so a colour indicator or devoid
    /// counts where the mana cost alone would mislead.
    pub fn colours_of(&self, set: &str, number: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT colors FROM printings WHERE set_code = ? AND number = ? LIMIT 1",
            )?
            .query_row(params![set.to_ascii_lowercase(), number], |row| row.get(0))
            .optional()?)
    }

    /// Fetches the picture index hosted at mtg.eddinn.net and keeps it, replacing the last one.
    /// Returns how many pictures it lists.
    pub fn sync_hosted_pictures(&mut self) -> Result<usize> {
        let response = http(Duration::from_secs(120), true)
            .get(HOSTED_PICTURES)
            .call()
            .context("downloading the picture index from mtg.eddinn.net")?;
        let reader = BufReader::new(MultiGzDecoder::new(response.into_body().into_reader()));
        self.import_hosted_pictures(reader)
    }

    pub(crate) fn import_hosted_pictures(&mut self, reader: impl BufRead) -> Result<usize> {
        let transaction = self.0.transaction()?;
        transaction.execute("DELETE FROM hosted_pictures", [])?;
        let mut count = 0;
        {
            let mut insert = transaction.prepare(
                "INSERT OR REPLACE INTO hosted_pictures
                     (kind, set_code, number, name, picture, printing_id, face)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )?;
            for line in reader.lines() {
                let line = line?;
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                let fields: Vec<&str> = line.split('\t').collect();
                let [kind, set, number, name, picture, printing, face] = fields[..] else {
                    continue;
                };
                if !picture.starts_with("https://") {
                    continue;
                }
                insert.execute(params![
                    kind,
                    set.to_ascii_uppercase(),
                    number,
                    plain_name(name),
                    picture,
                    printing,
                    face.parse::<i64>().unwrap_or(0),
                ])?;
                count += 1;
            }
        }
        ensure!(count > 0, "the picture index lists no pictures");
        transaction.commit()?;
        Ok(count)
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

    fn import_lines(&mut self, reader: impl BufRead) -> Result<usize> {
        self.import_records(reader, false)
    }

    fn import_records(&mut self, mut reader: impl BufRead, bundled: bool) -> Result<usize> {
        // An older catalogue with no rules still needs a refresh after seeding custom
        // cards. Some of those cards share a name with an ordinary printing.
        let legacy = bundled && self.has_download()? && !self.has_card_rules()?;
        let transaction = self.0.transaction()?;
        if legacy {
            transaction.execute(
                "INSERT OR IGNORE INTO settings (key, contents)
                VALUES ('legacy-catalogue-without-rules','true')",
                [],
            )?;
        } else if !bundled {
            transaction.execute(
                "DELETE FROM settings WHERE key='legacy-catalogue-without-rules'",
                [],
            )?;
        }
        let count = {
            let mut forget_links =
                transaction.prepare("DELETE FROM image_links WHERE printing_id = ?")?;
            let mut add_link = transaction
                .prepare("INSERT INTO image_links (printing_id, face, uri) VALUES (?, ?, ?)")?;
            let mut upsert = transaction.prepare(
                "INSERT INTO printings (id, name, set_code, set_name, number, token, search_text,
                     faces, released, preference, rarity, colors, mana_value, type_line,
                     multiverse_id, full_art)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name,
                     set_code = excluded.set_code, set_name = excluded.set_name,
                     number = excluded.number, token = excluded.token,
                     search_text = excluded.search_text, faces = excluded.faces,
                     released = excluded.released, preference = excluded.preference,
                     rarity = excluded.rarity, colors = excluded.colors,
                     mana_value = excluded.mana_value, type_line = excluded.type_line,
                     multiverse_id = excluded.multiverse_id, full_art = excluded.full_art",
            )?;
            let mut stock =
                transaction.prepare("INSERT OR IGNORE INTO stock_printings VALUES (?)")?;
            // A custom reprint of a basic land must not replace its downloaded metadata.
            let mut keep_rules = transaction.prepare(if bundled {
                "INSERT OR IGNORE INTO card_rules (name, rules) VALUES (?, ?)"
            } else {
                "INSERT INTO card_rules (name, rules) VALUES (?, ?)
                 ON CONFLICT (name) DO UPDATE SET rules = excluded.rules"
            })?;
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
                    details.multiverse_id,
                    details.full_art,
                ])?;
                if bundled {
                    stock.execute([&printing.id])?;
                }
                if let Some((name, mut rules)) = rules {
                    if let Some(card) = crate::stock_cards::find(&name) {
                        rules.use_stock(card);
                    }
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

/// Scryfall's collector number for XMage's variant numbers, as the stock client turns them
/// (`ScryfallApiCard.transformCardNumberFromXmageToScryfall`): a `*` at the end is ★, a `+`
/// is † and a `Ph` is Φ.
fn scryfall_number(number: &str) -> Option<String> {
    let mut scryfall = number.to_owned();
    for (xmage, theirs) in [("*", "★"), ("+", "†"), ("Ph", "Φ")] {
        if let Some(front) = scryfall.strip_suffix(xmage) {
            scryfall = format!("{front}{theirs}");
        }
    }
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

/// The stock client's download lists ("Sets to download"): ALL, MODERN, STANDARD, BASIC LAND
/// and TOKEN images, or one set by XMage's code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureList {
    All,
    Modern,
    Standard,
    BasicLands,
    Tokens,
    Set(String),
}

impl PictureList {
    /// The stock dialog's words for the lists before the sets.
    pub fn label(&self) -> &'static str {
        match self {
            Self::All => "- ALL images from selected source (can be slow)",
            Self::Modern => "- MODERN images (can be slow)",
            Self::Standard => "- STANDARD images",
            Self::BasicLands => "- BASIC LAND images",
            Self::Tokens => "- TOKEN images",
            Self::Set(_) => "",
        }
    }

    /// The lists a source offers, as the stock dialog fills its combo box: the card lists for
    /// a card source, TOKEN images for a token source, then each set it supports, newest first.
    pub fn offered(source: &PictureSource) -> Vec<(Self, String)> {
        let mut lists = Vec::new();
        if source.gives_cards() {
            for list in [Self::All, Self::Modern, Self::Standard, Self::BasicLands] {
                let label = list.label().to_owned();
                lists.push((list, label));
            }
        }
        if source.gives_tokens() {
            lists.push((Self::Tokens, Self::Tokens.label().to_owned()));
        }
        for set in xmage_sets().iter().filter(|set| source.supports(set)) {
            lists.push((
                Self::Set(set.code.clone()),
                format!("{} ({}, {})", set.name, set.code, &set.released[..4]),
            ));
        }
        lists
    }
}

/// The stock dialog's basic lands.
const BASIC_NAMES: [&str; 5] = ["Plains", "Island", "Swamp", "Mountain", "Forest"];

/// A download queue and the counts the dialog shows.
#[derive(Debug, Default)]
pub struct DownloadQueue {
    pub arts: Vec<CardArt>,
    /// Card and token pictures in the queue.
    pub cards: usize,
    pub tokens: usize,
    /// Card and token pictures not kept yet, of every list.
    pub missing_cards: usize,
    pub missing_tokens: usize,
}

/// One of XMage's sets, with what the stock download dialog knows of it
/// (`data/xmage-sets.tsv`, from `tools/picture-links`).
#[derive(Clone, Debug)]
pub struct XmageSet {
    pub code: String,
    pub name: String,
    pub released: String,
    pub modern: bool,
    pub standard: bool,
    pub scryfall: bool,
    pub wizards: bool,
    pub grabbag: bool,
    /// Whether XMage makes boosters of the set (`ExpansionSet.hasBoosters`).
    pub boosters: bool,
    /// XMage's set type, such as CORE, EXPANSION or PROMOTIONAL.
    pub kind: String,
    /// XMage's block name, empty for none (`ExpansionSet.getBlockName`).
    pub block: String,
    /// The stock card viewer's set statistics (MageBook): the card numbers XMage has of the
    /// set, and those missing between its lowest and highest.
    pub have: u32,
    pub missing: u32,
}

/// XMage's sets, newest first.
pub fn xmage_sets() -> &'static [XmageSet] {
    static SETS: std::sync::OnceLock<Vec<XmageSet>> = std::sync::OnceLock::new();
    SETS.get_or_init(|| {
        include_str!("../data/xmage-sets.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let fields: Vec<&str> = line.split('\t').collect();
                let [
                    code,
                    name,
                    released,
                    kind,
                    modern,
                    standard,
                    scryfall,
                    wizards,
                    grabbag,
                    boosters,
                    block,
                    have,
                    missing,
                ] = fields[..]
                else {
                    return None;
                };
                Some(XmageSet {
                    code: code.to_owned(),
                    name: name.to_owned(),
                    released: released.to_owned(),
                    modern: modern == "1",
                    standard: standard == "1",
                    scryfall: scryfall == "1",
                    wizards: wizards == "1",
                    grabbag: grabbag == "1",
                    boosters: boosters == "1",
                    kind: kind.to_owned(),
                    block: block.to_owned(),
                    have: have.parse().unwrap_or(0),
                    missing: missing.parse().unwrap_or(0),
                })
            })
            .collect()
    })
}

/// The stock GrabBag source's pictures (XMage's Star Wars set and Arena tutorial cards), by
/// XMage's key: "SET/Name", and "SET/Name-a" to "-d" for the basic lands' four arts.
fn grabbag_links() -> &'static std::collections::BTreeMap<String, String> {
    static LINKS: std::sync::OnceLock<std::collections::BTreeMap<String, String>> =
        std::sync::OnceLock::new();
    LINKS.get_or_init(|| {
        include_str!("../data/xmage-grabbag-links.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let (key, address) = line.split_once('\t')?;
                Some((key.to_owned(), address.to_owned()))
            })
            .collect()
    })
}

/// The GrabBag picture of a card, by set and name, a basic land's art by its variant.
fn grabbag_link(set: &str, name: &str, variant: usize) -> Option<&'static str> {
    let set = set.to_ascii_uppercase();
    let links = grabbag_links();
    let lettered = (1..=4)
        .contains(&variant)
        .then(|| format!("{set}/{name}-{}", char::from(b'a' + (variant - 1) as u8)));
    lettered
        .into_iter()
        .chain([format!("{set}/{name}"), format!("{set}/{name}-a")])
        .find_map(|key| links.get(&key).map(String::as_str))
}

/// The address to fetch a picture from with this source, and whether it may be on any host
/// (an address pattern the player typed). A picture known only by its address, or one the
/// source has none of (Gatherer has no tokens), comes from its own link.
pub fn art_address(art: &CardArt, source: &PictureSource) -> Option<(String, bool)> {
    if art.printing.is_none() {
        return art.link.clone().map(|link| (link, false));
    }
    match picture_address(source, art.link.as_deref(), &art.facts) {
        Some(address) => Some((address, matches!(source, PictureSource::Custom(_)))),
        None => art.link.clone().map(|link| (link, false)),
    }
}

/// Scryfall's picture of the art's printing at `size` ("normal", "large" or "png"), in
/// `language` when given: from Scryfall's picture host by the printing's own link, or its
/// API (the only way to a language) by set and collector number. None for a picture Scryfall
/// doesn't have, as GrabBag's.
pub fn scryfall_address(art: &CardArt, size: &str, language: Option<&str>) -> Option<String> {
    art.printing.as_ref()?;
    let link = art
        .link
        .as_deref()
        .filter(|link| link.contains(CARD_IMAGE_HOST) && link.contains("/normal/"));
    if language.is_none()
        && let Some(link) = link
    {
        let link = link.replacen("/normal/", &format!("/{size}/"), 1);
        return Some(if size == "png" {
            link.replacen(".jpg", ".png", 1)
        } else {
            link
        });
    }
    if art.facts.set.is_empty() || art.facts.number.is_empty() {
        return None;
    }
    let face = if art.face > 0 { "&face=back" } else { "" };
    let language = language.map(|language| format!("/{}", url_encode(language)));
    Some(format!(
        "https://{CARD_API_HOST}/cards/{}/{}{}?format=image&version={size}{face}",
        url_encode(&art.facts.set.to_ascii_lowercase()),
        url_encode(&art.facts.number),
        language.unwrap_or_default(),
    ))
}

/// Where to ask for the art's printing in its language: Scryfall's API entry for the printing
/// in that language, and the source's size of picture to take from it. None when the art isn't
/// to be fetched in another language.
pub fn localized_address(art: &CardArt, source: &PictureSource) -> Option<(String, &'static str)> {
    let language = art.localized.as_deref()?;
    let size = match source {
        PictureSource::ScryfallLarge => "large",
        PictureSource::ScryfallNormal => "normal",
        PictureSource::ScryfallSmall => "small",
        _ => return None,
    };
    if art.facts.set.is_empty() || art.facts.number.is_empty() {
        return None;
    }
    Some((
        format!(
            "https://{CARD_API_HOST}/cards/{}/{}/{}",
            url_encode(&art.facts.set.to_ascii_lowercase()),
            url_encode(&art.facts.number),
            url_encode(language),
        ),
        size,
    ))
}

/// The address of a printing's picture at `size` from Scryfall's entry for it (`json`), face
/// `face` of a card with a picture per face: Some(None) when Scryfall has only a low-resolution
/// scan of it (as of many printings in other languages), which shows blurred at any size, or
/// none at all; None when the entry can't be read.
///
/// The owner's rule (2026-12-06): every picture crystal clear; a language's picture shows only
/// when it is a high-resolution scan, and the English one otherwise.
pub fn sharp_picture_link(json: &[u8], face: usize, size: &str) -> Option<Option<String>> {
    let card: serde_json::Value = serde_json::from_slice(json).ok()?;
    if card
        .get("highres_image")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        return Some(None);
    }
    let uris = card
        .get("card_faces")
        .and_then(|faces| faces.get(face))
        .and_then(|face| face.get("image_uris"))
        .or_else(|| card.get("image_uris"));
    Some(
        uris.and_then(|uris| uris.get(size))
            .and_then(serde_json::Value::as_str)
            .filter(|link| is_unlimited_picture_host(link))
            .map(str::to_owned),
    )
}

/// Scryfall's entry for one printing, as JSON, from its API.
pub fn fetch_card_entry(link: &str) -> std::result::Result<Vec<u8>, ImageFetchError> {
    let api = link
        .parse::<ureq::http::Uri>()
        .is_ok_and(|uri| uri.scheme_str() == Some("https") && uri.host() == Some(CARD_API_HOST));
    if !api {
        return Err(ImageFetchError::Failed(anyhow!(
            "printings are looked up on Scryfall's API"
        )));
    }
    let response = match picture_agent(true)
        .get(link)
        .header("Accept", "application/json")
        .call()
    {
        Ok(response) => response,
        Err(error) => return Err(fetch_failure(error, "looking up a printing")),
    };
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| ImageFetchError::Broken {
            error: anyhow::Error::new(error).context("reading a printing"),
            read: true,
        })?;
    Ok(bytes)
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

/// The filter's conditions on `printings` (kind, colours, types, rarities, mana values,
/// format and, with `with_set`, the set) as SQL to follow a WHERE clause, and their values.
fn filter_conditions(filter: &SearchFilter, with_set: bool) -> (String, Vec<String>) {
    let mut sql = String::new();
    let mut terms = Vec::new();
    match filter.kind {
        KindFilter::All => {}
        KindFilter::Cards => sql.push_str(" AND token = 0"),
        KindFilter::Tokens => sql.push_str(" AND token = 1"),
    }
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
        rarities.push(if *rarity == "special" {
            "rarity IN (?, 'bonus')".to_owned()
        } else {
            "rarity = ?".to_owned()
        });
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
    let formats = filter
        .format
        .into_iter()
        .chain(filter.penny.then_some("penny"));
    for format in formats {
        // Rules are kept under XMage's name: the whole name, or a two-faced card's front.
        sql.push_str(
            " AND EXISTS (SELECT 1 FROM card_rules WHERE card_rules.name IN (printings.name,
                 substr(printings.name, 1, instr(printings.name || ' // ', ' // ') - 1))
                 AND json_extract(card_rules.rules, ?) IN ('legal', 'restricted'))",
        );
        terms.push(format!("$.legal.{format}"));
    }
    if with_set && !filter.sets.is_empty() {
        // A set's tokens are Scryfall's "t" set beside it (TDOM for Dominaria); the stock book
        // shows them under the set's own code.
        let marks = vec!["?"; filter.sets.len()].join(", ");
        sql.push_str(&format!(
            " AND (set_code IN ({marks})
                   OR token = 1 AND set_code LIKE 't%' AND substr(set_code, 2) IN ({marks}))"
        ));
        terms.extend(filter.sets.iter().map(|set| set.to_lowercase()));
        terms.extend(filter.sets.iter().map(|set| set.to_lowercase()));
    }
    (sql, terms)
}

/// A card in the catalogue for the card search: its name, whether it is a token, a type line,
/// the codes and names of the sets it is in, and how many printings it has.
pub struct CardName {
    pub name: String,
    pub token: bool,
    pub type_line: String,
    pub sets: String,
    pub printings: usize,
    /// The rules text of the card's faces, for searching by what a card does.
    pub rules: String,
    /// What the stock sorts read of the card, from its preferred printing.
    pub faces: Vec<Face>,
    pub rarity: String,
    pub colours: String,
    pub identity: String,
}

impl Store {
    /// Every card and token name once, for the card search's index.
    pub fn card_name_index(&self) -> Result<Vec<CardName>> {
        let mut statement = self.0.prepare(
            // One aggregate picks the row the bare columns come from (SQLite's rule): the
            // card's preferred printing.
            "SELECT p.name, p.token, p.type_line, group_concat(DISTINCT p.set_code),
                 group_concat(DISTINCT p.set_name), count(*), p.faces, max(p.preference),
                 p.rarity, p.colors, coalesce(json_extract(r.rules, '$.identity'), '')
             FROM printings p LEFT JOIN card_rules r ON r.name = p.name AND p.token = 0
             GROUP BY p.name, p.token",
        )?;
        let rows = statement.query_map([], |row| {
            let codes: Option<String> = row.get(3)?;
            let names: Option<String> = row.get(4)?;
            let count: i64 = row.get(5)?;
            let faces: Option<String> = row.get(6)?;
            let faces: Vec<Face> = faces
                .and_then(|faces| serde_json::from_str(&faces).ok())
                .unwrap_or_default();
            let rules = faces
                .iter()
                .map(|face| face.rules.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Ok(CardName {
                rules,
                faces,
                rarity: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                colours: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                identity: row.get(10)?,
                name: row.get(0)?,
                token: row.get(1)?,
                type_line: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                sets: format!(
                    "{} {}",
                    codes.unwrap_or_default().replace(',', " "),
                    names.unwrap_or_default().replace(',', " ")
                ),
                printings: usize::try_from(count).unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The names (with whether each is a token) of the printings the filter lets through, with
    /// the lowest collector number among them for browsing a set in order. None when the filter
    /// lets everything through.
    pub fn names_for_filter(
        &self,
        filter: &SearchFilter,
    ) -> Result<Option<HashMap<(String, bool), i64>>> {
        if !filter.narrows() && filter.kind == KindFilter::All {
            return Ok(None);
        }
        let (conditions, terms) = filter_conditions(filter, true);
        let sql = format!(
            "SELECT name, token, min(CAST(number AS INTEGER)) FROM printings WHERE 1 = 1{conditions}
             GROUP BY name, token"
        );
        let mut statement = self.0.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(terms.iter()), |row| {
            Ok((
                (row.get(0)?, row.get(1)?),
                row.get::<_, Option<i64>>(2)?.unwrap_or(0),
            ))
        })?;
        Ok(Some(rows.collect::<rusqlite::Result<_>>()?))
    }

    /// The printing a search row shows for a card: one in the chosen set when browsing a set,
    /// the one a deck gets among the chosen sets, or otherwise, the newest core set or
    /// expansion first.
    pub fn row_printing(
        &self,
        name: &str,
        token: bool,
        sets: &[String],
    ) -> Result<Option<Printing>> {
        let row = |row: &rusqlite::Row<'_>| {
            Ok(Printing {
                id: row.get(0)?,
                name: row.get(1)?,
                set_code: row.get(2)?,
                set_name: row.get(3)?,
                number: row.get(4)?,
                token: row.get(5)?,
            })
        };
        let found = match sets {
            [set] => self
                .0
                .prepare_cached(
                    "SELECT id, name, set_code, set_name, number, token FROM printings
                     WHERE name = ?1 COLLATE NOCASE AND name = ?1 AND token = ?2 AND set_code = ?3
                     ORDER BY CAST(number AS INTEGER), number LIMIT 1",
                )?
                .query_row(params![name, token, set.to_lowercase()], row)
                .optional()?,
            [] => self
                .0
                .prepare_cached(
                    "SELECT id, name, set_code, set_name, number, token FROM printings
                     WHERE name = ?1 COLLATE NOCASE AND name = ?1 AND token = ?2
                     ORDER BY preference DESC, released DESC, set_code,
                         CAST(number AS INTEGER), number LIMIT 1",
                )?
                .query_row(params![name, token], row)
                .optional()?,
            sets => {
                let sql = format!(
                    "SELECT id, name, set_code, set_name, number, token FROM printings
                     WHERE name = ? COLLATE NOCASE AND name = ? AND token = ?
                       AND set_code IN ({})
                     ORDER BY preference DESC, released DESC, set_code,
                         CAST(number AS INTEGER), number LIMIT 1",
                    vec!["?"; sets.len()].join(", ")
                );
                let lower: Vec<String> = sets.iter().map(|set| set.to_lowercase()).collect();
                let mut parameters: Vec<&dyn rusqlite::ToSql> = vec![&name, &name, &token];
                parameters.extend(lower.iter().map(|set| set as &dyn rusqlite::ToSql));
                self.0
                    .prepare_cached(&sql)?
                    .query_row(params_from_iter(parameters), row)
                    .optional()?
            }
        };
        Ok(found)
    }

    /// The printing XMage numbers `number` in `set` (its code as XMage writes it), for the
    /// boosters XMage made: XMage's `+` and `*` variants are Scryfall's † and ★, and a few
    /// numbers carry a leading zero or a `b` Scryfall leaves off.
    pub fn booster_printing(&self, set: &str, number: &str) -> Result<Option<Printing>> {
        let mut tries = vec![number.to_owned()];
        tries.extend(scryfall_number(number));
        let trimmed = number.trim_start_matches('0');
        if !trimmed.is_empty() && trimmed != number {
            tries.push(trimmed.to_owned());
        }
        if let Some(front) = number.strip_suffix('b').filter(|front| !front.is_empty()) {
            tries.push(front.to_owned());
        }
        for number in tries {
            if let Some((printing, _)) = self.card_by_printing_full(set, &number)? {
                return Ok(Some(printing));
            }
        }
        Ok(None)
    }

    /// A card's printings XMage has, the way stock's `OldestNonPromoComparator` orders them:
    /// printings of the regular sets first (promos and online-only printings after), each
    /// oldest first, then by number. A two-faced card is found by its front name, as decks
    /// name it.
    pub fn printings_oldest_first(&self, name: &str) -> Result<Vec<Printing>> {
        let mut statement = self.0.prepare_cached(&format!(
            "SELECT id, name, set_code, set_name, number, token FROM printings
             WHERE {NAME_OR_FRONT} AND token = 0 AND {XMAGE_HAS}
             ORDER BY preference = 0, released, CAST(number AS INTEGER), number"
        ))?;
        let rows = statement.query_map([name], |row| {
            Ok(Printing {
                id: row.get(0)?,
                name: row.get(1)?,
                set_code: row.get(2)?,
                set_name: row.get(3)?,
                number: row.get(4)?,
                token: row.get(5)?,
            })
        })?;
        Ok(rows
            .filter(|row| {
                row.as_ref()
                    .map_or(true, |printing| in_xmage_sets(&printing.set_code))
            })
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Every printing of a card, newest first, for choosing one in the card's details.
    pub fn printings_named(&self, name: &str, token: bool) -> Result<Vec<Printing>> {
        let mut statement = self.0.prepare_cached(
            "SELECT id, name, set_code, set_name, number, token FROM printings
             WHERE name = ?1 COLLATE NOCASE AND name = ?1 AND token = ?2
             ORDER BY released DESC, set_code, CAST(number AS INTEGER), number",
        )?;
        let rows = statement.query_map(params![name, token], |row| {
            Ok(Printing {
                id: row.get(0)?,
                name: row.get(1)?,
                set_code: row.get(2)?,
                set_name: row.get(3)?,
                number: row.get(4)?,
                token: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// The setting naming the catalogue file a move left behind, removed at the next start.
const CATALOGUE_LEFT_BEHIND: &str = "catalogue-left-behind";
/// Set only in the copy a catalogue move makes: its first start copies the one left behind
/// again (see `take_moved_catalogue`).
const CATALOGUE_MOVE_PENDING: &str = "catalogue-move-pending";

/// The setting naming the deck opened last, by its file in the decks folder.
const ACTIVE_DECK: &str = "active-deck";
/// The setting marking the catalogue's own decks as written out to files.
const DECKS_WRITTEN_OUT: &str = "decks-written-out";
/// Settings that keep something for each deck by its id (`deck_editor`'s formats and covers).
const DECK_KEYED_SETTINGS: [&str; 2] = ["deck-formats", "deck-covers"];
/// The deck the lobby's Play uses (`lobby_ui`).
const PLAY_DECK_SETTING: &str = "play-deck";
/// The deck of the last table made or joined, the lobby's first choice for the next one.
pub const TABLE_DECK_SETTING: &str = "table-deck";

/// Removes the deck file `relative` (checked to lead only down, file by file) from the decks
/// `folder`, opening each folder on the way without following a link, so one swapped for a
/// link after the check still can't lead outside; a link in the file's place is refused.
#[cfg(unix)]
fn remove_deck_file(folder: &Path, relative: &Path) -> std::io::Result<()> {
    use rustix::fd::{AsFd, BorrowedFd};
    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
    let parts: Vec<_> = relative.components().map(|part| part.as_os_str()).collect();
    let Some((file, parents)) = parts.split_last() else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    // A folder is opened only to look things up in it, which needs no leave to read (list) it,
    // as removing a file by its path never did: O_PATH on Linux, O_SEARCH on macOS (O_EXEC
    // with O_DIRECTORY, xnu's bsd/sys/fcntl.h). Elsewhere, or on a macOS that refuses
    // O_SEARCH, it is opened for reading.
    let reading = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let open = OFlags::DIRECTORY | OFlags::PATH | OFlags::CLOEXEC;
    #[cfg(target_vendor = "apple")]
    let open = OFlags::from_bits_retain(0x4000_0000) | reading;
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    let open = reading;
    let open_at =
        |at: BorrowedFd<'_>, part: &std::ffi::OsStr, flags: OFlags| match rustix::fs::openat(
            at,
            part,
            open | flags,
            Mode::empty(),
        ) {
            Err(rustix::io::Errno::INVAL) if open != reading => {
                rustix::fs::openat(at, part, reading | flags, Mode::empty())
            }
            result => result,
        };
    // The decks folder itself may be a link you chose; below it, nothing is followed.
    let mut directory = open_at(CWD, folder.as_os_str(), OFlags::empty())?;
    for part in parents {
        directory = open_at(directory.as_fd(), part, OFlags::NOFOLLOW)?;
    }
    let found = rustix::fs::statat(&directory, *file, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(found.st_mode) == FileType::Symlink {
        return Err(std::io::Error::other("a link, not a deck file"));
    }
    rustix::fs::unlinkat(&directory, *file, AtFlags::empty())?;
    Ok(())
}

/// Removes the deck file `relative` (checked to lead only down, file by file) from the decks
/// `folder` one step at a time: each folder on the way and then the file are opened without
/// following a link or junction in their place, and each must be, where Windows has it, right
/// inside the folder opened before it (that folder's place compared exactly, as Windows gives
/// it). So a folder swapped for a link or junction meanwhile can't lead outside, and the very
/// file found is the one deleted, through its handle, as std deletes (a read-only file too).
#[cfg(windows)]
fn remove_deck_file(folder: &Path, relative: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, DELETE, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
        FileDispositionInfoEx, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        OPEN_EXISTING, SetFileInformationByHandle, VOLUME_NAME_NT,
    };
    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened below and is closed once, here.
            unsafe { CloseHandle(self.0) };
        }
    }
    let refused = || std::io::Error::other("not a deck file in the decks folder");
    let open = |path: &Path, access: u32, flags: u32| -> std::io::Result<Handle> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated path that outlives the call; no template or
        // security attributes are passed.
        let raw = unsafe {
            CreateFileW(
                wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                flags,
                std::ptr::null_mut(),
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Handle(raw))
    };
    let attributes = |file: &Handle| -> std::io::Result<u32> {
        // SAFETY: `info` is a plain struct the call fills; the handle is open.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.0, &mut info) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(info.dwFileAttributes)
    };
    // Where Windows has an opened file or folder, as `\Device\…\name`: a form every volume
    // has, with a drive letter or not, and the same each time for the same folder. Not being
    // able to tell is an error of its own, never "not found".
    let place = |file: &Handle| -> std::io::Result<Vec<u16>> {
        let mut name = vec![0u16; 512];
        loop {
            // SAFETY: the buffer holds `name.len()` characters; the handle is open.
            let length = unsafe {
                GetFinalPathNameByHandleW(
                    file.0,
                    name.as_mut_ptr(),
                    name.len() as u32,
                    FILE_NAME_NORMALIZED | VOLUME_NAME_NT,
                )
            } as usize;
            if length == 0 {
                let error = std::io::Error::last_os_error();
                return Err(std::io::Error::other(format!(
                    "can't tell where a deck file's folder is: {error}"
                )));
            }
            if length < name.len() {
                name.truncate(length);
                return Ok(name);
            }
            name.resize(length + 1, 0);
        }
    };
    let parts: Vec<_> = relative.components().map(|part| part.as_os_str()).collect();
    let Some((file_name, folders)) = parts.split_last() else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    // The decks folder as given (it may be a link you chose), as a `\\?\` path that reaches past
    // 260 characters as std's own calls do (it takes no `/` between parts); not resolved to a
    // drive letter, which a volume may not have.
    let absolute: Vec<u16> = std::path::absolute(folder)?
        .as_os_str()
        .encode_wide()
        .collect();
    let mut path = PathBuf::from(std::ffi::OsString::from_wide(&verbatim(&absolute)));
    // Folders are opened asking for no access, as std does to read a file's kind and place:
    // that needs no leave to read the folder's attributes (as the decks folder's own, in a
    // folder you may only pass through). The deck file is opened to be deleted and to read its
    // attributes, which Windows grants anyone who may list its folder, as the deck list did.
    let decks = open(&path, 0, FILE_FLAG_BACKUP_SEMANTICS)?;
    if attributes(&decks)? & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(refused());
    }
    let mut parent = place(&decks)?;
    // Each opened folder is kept open until the file is deleted.
    let mut opened = vec![decks];
    for part in folders {
        path.push(part);
        let next = open(
            &path,
            0,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )?;
        let found = attributes(&next)?;
        if found & FILE_ATTRIBUTE_REPARSE_POINT != 0 || found & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(refused());
        }
        let here = place(&next)?;
        let name: Vec<u16> = part.encode_wide().collect();
        if !is_child_place(&parent, &here, &name) {
            return Err(refused());
        }
        parent = here;
        opened.push(next);
    }
    path.push(file_name);
    let file = open(
        &path,
        DELETE | FILE_READ_ATTRIBUTES,
        FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    if attributes(&file)? & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0 {
        return Err(refused());
    }
    let name: Vec<u16> = file_name.encode_wide().collect();
    if !is_child_place(&parent, &place(&file)?, &name) {
        return Err(refused());
    }
    // As std deletes a file: gone at once and despite a read-only mark where the file system
    // can (Windows 10 1607 on), else marked to go once closed.
    let set = |class, info: *const std::ffi::c_void, size: usize| {
        // SAFETY: `info` points at the struct `class` takes, of `size` bytes; the handle is open.
        if unsafe { SetFileInformationByHandle(file.0, class, info, size as u32) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    };
    let posix = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    let deleted = set(
        FileDispositionInfoEx,
        (&raw const posix).cast(),
        std::mem::size_of::<FILE_DISPOSITION_INFO_EX>(),
    );
    let unsupported = [
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
        ERROR_INVALID_FUNCTION,
    ];
    match deleted {
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|code| unsupported.contains(&(code as u32))) =>
        {
            let delete = FILE_DISPOSITION_INFO { DeleteFile: true };
            set(
                FileDispositionInfo,
                (&raw const delete).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>(),
            )?;
        }
        result => result?,
    }
    drop(opened);
    Ok(())
}

/// An absolute Windows path (UTF-16, as `std::path::absolute` gives it) as a `\\?\` path, as std
/// makes one for a long path: `C:\…` and `\\.\…` take `\\?\`, `\\server\share\…` takes
/// `\\?\UNC\`, and a `\\?\` or `\??\` path is left as it is.
#[cfg(any(windows, test))]
fn verbatim(absolute: &[u16]) -> Vec<u16> {
    const SEP: u16 = b'\\' as u16;
    const QUERY: u16 = b'?' as u16;
    const COLON: u16 = b':' as u16;
    const DOT: u16 = b'.' as u16;
    let (prefix, rest): (&str, &[u16]) = match absolute {
        [SEP, SEP, QUERY, SEP, ..] | [SEP, QUERY, QUERY, SEP, ..] => ("", absolute),
        [_, COLON, SEP, ..] => (r"\\?\", absolute),
        [SEP, SEP, DOT, SEP, rest @ ..] => (r"\\?\", rest),
        [SEP, SEP, rest @ ..] => (r"\\?\UNC\", rest),
        _ => ("", absolute),
    };
    prefix.encode_utf16().chain(rest.iter().copied()).collect()
}

/// Whether `place` (as Windows gives a file's place, in UTF-16) is the entry `name` right inside
/// the folder at `parent`: the folder's place the same exactly, the name the same but for case,
/// as Windows compares names in a folder.
#[cfg(any(windows, test))]
fn is_child_place(parent: &[u16], place: &[u16], name: &[u16]) -> bool {
    const SEPARATOR: u16 = b'\\' as u16;
    let parent = parent.strip_suffix(&[SEPARATOR]).unwrap_or(parent);
    let Some(rest) = place.strip_prefix(parent) else {
        return false;
    };
    let Some(found) = rest.strip_prefix(&[SEPARATOR]) else {
        return false;
    };
    let lower = |text: &[u16]| String::from_utf16_lossy(text).to_lowercase();
    !found.is_empty() && !found.contains(&SEPARATOR) && lower(found) == lower(name)
}

/// Whether a deck id names a `.dck` file, as file decks' ids do (others are a new deck's).
fn is_deck_file(id: &str) -> bool {
    id.to_ascii_lowercase().ends_with(".dck")
}

/// A deck file's revision: a digest of what it holds, so a save notices any change made
/// elsewhere since it was read, however coarse the file system's clock (FAT keeps two seconds).
fn deck_revision(path: &Path) -> Result<i64> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(digest(&bytes))
}

/// A digest of a file's bytes, as its revision.
fn digest(bytes: &[u8]) -> i64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    i64::from_ne_bytes(hasher.finish().to_ne_bytes())
}

/// A deck file named after the deck (or with " (2)" and on) that holds exactly `text`.
fn same_deck_file(folder: &Path, name: &str, text: &str) -> Option<String> {
    let first = crate::native_file::file_name(name, "dck");
    let stem = first.trim_end_matches(".dck").to_owned();
    std::iter::once(first)
        .chain((2..100).map(|number| format!("{stem} ({number}).dck")))
        .take_while(|candidate| folder.join(candidate).exists())
        .find(|candidate| fs::read_to_string(folder.join(candidate)).is_ok_and(|held| held == text))
}

/// A file name for a new deck that no deck file has yet: its name, then " (2)" and on.
fn unused_deck_file(folder: &Path, name: &str) -> String {
    let first = crate::native_file::file_name(name, "dck");
    if !folder.join(&first).exists() {
        return first;
    }
    let stem = first.trim_end_matches(".dck").to_owned();
    (2..)
        .map(|number| format!("{stem} ({number}).dck"))
        .find(|candidate| !folder.join(candidate).exists())
        .unwrap_or(first)
}

/// The `.dck` files under `folder` as deck summaries, their ids relative to `root` with `/`;
/// links aren't followed and folders more than six deep aren't read.
fn collect_decks(root: &Path, folder: &Path, decks: &mut Vec<DeckSummary>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let depth = folder
        .strip_prefix(root)
        .map_or(0, |relative| relative.components().count());
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if hidden || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if depth < 6 {
                collect_decks(root, &path, decks);
            }
        } else if is_deck_file(&path.to_string_lossy())
            && let Ok(relative) = path.strip_prefix(root)
        {
            let id = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let name = deck_file_name(&path).unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            decks.push(DeckSummary { id, name });
        }
    }
}

/// A `.dck` file's `NAME:` line, read from its first lines only.
fn deck_file_name(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    BufReader::new(file)
        .lines()
        .take(8)
        .map_while(std::result::Result::ok)
        .find_map(|line| {
            line.trim_start_matches('\u{feff}')
                .strip_prefix("NAME:")
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
        })
}

/// The file downloaded pictures are kept in, in the data folder or the folder chosen under
/// Preferences.
pub const PICTURES_FILE: &str = "pictures.sqlite3";
/// The setting naming the folder chosen for downloaded pictures.
const PICTURE_FOLDER: &str = "picture-folder";
/// The setting naming the pictures file left behind by a move, removed at the next start.
const PICTURES_LEFT_BEHIND: &str = "pictures-left-behind";

/// The pictures file each data folder uses for the whole run, decided by the first catalogue
/// connection: later connections (the picture loader, downloads, jobs) attach the same file, so
/// a folder chosen during the run takes effect only at the next start, and only the first
/// connection moves old pictures out or removes a file left behind.
static PICTURES_IN_USE: std::sync::Mutex<Option<HashMap<PathBuf, PictureChoice>>> =
    std::sync::Mutex::new(None);

/// A data folder's pictures file for the run, and whether its first open has run.
#[derive(Clone)]
struct PictureChoice {
    file: PathBuf,
    opened: bool,
}

/// Sets the run's pictures folder for a catalogue before its first open, as the first start
/// does for the folder chosen there.
pub fn use_pictures_in(directory: &Path, folder: &Path) {
    if let Ok(mut chosen) = PICTURES_IN_USE.lock() {
        chosen.get_or_insert_with(HashMap::new).insert(
            directory.to_owned(),
            PictureChoice {
                file: folder.join(PICTURES_FILE),
                opened: false,
            },
        );
    }
}

/// The pictures folder a catalogue's settings name, read without opening it for use; none
/// when there is no catalogue or no folder chosen.
pub fn peek_picture_folder(directory: &Path) -> Option<PathBuf> {
    let connection = Connection::open_with_flags(
        directory.join("catalogue.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let kept: String = connection
        .query_row(
            "SELECT contents FROM settings WHERE key = ?",
            [PICTURE_FOLDER],
            |row| row.get(0),
        )
        .ok()?;
    let kept: String = serde_json::from_str(&kept).ok()?;
    Some(crate::locations::resolve(&kept))
}

/// Forgets the run's choice for a data folder, as a new start of the client would.
#[cfg(test)]
fn forget_pictures_choice(directory: &Path) {
    if let Ok(mut chosen) = PICTURES_IN_USE.lock() {
        chosen.get_or_insert_with(HashMap::new).remove(directory);
    }
}

/// Opens the pictures file beside the catalogue (or in the folder chosen for it) as the schema
/// `pictures`, where the catalogue's queries find its tables by name. The first connection of
/// the run decides the file; catalogues from before kept the pictures inside, and they move over
/// once, the catalogue file then shrinking; a file left behind by a move is removed.
fn attach_pictures(connection: &Connection, directory: &Path) -> Result<()> {
    let setting = |key: &str| -> Result<Option<String>> {
        let stored: Option<String> = connection
            .query_row(
                "SELECT contents FROM settings WHERE key = ?",
                [key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored.and_then(|text| serde_json::from_str(&text).ok()))
    };
    let mut chosen = PICTURES_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let chosen = chosen.get_or_insert_with(HashMap::new);
    let first = chosen.get(directory).is_none_or(|choice| !choice.opened);
    let (file, fell_back) = match chosen.get(directory) {
        Some(choice) => (choice.file.clone(), false),
        None => {
            // A chosen folder that isn't there now (a drive unplugged) falls back to the data
            // folder for this run.
            let wanted = setting(PICTURE_FOLDER)?.map(|kept| crate::locations::resolve(&kept));
            let folder = wanted
                .clone()
                .filter(|folder| folder.is_dir())
                .unwrap_or_else(|| directory.to_owned());
            let fell_back = wanted.is_some_and(|wanted| wanted != folder);
            (folder.join(PICTURES_FILE), fell_back)
        }
    };
    connection.execute("ATTACH DATABASE ?1 AS pictures", [file.to_string_lossy()])?;
    connection.execute_batch(
        "PRAGMA pictures.journal_mode = WAL;
        -- The write-ahead logs shrink back to 64 MB after a large write (a move, a long
        -- download) instead of keeping their largest size on disk.
        PRAGMA pictures.journal_size_limit = 67108864;
        PRAGMA main.journal_size_limit = 67108864;
        -- Downloaded pictures of printing faces, and when each was last shown, so a size
        -- limit removes the pictures shown longest ago first.
        CREATE TABLE IF NOT EXISTS pictures.image_cache (
            printing_id TEXT NOT NULL,
            face INTEGER NOT NULL,
            bytes BLOB NOT NULL,
            used INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (printing_id, face)
        );
        -- Printing faces' pictures in other languages than English; no bytes when Scryfall
        -- has none in that language, or only a low-resolution scan, so English is shown
        -- without asking again.
        CREATE TABLE IF NOT EXISTS pictures.localized_pictures (
            printing_id TEXT NOT NULL,
            face INTEGER NOT NULL,
            lang TEXT NOT NULL,
            bytes BLOB,
            used INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (printing_id, face, lang)
        );
        -- Pictures known only by their address, such as the stock GrabBag source's.
        CREATE TABLE IF NOT EXISTS pictures.picture_cache (
            address TEXT PRIMARY KEY,
            bytes BLOB NOT NULL,
            used INTEGER NOT NULL DEFAULT 0
        );",
    )?;
    if first {
        move_pictures_out(connection)?;
        if !fell_back {
            remove_left_behind(connection, &file, setting(PICTURES_LEFT_BEHIND)?)?;
        }
        // A catalogue moved: the copy left behind goes, once this one is in use.
        if let Some(old) = setting(CATALOGUE_LEFT_BEHIND)?.map(PathBuf::from) {
            let own = directory.join("catalogue.sqlite3");
            let removed = same_path(&old, &own)
                || [
                    old.clone(),
                    PathBuf::from(format!("{}-wal", old.display())),
                    PathBuf::from(format!("{}-shm", old.display())),
                ]
                .iter()
                .all(|path| !path.exists() || fs::remove_file(path).is_ok());
            if removed {
                connection.execute(
                    "DELETE FROM settings WHERE key = ?",
                    [CATALOGUE_LEFT_BEHIND],
                )?;
            }
        }
        chosen.insert(directory.to_owned(), PictureChoice { file, opened: true });
    }
    // Pictures in other languages kept before the client looked at their quality (0.2.0-rc.4
    // and earlier) may be low-resolution scans; they go once, with any an older version kept
    // in the catalogue file and moved here above, and come again only if sharp.
    let version: i64 =
        connection.query_row("PRAGMA pictures.user_version", [], |row| row.get(0))?;
    if version < 1 {
        connection.execute_batch(
            "DELETE FROM pictures.localized_pictures;
             PRAGMA pictures.user_version = 1;",
        )?;
    }
    Ok(())
}

/// After a move of the catalogue (`Store::move_catalogue`), at the first start in its new
/// folder: the copy made then is replaced by a fresh one of the catalogue left behind, which
/// the client went on using until this start (preferences changed, pictures saved by hand),
/// before anything opens it. The copy left behind is removed afterwards, as before. Once a
/// run; if the fresh copy can't be made, the one made at the move stays, and so does the copy
/// left behind.
fn take_moved_catalogue(directory: &Path) {
    static DONE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut done = DONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if done.iter().any(|seen| seen == directory) {
        return;
    }
    done.push(directory.to_owned());
    let file = directory.join("catalogue.sqlite3");
    if let Err(error) = take_moved_catalogue_into(&file) {
        eprintln!("The catalogue left behind couldn't be copied again: {error:#}");
        // It may hold changes this copy lacks: it stays, and is no longer removed.
        if let Ok(connection) = Connection::open(&file) {
            let _ = connection.execute(
                "DELETE FROM settings WHERE key IN (?, ?)",
                [CATALOGUE_LEFT_BEHIND, CATALOGUE_MOVE_PENDING],
            );
        }
    }
}

fn take_moved_catalogue_into(file: &Path) -> Result<()> {
    if !file.is_file() {
        return Ok(());
    }
    // The mark stays until the fresh copy is in place (the copy left behind has none) or the
    // copy failed, so a start cut off halfway copies again rather than removing the original.
    let old: Option<String> = {
        let connection = Connection::open(file)?;
        let pending = connection
            .query_row(
                "SELECT 1 FROM settings WHERE key = ?",
                [CATALOGUE_MOVE_PENDING],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !pending {
            return Ok(());
        }
        connection
            .query_row(
                "SELECT contents FROM settings WHERE key = ?",
                [CATALOGUE_LEFT_BEHIND],
                |row| row.get(0),
            )
            .optional()?
    };
    let old = old
        .map(|contents| serde_json::from_str::<String>(&contents))
        .transpose()?
        .map(PathBuf::from)
        .filter(|old| old.is_file() && !same_path(old, file));
    let Some(old) = old else {
        // Nothing to copy again.
        Connection::open(file)?.execute(
            "DELETE FROM settings WHERE key = ?",
            [CATALOGUE_MOVE_PENDING],
        )?;
        return Ok(());
    };
    let fresh = file.with_extension("sqlite3.moving");
    let _ = fs::remove_file(&fresh);
    Connection::open(&old)?.execute("VACUUM main INTO ?1", [fresh.to_string_lossy()])?;
    // The fresh copy notes the one left behind, which the start removes once it is in use.
    let copy = Connection::open(&fresh)?;
    copy.execute(
        "INSERT INTO settings (key, contents) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET contents = excluded.contents",
        [
            CATALOGUE_LEFT_BEHIND,
            &serde_json::to_string(&old.to_string_lossy())?,
        ],
    )?;
    copy.execute(
        "DELETE FROM settings WHERE key = ?",
        [CATALOGUE_MOVE_PENDING],
    )?;
    drop(copy);
    for stale in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{stale}", file.display()));
    }
    fs::rename(&fresh, file)?;
    Ok(())
}

/// Moves pictures kept in the catalogue file by earlier versions into the pictures file, once:
/// each table is copied and made safe in the pictures file before it leaves the catalogue, so
/// an interruption loses nothing, and a second client starting at the same moment finds the
/// work done. The catalogue then gives the space back.
fn move_pictures_out(connection: &Connection) -> Result<()> {
    let in_catalogue = |table: &str| -> Result<bool> {
        Ok(connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_master WHERE type = 'table' AND name = ?)",
            [table],
            |row| row.get(0),
        )?)
    };
    let has_used = |table: &str| -> Result<bool> {
        Ok(connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1, 'main') WHERE name = 'used')",
            [table],
            |row| row.get(0),
        )?)
    };
    let mut moved = false;
    for (table, columns) in [
        ("image_cache", "printing_id, face, bytes"),
        ("localized_pictures", "printing_id, face, lang, bytes"),
        ("picture_cache", "address, bytes"),
    ] {
        if !in_catalogue(table)? {
            continue;
        }
        // A large move may keep the files busy for a while; others wait for it.
        connection.busy_timeout(Duration::from_secs(120))?;
        let columns = if has_used(table)? {
            format!("{columns}, used")
        } else {
            columns.to_owned()
        };
        connection.execute_batch("BEGIN IMMEDIATE")?;
        let copied = (|| -> Result<()> {
            if in_catalogue(table)? {
                connection.execute_batch(&format!(
                    "INSERT OR IGNORE INTO pictures.{table} ({columns})
                         SELECT {columns} FROM main.{table};"
                ))?;
            }
            Ok(())
        })();
        match copied {
            Ok(()) => connection.execute_batch("COMMIT")?,
            Err(error) => {
                let _ = connection.execute_batch("ROLLBACK");
                return Err(error);
            }
        }
        // The copy is in the pictures file for good before the catalogue lets go of it.
        connection.execute_batch(&format!(
            "PRAGMA pictures.wal_checkpoint(FULL);
             DROP TABLE IF EXISTS main.{table};"
        ))?;
        moved = true;
    }
    if moved {
        // The catalogue file gives back the pictures' space, and both write-ahead logs are
        // folded in and emptied; failing only leaves the files larger for now.
        let _ = connection.execute_batch(
            "VACUUM main;
             PRAGMA main.wal_checkpoint(TRUNCATE);
             PRAGMA pictures.wal_checkpoint(TRUNCATE);",
        );
    }
    connection.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

/// Removes the pictures file a move left behind, now that the run uses `file`; the same file
/// (by its resolved path) is never removed. Kept noted while it can't be removed yet.
fn remove_left_behind(connection: &Connection, file: &Path, old: Option<String>) -> Result<()> {
    let Some(old) = old.map(PathBuf::from) else {
        return Ok(());
    };
    if same_path(&old, file) {
        connection.execute("DELETE FROM settings WHERE key = ?", [PICTURES_LEFT_BEHIND])?;
        return Ok(());
    }
    // Pictures fetched between the move and this start went to the old file: they come over
    // first. Failing only loses those few.
    if old.exists()
        && connection
            .execute("ATTACH DATABASE ?1 AS left_behind", [old.to_string_lossy()])
            .is_ok()
    {
        let _ = connection.execute_batch(
            "INSERT OR IGNORE INTO pictures.image_cache SELECT * FROM left_behind.image_cache;
             INSERT OR IGNORE INTO pictures.localized_pictures
                 SELECT * FROM left_behind.localized_pictures;
             INSERT OR IGNORE INTO pictures.picture_cache SELECT * FROM left_behind.picture_cache;",
        );
        let _ = connection.execute_batch("DETACH DATABASE left_behind");
    }
    let removed = [
        old.clone(),
        PathBuf::from(format!("{}-wal", old.display())),
        PathBuf::from(format!("{}-shm", old.display())),
    ]
    .iter()
    .all(|path| !path.exists() || fs::remove_file(path).is_ok());
    if removed {
        connection.execute("DELETE FROM settings WHERE key = ?", [PICTURES_LEFT_BEHIND])?;
    }
    Ok(())
}

/// A resolved Windows path as people write it: `D:\\Stuff` rather than the verbatim
/// `\\\\?\\D:\\Stuff` that resolving gives; a share's verbatim form stays as it is.
fn plain_path(path: PathBuf) -> PathBuf {
    crate::locations::plain(path)
}

/// Whether two paths name the same file or folder, as resolved paths when both exist.
fn same_path(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether a folder is on another computer: a Windows share (`\\server\share`, also in its
/// `\\?\UNC\` form) or a drive letter mapped to one. On Linux and macOS a mounted share
/// looks local, and the hover text warns instead.
fn is_network_folder(folder: &Path) -> bool {
    let text = folder.to_string_lossy().replace('/', "\\");
    if text.starts_with(r"\\?\UNC\") {
        return true;
    }
    if text.starts_with(r"\\") && !text.starts_with(r"\\?\") {
        return true;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_REMOTE: u32 = 4;
        let local = text.trim_start_matches(r"\\?\");
        if let Some(letter) = local.get(..2).filter(|drive| drive.ends_with(':')) {
            let root: Vec<u16> = format!("{letter}\\")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
            return unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE;
        }
    }
    false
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

fn is_set_icon_link(link: &str) -> bool {
    link.parse::<ureq::http::Uri>()
        .is_ok_and(|uri| uri.scheme_str() == Some("https") && uri.host() == Some(SET_ICON_HOST))
}

/// Downloads a set symbol, an SVG, from Scryfall's symbol host.
pub fn fetch_set_icon(link: &str) -> Result<Vec<u8>> {
    ensure!(
        is_set_icon_link(link),
        "set symbols are only fetched over HTTPS from {SET_ICON_HOST}"
    );
    let response = http(Duration::from_secs(20), true)
        .get(link)
        .header("Accept", "image/svg+xml")
        .call()
        .context("downloading a set symbol")?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take((MAX_SET_ICON_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_SET_ICON_BYTES,
        "the set symbol is too large"
    );
    ensure!(
        String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).contains("<svg"),
        "the set symbol is not an SVG"
    );
    Ok(bytes)
}

/// Where card pictures come from, as the stock client's download sources offer them:
/// Scryfall in three sizes, Wizards' Gatherer, or an address pattern of the player's own.
/// XMage's Star Wars set and Arena tutorial cards always come from the stock GrabBag source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PictureSource {
    /// Scryfall's normal size, 488 pixels wide: good quality (about 10 GB for every card).
    ScryfallNormal,
    /// Scryfall's large size, 672 pixels wide: high quality (about 15 GB). The default, so
    /// cards shown large (the inspector, the picture beside card text, a big screen) read
    /// sharply.
    #[default]
    ScryfallLarge,
    /// Scryfall's small size, 146 pixels wide: small files, text hard to read (about 1.5 GB).
    ScryfallSmall,
    /// Wizards' Gatherer, by the printing's multiverse ID: low quality, cards only.
    Gatherer,
    /// The stock GrabBag source: XMage's Star Wars set and Arena tutorial cards, on imgur.
    GrabBag,
    /// An address with `{set}`, `{number}`, `{name}` and `{id}` (Scryfall's printing ID) in it.
    Custom(String),
}

impl PictureSource {
    /// The sources in the stock dialog's order, with the address pattern last.
    pub fn all(pattern: &str) -> [Self; 6] {
        [
            Self::Gatherer,
            Self::ScryfallLarge,
            Self::ScryfallNormal,
            Self::ScryfallSmall,
            Self::GrabBag,
            Self::Custom(pattern.to_owned()),
        ]
    }

    /// The stock dialog's words for each source.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Gatherer => "1. wizards.com - low quality, cards only",
            Self::ScryfallLarge => "2a. scryfall.com - BIG: high quality (~15 GB)",
            Self::ScryfallNormal => "2b. scryfall.com - normal: good quality (~10 GB)",
            Self::ScryfallSmall => {
                "2c. scryfall.com - small: low quality, unreadable text (~1.5 GB)"
            }
            Self::GrabBag => "3. GrabBag - unofficial STAR WARS + Arena Tutorial cards",
            Self::Custom(_) => "4. Your own address, with {set}, {number}, {name} or {id}",
        }
    }

    /// The stock sources' average picture size in kB, for the dialog's estimate.
    pub fn average_kb(&self) -> f32 {
        match self {
            Self::Gatherer => 60.0,
            Self::ScryfallLarge => 140.0,
            Self::ScryfallNormal | Self::Custom(_) => 92.0,
            Self::ScryfallSmall => 14.0,
            Self::GrabBag => 74.8,
        }
    }

    pub fn gives_cards(&self) -> bool {
        true
    }

    /// Scryfall's sources, the ones that offer pictures in other languages. (The stock client
    /// offers languages for wizards.com too, by Gatherer's language pages, which are gone.)
    pub fn is_scryfall(&self) -> bool {
        matches!(
            self,
            Self::ScryfallLarge | Self::ScryfallNormal | Self::ScryfallSmall
        )
    }

    /// wizards.com has no tokens.
    pub fn gives_tokens(&self) -> bool {
        !matches!(self, Self::Gatherer)
    }

    /// Whether the source offers a set, as the stock sources list theirs.
    pub fn supports(&self, set: &XmageSet) -> bool {
        match self {
            Self::Gatherer => set.wizards,
            Self::ScryfallLarge | Self::ScryfallNormal | Self::ScryfallSmall => set.scryfall,
            Self::GrabBag => set.grabbag,
            Self::Custom(_) => true,
        }
    }

    /// Whether the source has this picture: Scryfall's own, Gatherer's by multiverse ID, the
    /// GrabBag ones, or anything for an address pattern.
    pub fn provides(&self, art: &CardArt) -> bool {
        let scryfall = art
            .link
            .as_deref()
            .is_some_and(|link| link.contains(CARD_IMAGE_HOST));
        match self {
            Self::ScryfallLarge | Self::ScryfallNormal | Self::ScryfallSmall => scryfall,
            Self::Gatherer => art.facts.multiverse_id.is_some(),
            Self::GrabBag => art.printing.is_none() && !scryfall,
            Self::Custom(_) => art.printing.is_some(),
        }
    }
}

/// Hosts the picture sources fetch from, besides Scryfall's: Gatherer and where it redirects
/// to, and imgur for the GrabBag pictures.
const PICTURE_HOSTS: [&str; 4] = [
    "backs.scryfall.io",
    "gatherer.wizards.com",
    "gatherer-static.wizards.com",
    "i.imgur.com",
];

/// The address to fetch a printing face's picture from with this source: Scryfall's link in
/// another size, Gatherer's by multiverse ID, or the player's pattern filled in. None when the
/// source has no picture for it.
pub fn picture_address(
    source: &PictureSource,
    scryfall_link: Option<&str>,
    printing: &PictureFacts,
) -> Option<String> {
    match source {
        PictureSource::ScryfallNormal => scryfall_link.map(str::to_owned),
        PictureSource::ScryfallLarge => {
            scryfall_link.map(|link| link.replacen("/normal/", "/large/", 1))
        }
        PictureSource::ScryfallSmall => {
            scryfall_link.map(|link| link.replacen("/normal/", "/small/", 1))
        }
        PictureSource::GrabBag => None,
        PictureSource::Gatherer => printing.multiverse_id.map(|id| {
            format!("https://gatherer.wizards.com/Handlers/Image.ashx?multiverseid={id}&type=card")
        }),
        PictureSource::Custom(pattern) => {
            let address = pattern
                .replace("{set}", &url_encode(&printing.set))
                .replace("{number}", &url_encode(&printing.number))
                .replace("{name}", &url_encode(&printing.name))
                .replace("{id}", &url_encode(&printing.id));
            address
                .parse::<ureq::http::Uri>()
                .is_ok_and(|uri| matches!(uri.scheme_str(), Some("http" | "https")))
                .then_some(address)
        }
    }
}

/// Text made safe for a web address: letters, digits and `-_.~` as they are, the rest as
/// `%XX` bytes.
fn url_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// What a picture address may be built from.
#[derive(Clone, Debug, Default)]
pub struct PictureFacts {
    pub id: String,
    pub set: String,
    pub number: String,
    pub name: String,
    pub multiverse_id: Option<u32>,
    pub token: bool,
}

/// Downloads one card picture. Scryfall's image host, Gatherer and imgur are always allowed;
/// `any_host` allows the host of an address the player typed.
pub fn fetch_picture(link: &str, any_host: bool) -> std::result::Result<Vec<u8>, ImageFetchError> {
    let allowed = link.parse::<ureq::http::Uri>().is_ok_and(|uri| {
        let https = uri.scheme_str() == Some("https");
        let host = uri.host().unwrap_or_default();
        (https
            && (host == CARD_IMAGE_HOST || host == CARD_API_HOST || PICTURE_HOSTS.contains(&host)))
            || (any_host && matches!(uri.scheme_str(), Some("http" | "https")))
    });
    if !allowed {
        return Err(ImageFetchError::Failed(anyhow!(
            "card pictures are fetched over HTTPS from Scryfall, Gatherer or imgur, or from \
             your own address"
        )));
    }
    fetch_image_bytes(link, !any_host)
}

/// Whether a picture's address is on Scryfall's file hosts (`*.scryfall.io`), which Scryfall
/// keeps free of the rate limits of its API: pictures from there need no pause between them
/// and may come several at once.
pub fn is_unlimited_picture_host(link: &str) -> bool {
    link.parse::<ureq::http::Uri>().is_ok_and(|uri| {
        uri.scheme_str() == Some("https")
            && uri
                .host()
                .is_some_and(|host| host == "scryfall.io" || host.ends_with(".scryfall.io"))
    })
}

/// The connections pictures are fetched over, kept open from one picture to the next: a new
/// connection for each picture spent most of its time on the TLS handshake.
fn picture_agent(https_only: bool) -> &'static ureq::Agent {
    static HTTPS: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    static ANY: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let slot = if https_only { &HTTPS } else { &ANY };
    // Room for every download worker's connection to stay open between pictures (ureq keeps
    // three a host unless told otherwise).
    slot.get_or_init(|| {
        ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .user_agent(concat!("xmage-rust/", env!("CARGO_PKG_VERSION")))
                .timeout_global(Some(Duration::from_secs(30)))
                .timeout_connect(Some(Duration::from_secs(10)))
                .https_only(https_only)
                .max_idle_connections(16)
                .max_idle_connections_per_host(8)
                .build(),
        )
    })
}

/// The page an imgur picture belongs to, which the stock GrabBag source sends as the Referer
/// ("imgur require page referer to download image", `GrabbagImageSource.getHttpRequestHeaders`):
/// `https://imgur.com/<id>` for `https://i.imgur.com/<id>.<ext>`.
fn imgur_referer(link: &str) -> Option<String> {
    let id: String = link
        .strip_prefix("https://i.imgur.com/")?
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!id.is_empty()).then(|| format!("https://imgur.com/{id}"))
}

fn fetch_image_bytes(
    link: &str,
    https_only: bool,
) -> std::result::Result<Vec<u8>, ImageFetchError> {
    let mut request = picture_agent(https_only)
        .get(link)
        .header("Accept", "image/*");
    if let Some(referer) = imgur_referer(link) {
        request = request.header("Referer", referer);
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(error) => return Err(fetch_failure(error, "downloading a card image")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = response
        .into_body()
        .into_reader()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
    {
        return Err(ImageFetchError::Broken {
            error: anyhow::Error::new(error).context("reading a card image"),
            read: true,
        });
    }
    let checked = (|| {
        ensure!(
            bytes.len() <= MAX_IMAGE_BYTES,
            "the card image exceeds 12 MiB"
        );
        decode_image(&bytes).map(|_| ())
    })();
    match checked {
        Ok(()) => Ok(bytes),
        Err(error) => Err(ImageFetchError::Broken { error, read: false }),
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
