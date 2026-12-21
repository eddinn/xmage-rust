//! Pictures from a stock XMage client's picture folder (`mage-client/plugins/images`), read
//! only: the client finds a card's picture there before downloading it, and never writes there.
//! The stock client keeps each set's pictures in a folder of the set's code and, with "Store
//! images in zip files" (its default), in `SET.zip` holding `SET/…`; tokens of the token list
//! in `TOK/SET/` and `TOK.zip`. A picture is named `Name[ N][.number].full.jpg`: the art variant
//! after a space, the collector number where a set has several arts of the card
//! (`CardImageUtils`). Names are matched without regard to case, as Windows finds files.
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

/// The stock picture folder in use, when one is chosen.
static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Where a picture is: a file in a set's folder, or an entry of a set's zip.
#[derive(Clone, Debug)]
enum Entry {
    Loose(PathBuf),
    Zipped {
        /// The entry's name as the zip has it.
        name: String,
        method: u16,
        stored: u64,
        /// Where the entry's local header is.
        offset: u64,
    },
}

/// A set folder's files or a zip's entries, by their names in lower case.
type Index = HashMap<String, Entry>;

/// A folder's or zip's index with what it was read from: the stock client adds pictures as it
/// downloads, and an index from before that is read again. Checked at most every few seconds,
/// as the download dialog looks up every card in turn; a folder is listed again then.
struct Indexed {
    checked: Instant,
    length: u64,
    changed: Option<SystemTime>,
    index: Option<Arc<Index>>,
}

static INDEXES: Mutex<Option<HashMap<PathBuf, Indexed>>> = Mutex::new(None);
pub(crate) const RECHECK: Duration = Duration::from_secs(3);

/// The setting naming the stock picture folder.
pub const SETTING: &str = "stock-picture-folder";

/// Uses this stock picture folder from now on, or none.
pub fn set_folder(folder: Option<PathBuf>) {
    *FOLDER.write().unwrap_or_else(PoisonError::into_inner) = folder;
    *INDEXES.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// The stock picture folder in a folder the player chose: the folder itself when it holds
/// set zips or folders, else the picture folder of an XMage installation in it.
pub fn picture_folder_in(chosen: &Path) -> Option<PathBuf> {
    [
        chosen.to_path_buf(),
        chosen.join("plugins/images"),
        chosen.join("mage-client/plugins/images"),
        chosen.join("xmage/mage-client/plugins/images"),
    ]
    .into_iter()
    .find(|folder| looks_like_pictures(folder))
}

/// Whether a folder holds stock pictures: a token zip or folder, or a set zip.
fn looks_like_pictures(folder: &Path) -> bool {
    folder.join("TOK.zip").is_file()
        || folder.join("TOK").is_dir()
        || std::fs::read_dir(folder).is_ok_and(|entries| {
            entries.flatten().take(200).any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
            })
        })
}

/// A card's or token's picture from the stock folder, when it has one. `variant` is XMage's
/// image number, `number` the collector number (empty for a token of the token list).
pub fn find(set: &str, number: &str, name: &str, token: bool, variant: usize) -> Option<Vec<u8>> {
    let (source, entry) = locate(set, number, name, token, variant)?;
    match entry {
        Entry::Loose(path) => std::fs::read(path).ok(),
        Entry::Zipped {
            name,
            method,
            stored,
            offset,
        } => from_zip(&source, &name, method, stored, offset),
    }
}

/// The stock client's card back, `default/cardback.jpg` in its picture folder, which it
/// downloads for face-down cards (`DirectLinksForDownload`), when a stock folder is in use and
/// has one.
pub fn card_back() -> Option<Vec<u8>> {
    let folder = FOLDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    std::fs::read(folder.join("default").join("cardback.jpg")).ok()
}

/// Whether the stock folder has a card's or token's picture, without reading it.
pub fn has(set: &str, number: &str, name: &str, token: bool, variant: usize) -> bool {
    locate(set, number, name, token, variant).is_some()
}

/// Whether a stock folder is in use.
pub fn in_use() -> bool {
    FOLDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
}

/// The picture's folder or zip and its entry there.
fn locate(
    set: &str,
    number: &str,
    name: &str,
    token: bool,
    variant: usize,
) -> Option<(PathBuf, Entry)> {
    let folder = FOLDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    // The set code comes from the server and names a folder and a zip: only a plain code
    // (letters, digits, `-` and `_`) is looked up, so a server can't point the lookup at
    // `..`, an absolute path or a network share.
    if !plain_set_code(set) || name.is_empty() {
        return None;
    }
    let set = match set.to_uppercase().as_str() {
        // Windows can't make a folder named CON.
        "CON" => "COX".to_owned(),
        other => other.to_owned(),
    };
    let name = file_name(if token {
        name.trim_end_matches(" Token").trim_end_matches(" token")
    } else {
        name
    });
    let variant = if variant > 0 {
        format!(" {variant}")
    } else {
        String::new()
    };
    let number = number.replace(['*', '★'], "star");
    // With the collector number first, as a set with several arts names them; without it next.
    let mut names = Vec::new();
    if !number.is_empty() {
        names.push(format!("{name}{variant}.{number}.full.jpg").to_lowercase());
    }
    names.push(format!("{name}{variant}.full.jpg").to_lowercase());
    // A token of the token list is under TOK; cards, and tokens of cards (with a number), under
    // their set, with the other place tried after for a token.
    let prefix = format!("{}/", set.to_lowercase());
    let own = [
        (folder.join(&set), String::new()),
        (folder.join(format!("{set}.zip")), prefix.clone()),
    ];
    let listed = [
        (folder.join("TOK").join(&set), String::new()),
        (folder.join("TOK.zip"), prefix),
    ];
    let places: Vec<(PathBuf, String)> = match (token, number.is_empty()) {
        (false, _) => own.into_iter().collect(),
        (true, true) => listed.into_iter().chain(own).collect(),
        (true, false) => own.into_iter().chain(listed).collect(),
    };
    let indexes: Vec<(PathBuf, String, Arc<Index>)> = places
        .into_iter()
        .filter_map(|(path, prefix)| {
            let index = index_of(&path)?;
            Some((path, prefix, index))
        })
        .collect();
    names.iter().find_map(|file| {
        indexes.iter().find_map(|(path, prefix, index)| {
            let entry = index.get(&format!("{prefix}{file}"))?;
            Some((path.clone(), entry.clone()))
        })
    })
}

/// Whether a set code is one XMage could name a picture folder with: 1 to 16 ASCII letters,
/// digits, `-` or `_` (XMage's codes are such as M10, PLST and DD3_DVD).
fn plain_set_code(set: &str) -> bool {
    (1..=16).contains(&set.len())
        && set
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// A stock client's file name for a card name, without the characters Windows refuses
/// (`CardImageUtils.prepareCardNameForFile`).
fn file_name(name: &str) -> String {
    name.replace("//", "-")
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect()
}

/// A set folder's or zip's index, read again when it changed (none when it isn't there or
/// can't be read). It is read outside the lock, so a large zip doesn't hold up other lookups.
fn index_of(path: &Path) -> Option<Arc<Index>> {
    let lock = || INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = lock().get_or_insert_with(HashMap::new).get(path)
        && kept.checked.elapsed() < RECHECK
    {
        return kept.index.clone();
    }
    let metadata = std::fs::metadata(path).ok();
    let length = metadata.as_ref().map_or(0, std::fs::Metadata::len);
    let changed = metadata
        .as_ref()
        .and_then(|metadata| metadata.modified().ok());
    // A zip is read again when its length or change time moved. A set folder's few hundred
    // names are listed again each time: Windows can be slow to update a folder's change time
    // when the stock client saves a picture into it.
    let folder = metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
    if let Some(kept) = lock().get_or_insert_with(HashMap::new).get_mut(path)
        && !folder
        && kept.length == length
        && kept.changed == changed
    {
        kept.checked = Instant::now();
        return kept.index.clone();
    }
    let index = metadata
        .and_then(|metadata| {
            if metadata.is_dir() {
                Some(folder_index(path))
            } else if metadata.is_file() {
                zip_index(path, length)
            } else {
                None
            }
        })
        .map(Arc::new);
    lock().get_or_insert_with(HashMap::new).insert(
        path.to_owned(),
        Indexed {
            checked: Instant::now(),
            length,
            changed,
            index: index.clone(),
        },
    );
    index
}

/// A set folder's files.
fn folder_index(folder: &Path) -> Index {
    std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_dir()))
                .filter_map(|entry| {
                    let name = entry.file_name().to_str()?.to_lowercase();
                    Some((name, Entry::Loose(entry.path())))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A zip's entry, read through its index.
fn from_zip(zip: &Path, entry: &str, method: u16, stored: u64, offset: u64) -> Option<Vec<u8>> {
    // A picture is a few hundred kilobytes; anything past 32 MiB is no picture.
    const MOST: u64 = 32 * 1024 * 1024;
    if stored > MOST {
        return None;
    }
    let mut file = File::open(zip).ok()?;
    let mut header = [0_u8; 30];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut header).ok()?;
    if header[0..4] != [0x50, 0x4b, 0x03, 0x04] {
        return None;
    }
    // The entry's own name must be there, so a zip changed since its index was read gives
    // nothing rather than another card's picture.
    let name_length = usize::from(u16::from_le_bytes([header[26], header[27]]));
    let mut name = vec![0; name_length];
    file.read_exact(&mut name).ok()?;
    if name != entry.as_bytes() {
        return None;
    }
    let extra = u16::from_le_bytes([header[28], header[29]]);
    file.seek(SeekFrom::Current(i64::from(extra))).ok()?;
    let mut data = vec![0; usize::try_from(stored).ok()?];
    file.read_exact(&mut data).ok()?;
    match method {
        0 => Some(data),
        8 => {
            let mut bytes = Vec::new();
            flate2::read::DeflateDecoder::new(data.as_slice())
                .take(MOST)
                .read_to_end(&mut bytes)
                .ok()?;
            Some(bytes)
        }
        _ => None,
    }
}

/// A zip's central directory as an index of its entries.
fn zip_index(zip: &Path, length: u64) -> Option<Index> {
    let mut file = File::open(zip).ok()?;
    // The end record sits in the last 64 KiB and a bit (its comment is at most 64 KiB).
    let tail_length = length.min(65_557);
    let mut tail = vec![0; usize::try_from(tail_length).ok()?];
    file.seek(SeekFrom::Start(length - tail_length)).ok()?;
    file.read_exact(&mut tail).ok()?;
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&at| tail[at..at + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let entries = u16::from_le_bytes([tail[end + 10], tail[end + 11]]);
    let size = u32::from_le_bytes(tail[end + 12..end + 16].try_into().ok()?);
    let start = u32::from_le_bytes(tail[end + 16..end + 20].try_into().ok()?);
    // A damaged zip's numbers must not ask for more than the file holds.
    let end_at = length - tail_length + end as u64;
    if u64::from(start) + u64::from(size) > end_at {
        return None;
    }
    let mut directory = vec![0; usize::try_from(size).ok()?];
    file.seek(SeekFrom::Start(u64::from(start))).ok()?;
    file.read_exact(&mut directory).ok()?;
    let mut index = HashMap::with_capacity(usize::from(entries).min(directory.len() / 46));
    let mut at = 0;
    while at + 46 <= directory.len() && directory[at..at + 4] == [0x50, 0x4b, 0x01, 0x02] {
        let read16 = |from: usize| u16::from_le_bytes([directory[from], directory[from + 1]]);
        let read32 = |from: usize| {
            u32::from_le_bytes([
                directory[from],
                directory[from + 1],
                directory[from + 2],
                directory[from + 3],
            ])
        };
        let method = read16(at + 10);
        let stored = read32(at + 20);
        let name_length = usize::from(read16(at + 28));
        let extra_length = usize::from(read16(at + 30));
        let comment_length = usize::from(read16(at + 32));
        let offset = read32(at + 42);
        let name_end = at + 46 + name_length;
        if name_end > directory.len() {
            break;
        }
        let name = String::from_utf8_lossy(&directory[at + 46..name_end]).into_owned();
        index.insert(
            name.to_lowercase(),
            Entry::Zipped {
                name,
                method,
                stored: u64::from(stored),
                offset: u64::from(offset),
            },
        );
        at = name_end + extra_length + comment_length;
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A zip as the stock client writes them: entries stored, not compressed.
    fn stored_zip(path: &Path, entries: &[(&str, &[u8])]) -> std::io::Result<()> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = u32::try_from(out.len()).unwrap();
            let crc = {
                let mut crc = flate2::Crc::new();
                crc.update(data);
                crc.sum()
            };
            let size = u32::try_from(data.len()).unwrap();
            let name_length = u16::try_from(name.len()).unwrap();
            out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&name_length.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&name_length.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let start = u32::try_from(out.len()).unwrap();
        let count = u16::try_from(entries.len()).unwrap();
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&u32::try_from(central.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        File::create(path)?.write_all(&out)
    }

    #[test]
    fn only_plain_set_codes_name_a_folder() {
        for set in ["M10", "zzt", "PLST", "DD3_DVD", "UGL-2"] {
            assert!(plain_set_code(set), "{set}");
        }
        for set in [
            "",
            "..",
            "../..",
            "M10/..",
            "..\\..",
            "C:",
            "C:\\Windows",
            "/etc",
            "\\\\host\\share",
            "M10 ",
            "ZZTZZTZZTZZTZZTZZ",
            "Ä10",
        ] {
            assert!(!plain_set_code(set), "{set}");
        }
    }

    #[test]
    fn pictures_are_found_as_the_stock_client_names_them() -> std::io::Result<()> {
        // Names no other test uses, as the folder is the whole program's while this runs.
        let folder = tempfile::tempdir()?;
        stored_zip(
            &folder.path().join("ZZT.zip"),
            &[
                ("ZZT/Testing Ruins.309.full.jpg", b"ruins 309"),
                ("ZZT/Testing Bolt.full.jpg", b"bolt"),
            ],
        )?;
        stored_zip(
            &folder.path().join("TOK.zip"),
            &[
                ("ZZT/Testing Ewok.full.jpg", b"ewok"),
                ("ZZT/Testing Soldier 2.full.jpg", b"soldier 2"),
            ],
        )?;
        std::fs::create_dir_all(folder.path().join("COX"))?;
        std::fs::write(
            folder.path().join("COX/Testfire - Testice.full.jpg"),
            b"loose",
        )?;
        assert_eq!(
            picture_folder_in(folder.path()).as_deref(),
            Some(folder.path())
        );
        set_folder(Some(folder.path().to_owned()));
        let found = |set, number, name, token, variant| find(set, number, name, token, variant);
        assert_eq!(
            found("zzt", "309", "Testing Ruins", false, 0).as_deref(),
            Some(&b"ruins 309"[..])
        );
        assert_eq!(
            found("ZZT", "117", "Testing Bolt", false, 0).as_deref(),
            Some(&b"bolt"[..]),
            "without the number when the set has one art"
        );
        assert_eq!(
            found("ZZT", "", "Testing Ewok Token", true, 0).as_deref(),
            Some(&b"ewok"[..])
        );
        assert_eq!(
            found("ZZT", "", "testing soldier", true, 2).as_deref(),
            Some(&b"soldier 2"[..]),
            "the picture index's lower-case names, the image number after a space"
        );
        assert_eq!(found("ZZT", "", "Testing Soldier", true, 1), None);
        assert_eq!(
            found("CON", "1", "Testfire // Testice", false, 0).as_deref(),
            Some(&b"loose"[..]),
            "a loose file, CON kept as COX"
        );
        assert!(has("ZZT", "309", "Testing Ruins", false, 0));
        assert!(!has("ZZT", "1", "Not There", false, 0));
        set_folder(None);
        assert_eq!(
            found("ZZT", "309", "Testing Ruins", false, 0),
            None,
            "none chosen"
        );
        Ok(())
    }

    #[test]
    fn a_damaged_zip_gives_nothing() -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        let zip = folder.path().join("BAD.zip");
        // An end record claiming a 4 GiB directory in a file of a few bytes.
        let mut bytes = b"junk".to_vec();
        bytes.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        bytes.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);
        std::fs::write(&zip, &bytes)?;
        assert!(zip_index(&zip, bytes.len() as u64).is_none());
        std::fs::write(&zip, b"PK")?;
        assert!(zip_index(&zip, 2).is_none());
        Ok(())
    }

    /// Against a real stock picture folder: `XMAGE_STOCK_PICTURES=… cargo test -- --ignored`.
    #[test]
    #[ignore = "needs a stock XMage picture folder"]
    fn a_real_stock_folder_is_read() {
        let Some(chosen) = std::env::var_os("XMAGE_STOCK_PICTURES") else {
            return;
        };
        let folder = picture_folder_in(Path::new(&chosen)).expect("a stock picture folder");
        set_folder(Some(folder));
        for (set, number, name, token) in [
            ("M10", "146", "Lightning Bolt", false),
            ("APC", "128", "Fire // Ice", false),
            ("KHM", "398", "Forest", false),
            ("SWS", "", "Ewok", true),
            ("2XM", "309", "Academy Ruins", false),
        ] {
            let bytes = find(set, number, name, token, 0)
                .unwrap_or_else(|| panic!("{set} {number} {name}"));
            assert!(
                crate::catalogue::decode_image(&bytes).is_ok(),
                "{name} is a picture"
            );
        }
        // As the picture index names tokens, emblems and dungeons: lower case, image number.
        for (set, name, variant) in [
            ("40K", "astartes warrior", 1),
            ("AFR", "lost mine of phandelver", 0),
            ("MH3", "emblem tamiyo", 0),
        ] {
            assert!(has(set, "", name, true, variant), "{set} {name}");
        }
        let started = Instant::now();
        for round in 0..20_000 {
            let _ = has("M10", &round.to_string(), "Not A Card", false, 0);
            let _ = has("SWS", "", "not a token", true, round % 3);
        }
        eprintln!("40,000 lookups took {:?}", started.elapsed());
        set_folder(None);
    }
}
