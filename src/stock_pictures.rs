//! Pictures from a stock XMage client's picture folder (`mage-client/plugins/images`), read
//! only: the client finds a card's picture there before downloading it, and never writes there.
//! The stock client keeps each set's pictures in a folder of the set's code and, with "Store
//! images in zip files" (its default), in `SET.zip` holding `SET/…`; tokens without a number in
//! `TOK` and `TOK.zip`. A picture is named `Name[ N][.number].full.jpg`: the art variant after a
//! space, the collector number where a set has several arts of the card (`CardImageUtils`).
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// The stock picture folder in use, when one is chosen.
static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Each zip's entries by name, read once: (method, size stored, local header's offset).
type ZipIndex = HashMap<String, (u16, u64, u64)>;
/// Kept with the zip's length and change time: the stock client adds to its zips as it
/// downloads, and an index of the zip before that is read again.
type Indexed = (u64, Option<std::time::SystemTime>, Option<Arc<ZipIndex>>);
static ZIPS: Mutex<Option<HashMap<PathBuf, Indexed>>> = Mutex::new(None);

/// The setting naming the stock picture folder.
pub const SETTING: &str = "stock-picture-folder";

/// Uses this stock picture folder from now on, or none.
pub fn set_folder(folder: Option<PathBuf>) {
    *FOLDER.write().unwrap_or_else(PoisonError::into_inner) = folder;
    *ZIPS.lock().unwrap_or_else(PoisonError::into_inner) = None;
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

/// A card's or token's picture from the stock folder, when it has one.
pub fn find(set: &str, number: &str, name: &str, token: bool, variant: usize) -> Option<Vec<u8>> {
    match locate(set, number, name, token, variant)? {
        Found::Loose(path) => std::fs::read(path).ok(),
        Found::Zipped(zip, entry) => from_zip(&zip, &entry),
    }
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

/// Where a picture is in the stock folder.
enum Found {
    Loose(PathBuf),
    Zipped(PathBuf, String),
}

fn locate(set: &str, number: &str, name: &str, token: bool, variant: usize) -> Option<Found> {
    let folder = FOLDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    if set.is_empty() || name.is_empty() {
        return None;
    }
    let set = match set.to_uppercase().as_str() {
        // Windows can't make a folder named CON.
        "CON" => "COX".to_owned(),
        other => other.to_owned(),
    };
    let name = file_name(if token {
        name.trim_end_matches(" Token")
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
        names.push(format!("{name}{variant}.{number}.full.jpg"));
    }
    names.push(format!("{name}{variant}.full.jpg"));
    // Tokens without a number are under TOK; the rest, tokens of cards too, under their set.
    let top = if token && number.is_empty() {
        "TOK"
    } else {
        set.as_str()
    };
    for file in &names {
        let loose = if top == set {
            folder.join(&set).join(file)
        } else {
            folder.join(top).join(&set).join(file)
        };
        if loose.is_file() {
            return Some(Found::Loose(loose));
        }
        let zip = folder.join(format!("{top}.zip"));
        let entry = format!("{set}/{file}");
        if zip_index(&zip).is_some_and(|index| index.contains_key(&entry)) {
            return Some(Found::Zipped(zip, entry));
        }
    }
    None
}

/// A stock client's file name for a card name, without the characters Windows refuses
/// (`CardImageUtils.prepareCardNameForFile`).
fn file_name(name: &str) -> String {
    name.replace("//", "-")
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect()
}

/// A zip's index, read once (none when the zip isn't there or can't be read).
fn zip_index(zip: &Path) -> Option<Arc<ZipIndex>> {
    let (length, changed) = match std::fs::metadata(zip) {
        Ok(metadata) => (metadata.len(), metadata.modified().ok()),
        Err(_) => (0, None),
    };
    let mut zips = ZIPS.lock().unwrap_or_else(PoisonError::into_inner);
    let zips = zips.get_or_insert_with(HashMap::new);
    match zips.get(zip) {
        Some((kept_length, kept_changed, index))
            if *kept_length == length && *kept_changed == changed =>
        {
            index.clone()
        }
        _ => {
            let index = (length > 0)
                .then(|| read_index(zip).map(Arc::new))
                .flatten();
            zips.insert(zip.to_owned(), (length, changed, index.clone()));
            index
        }
    }
}

/// An entry of a zip, read through its index.
fn from_zip(zip: &Path, entry: &str) -> Option<Vec<u8>> {
    let index = zip_index(zip)?;
    let &(method, stored, offset) = index.get(entry)?;
    let mut file = File::open(zip).ok()?;
    let mut header = [0_u8; 30];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut header).ok()?;
    if u32::from_le_bytes(header[0..4].try_into().ok()?) != 0x0403_4b50 {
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
    // A picture is a few hundred kilobytes; anything past 32 MiB is no picture.
    if stored > 32 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![0; usize::try_from(stored).ok()?];
    file.read_exact(&mut data).ok()?;
    match method {
        0 => Some(data),
        8 => {
            let mut bytes = Vec::new();
            flate2::read::DeflateDecoder::new(data.as_slice())
                .take(32 * 1024 * 1024)
                .read_to_end(&mut bytes)
                .ok()?;
            Some(bytes)
        }
        _ => None,
    }
}

/// A zip's central directory as an index of its entries.
fn read_index(zip: &Path) -> Option<ZipIndex> {
    let mut file = File::open(zip).ok()?;
    let length = file.metadata().ok()?.len();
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
    let mut directory = vec![0; usize::try_from(size).ok()?];
    file.seek(SeekFrom::Start(u64::from(start))).ok()?;
    file.read_exact(&mut directory).ok()?;
    let mut index = HashMap::with_capacity(usize::from(entries));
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
        index.insert(name, (method, u64::from(stored), u64::from(offset)));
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
    fn pictures_are_found_as_the_stock_client_names_them() -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        stored_zip(
            &folder.path().join("2XM.zip"),
            &[
                ("2XM/Academy Ruins.309.full.jpg", b"ruins 309"),
                ("2XM/Lightning Bolt.full.jpg", b"bolt"),
            ],
        )?;
        stored_zip(
            &folder.path().join("TOK.zip"),
            &[("SWS/Ewok.full.jpg", b"ewok")],
        )?;
        std::fs::create_dir_all(folder.path().join("COX"))?;
        std::fs::write(folder.path().join("COX/Fire - Ice.full.jpg"), b"loose")?;
        assert_eq!(
            picture_folder_in(folder.path()).as_deref(),
            Some(folder.path())
        );
        set_folder(Some(folder.path().to_owned()));
        assert_eq!(
            find("2xm", "309", "Academy Ruins", false, 0).as_deref(),
            Some(&b"ruins 309"[..])
        );
        assert_eq!(
            find("2XM", "117", "Lightning Bolt", false, 0).as_deref(),
            Some(&b"bolt"[..]),
            "without the number when the set has one art"
        );
        assert_eq!(
            find("SWS", "", "Ewok Token", true, 0).as_deref(),
            Some(&b"ewok"[..])
        );
        assert_eq!(
            find("CON", "1", "Fire // Ice", false, 0).as_deref(),
            Some(&b"loose"[..]),
            "a loose file, CON kept as COX"
        );
        assert_eq!(find("2XM", "1", "Not There", false, 0), None);
        set_folder(None);
        assert_eq!(
            find("2XM", "309", "Academy Ruins", false, 0),
            None,
            "none chosen"
        );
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
        set_folder(None);
    }
}
