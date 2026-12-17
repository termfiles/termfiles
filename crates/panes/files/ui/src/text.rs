//! How a file pane writes what it shows of a file: its size, when it was
//! changed, and where it is.

use std::path::Path;
use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// The user's home, by `HOME`; `None` for a process with none. The UI
/// reads it itself to write a path from `~`, as the core does to read one.
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

/// `dir` as a person reads it: under the home, from `~`.
pub fn home_relative(dir: &Path) -> String {
    termfiles_files_protocol::home_relative(dir, home_dir().as_deref())
}

/// Format a byte count the way a file manager does: one decimal, SI units.
pub fn format_size(len: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = len as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{len} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Format a modification time as a date and time, in the local time zone:
/// `2026-11-27 14:03`.
///
/// TODO: format as a relative age ("2 hours ago") for recent files.
pub fn format_time(time: Option<SystemTime>) -> String {
    time.map_or_else(String::new, |time| {
        format_in(time, &TimeZone::system(), "%Y-%m-%d %H:%M")
    })
}

/// The time of day of `time`, in the local time zone, to the second:
/// `14:03:27`. For what happened while termfiles runs, whose day is today.
pub fn format_time_of_day(time: SystemTime) -> String {
    format_in(time, &TimeZone::system(), "%H:%M:%S")
}

/// `time` in `zone`, as `pattern` (strftime's) writes it. The local zone
/// is jiff's reading of `TZ` and the system's zone files, as the C library
/// has it; empty for a time beyond what it can say.
fn format_in(time: SystemTime, zone: &TimeZone, pattern: &str) -> String {
    Timestamp::try_from(time).map_or_else(
        |_| String::new(),
        |time| time.to_zoned(zone.clone()).strftime(pattern).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_written_in_the_zone_it_is_given() {
        // 2024-01-01 00:00 UTC.
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_704_067_200);
        let ahead = |hours| TimeZone::fixed(jiff::tz::offset(hours));
        let date = "%Y-%m-%d %H:%M";
        assert_eq!(format_in(time, &TimeZone::UTC, date), "2024-01-01 00:00");
        assert_eq!(format_in(time, &ahead(9), date), "2024-01-01 09:00");
        assert_eq!(
            format_in(time, &ahead(-1), date),
            "2023-12-31 23:00",
            "back over a year"
        );
        assert_eq!(format_in(time, &ahead(9), "%H:%M:%S"), "09:00:00");
        // A leap day, and one before the epoch.
        let leap = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(951_782_400);
        assert_eq!(format_in(leap, &TimeZone::UTC, date), "2000-02-29 00:00");
        let before = SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(86_400);
        assert_eq!(format_in(before, &TimeZone::UTC, date), "1969-12-31 00:00");
        assert_eq!(format_time(None), "");
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1_500), "1.5 K");
        assert_eq!(format_size(2_000_000), "2.0 M");
    }
}
