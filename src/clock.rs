//! Local clock times for chat lines. The standard library has no time zones, so the bundled
//! SQLite, which asks the system's C library for local time, turns a moment into the hour and
//! minute where the player is, as the stock chat stamps its lines.
use std::cell::RefCell;

thread_local! {
    static CLOCK: RefCell<Option<rusqlite::Connection>> = const { RefCell::new(None) };
}

/// The local time of day, "14:05", of a moment in milliseconds since 1970; none when SQLite
/// can't be opened.
pub fn local_time(millis: i64) -> Option<String> {
    local(millis, "%H:%M")
}

/// The local date and time, "2026-12-09 14:05", of a moment in milliseconds since 1970.
pub fn local_date_time(millis: i64) -> Option<String> {
    local(millis, "%Y-%m-%d %H:%M")
}

/// The local date and time as stock stamps file names, "20261209_140512".
pub fn file_stamp(millis: i64) -> Option<String> {
    local(millis, "%Y%m%d_%H%M%S")
}

/// A length of time as the stock client writes it (`Format.getDuration`): hours, then
/// minutes and seconds of two digits, "1:02:05".
pub fn duration(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// A moment in local time, in SQLite's `strftime` format, to the millisecond (`%f`).
pub fn local(millis: i64, format: &str) -> Option<String> {
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        if clock.is_none() {
            *clock = rusqlite::Connection::open_in_memory().ok();
        }
        clock
            .as_ref()?
            .query_row(
                "SELECT strftime(?2, ?1 / 1000.0, 'unixepoch', 'localtime')",
                rusqlite::params![millis, format],
                |row| row.get::<_, String>(0),
            )
            .ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_reads_as_hours_and_minutes() {
        let time = local_time(1_765_200_000_000).expect("a time");
        assert_eq!(time.len(), 5, "{time}");
        assert_eq!(&time[2..3], ":");
        assert!(
            time.bytes().filter(u8::is_ascii_digit).count() == 4,
            "{time}"
        );
        let date = local_date_time(1_765_200_000_000).expect("a date");
        assert_eq!(date.len(), 16, "{date}");
        assert!(date.ends_with(&time), "{date} ends with {time}");
        // Milliseconds show where asked for, and whole seconds stay whole.
        assert!(
            local(1_765_200_007_234, "%M:%f")
                .unwrap()
                .ends_with(":07.234")
        );
        assert!(local(1_765_200_007_999, "%M:%S").unwrap().ends_with(":07"));
        assert_eq!(
            file_stamp(1_765_200_007_999).unwrap(),
            file_stamp(1_765_200_007_000).unwrap()
        );
    }
}
