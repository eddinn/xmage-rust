//! The stock client's draft log (`DraftPickLogger`): an MTGO-style text file per draft with the
//! players and, for every pick, the cards in the pack with the one taken marked "-->". Draft
//! review sites read the format, and the deck importer reads it back as a deck.
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use uuid::Uuid;

/// The setting key of whether drafts are logged; on unless turned off, as in the stock client.
pub const SETTING: &str = "draft-log";
/// The folder in the data directory, as the stock client's `gamelogs`.
pub const FOLDER: &str = "draft-logs";

/// The extension of a draft log's file name, as the stock client names them.
pub const EXTENSION: &str = "draft";

pub struct DraftLog {
    path: PathBuf,
    draft: Uuid,
    header_written: bool,
}

/// The date and time in UTC: year, month, day, hour, minute and second.
fn civil(now: SystemTime) -> (i64, u32, u32, u32, u32, u32) {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's days-to-civil algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        year,
        month,
        day,
        (rest / 3600) as u32,
        (rest % 3600 / 60) as u32,
        (rest % 60) as u32,
    )
}

impl DraftLog {
    /// A log for a draft in `folder`, named as the stock client names it. A draft rejoined
    /// after a restart carries on in the file it already has.
    pub fn new(folder: &Path, draft: Uuid, now: SystemTime) -> Self {
        let suffix = format!("_{draft}.{EXTENSION}");
        let existing = std::fs::read_dir(folder).ok().and_then(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("Draft_") && name.ends_with(&suffix))
                })
        });
        let (year, month, day, hour, minute, second) = civil(now);
        Self {
            header_written: existing.is_some(),
            path: existing.unwrap_or_else(|| {
                folder.join(format!(
                    "Draft_{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}{suffix}"
                ))
            }),
            draft,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn append(&self, text: &str) -> Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .with_context(|| format!("writing the draft log {}", self.path.display()))
    }

    /// The event, the time and the players, once.
    pub fn header(&mut self, players: &[String], now: SystemTime) -> Result<()> {
        if self.header_written {
            return Ok(());
        }
        self.header_written = true;
        let (year, month, day, hour, minute, second) = civil(now);
        let (hour12, half) = match hour {
            0 => (12, "AM"),
            1..=11 => (hour, "AM"),
            12 => (12, "PM"),
            _ => (hour - 12, "PM"),
        };
        let mut text = format!(
            "Event #: {}\nTime:    {month}/{day}/{year} {hour12}:{minute:02}:{second:02} {half} UTC\nPlayers:\n",
            self.draft
        );
        for player in players {
            text.push_str(&format!("    {player}\n"));
        }
        text.push('\n');
        self.append(&text)
    }

    /// One pick: the set's heading before a pack's first pick, then the pack's cards with the
    /// one taken marked.
    pub fn pick(
        &self,
        set: &str,
        pack: i64,
        pick: i64,
        taken: &str,
        pack_cards: &[String],
    ) -> Result<()> {
        let mut text = String::new();
        if pick == 1 {
            text.push_str(&format!("------ {set} ------\n\n"));
        }
        text.push_str(&format!("Pack {pack} pick {pick}:\n"));
        let mut marked = false;
        for name in pack_cards {
            if !marked && name == taken {
                marked = true;
                text.push_str(&format!("--> {name}\n"));
            } else {
                text.push_str(&format!("    {name}\n"));
            }
        }
        text.push('\n');
        self.append(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates_follow_the_calendar() {
        assert_eq!(civil(UNIX_EPOCH), (1970, 1, 1, 0, 0, 0));
        // 2026-11-28 01:52:07 UTC.
        let moment = UNIX_EPOCH + Duration::from_secs(1_795_830_727);
        assert_eq!(civil(moment), (2026, 11, 28, 1, 52, 7));
        // A leap day.
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(civil(leap), (2000, 2, 29, 0, 0, 0));
    }

    #[test]
    fn logs_read_back_as_the_drafted_deck() {
        let folder = tempfile::tempdir().unwrap();
        let draft = Uuid::from_u128(7);
        let now = UNIX_EPOCH + Duration::from_secs(1_795_830_727);
        let mut log = DraftLog::new(folder.path(), draft, now);
        assert!(
            log.path()
                .ends_with(format!("Draft_20261128_015207_{draft}.draft")),
            "{}",
            log.path().display()
        );
        log.header(&["Ann".into(), "Bo".into()], now).unwrap();
        log.header(&["Ann".into()], now).unwrap();
        let pack: Vec<String> = ["Shock", "Opt", "Shock"].map(String::from).to_vec();
        log.pick("M19", 1, 1, "Shock", &pack).unwrap();
        log.pick("M19", 1, 2, "Opt", &pack[1..]).unwrap();
        let text = std::fs::read_to_string(log.path()).unwrap();
        assert!(text.starts_with(&format!("Event #: {draft}\nTime:    11/28/2026 1:52:07 AM UTC\nPlayers:\n    Ann\n    Bo\n\n")), "{text}");
        assert_eq!(text.matches("Players:").count(), 1, "one header");
        assert!(
            text.contains("------ M19 ------\n\nPack 1 pick 1:\n--> Shock\n    Opt\n    Shock\n")
        );
        assert!(text.contains("Pack 1 pick 2:\n--> Opt\n    Shock\n"));
        // A restart carries on in the same file without a second header.
        let mut again = DraftLog::new(folder.path(), draft, now + Duration::from_secs(60));
        assert_eq!(again.path(), log.path());
        again.header(&["Ann".into()], now).unwrap();
        let text = std::fs::read_to_string(log.path()).unwrap();
        assert_eq!(text.matches("Players:").count(), 1);
        let list = crate::deck_list::parse(&text, crate::deck_list::Format::DraftLog);
        let names: Vec<&str> = list.cards.iter().map(|card| card.name.as_str()).collect();
        assert_eq!(names, ["Shock", "Opt"]);
    }
}
