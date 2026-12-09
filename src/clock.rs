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
    CLOCK.with(|clock| {
        let mut clock = clock.borrow_mut();
        if clock.is_none() {
            *clock = rusqlite::Connection::open_in_memory().ok();
        }
        clock
            .as_ref()?
            .query_row(
                "SELECT strftime('%H:%M', ?1 / 1000, 'unixepoch', 'localtime')",
                [millis],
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
    }
}
