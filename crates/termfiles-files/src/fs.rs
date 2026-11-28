//! Directory listing.
//!
//! Reading a directory and stat-ing its entries is the one part of the UI that
//! can block on a slow filesystem, so the read is deliberately isolated here:
//! [`read_dir`] is a plain synchronous function that the caller runs off the
//! main thread.

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// One entry in a directory listing.
#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    /// File name as displayed. Kept separate from `path` because the name is
    /// used for sorting and rendering on every frame.
    pub name: String,
    pub kind: Kind,
    /// Byte length for regular files.
    pub len: u64,
    /// `false` when the target vanished between listing and stat.
    pub ok: bool,
    /// When it was last written to (for a link, what it points to), where the
    /// filesystem says.
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Directory,
    Executable,
    Symlink,
    File,
}

impl Kind {
    pub fn is_dir(self) -> bool {
        self == Kind::Directory
    }
}

/// List `dir`, sorted directories-first then case-insensitively by name.
///
/// Sorting here rather than in the view keeps the render path allocation-free on
/// re-sort, and means the list order is one decision instead of several.
pub fn read_dir(dir: &Path) -> anyhow::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = match item {
            Ok(item) => item,
            // A directory being modified while we read it can produce errors for
            // individual entries; skipping them beats failing the whole listing.
            Err(err) => {
                log::debug!("skipping unreadable entry in {}: {err}", dir.display());
                continue;
            }
        };
        entries.push(entry_for(item.path()));
    }

    entries.sort_by(|a, b| {
        // Directories first, then files; each group alphabetical and case-folded
        // so `README` and `readme` land next to each other. Written out rather
        // than through a helper closure because the tuple holds a borrow of the
        // name, which a closure cannot tie to its argument's lifetime.
        (!a.kind.is_dir(), a.name.to_lowercase(), &a.name).cmp(&(
            !b.kind.is_dir(),
            b.name.to_lowercase(),
            &b.name,
        ))
    });
    Ok(entries)
}

fn entry_for(path: PathBuf) -> Entry {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    // `symlink_metadata` first so a dangling symlink still shows up as a symlink
    // instead of disappearing.
    let link_meta = fs::symlink_metadata(&path).ok();
    let is_symlink = link_meta.as_ref().is_some_and(Metadata::is_symlink);
    let meta = if is_symlink {
        fs::metadata(&path).ok()
    } else {
        link_meta
    };

    let kind = match &meta {
        Some(meta) if meta.is_dir() => Kind::Directory,
        Some(meta) if is_executable(meta) => Kind::Executable,
        Some(_) if is_symlink => Kind::Symlink,
        Some(_) => Kind::File,
        None => Kind::File,
    };

    Entry {
        path,
        name,
        kind,
        len: meta.as_ref().map_or(0, Metadata::len),
        ok: meta.is_some(),
        modified: meta.as_ref().and_then(|meta| meta.modified().ok()),
    }
}

#[cfg(unix)]
fn is_executable(meta: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &Metadata) -> bool {
    false
}

/// Expand `~` and, eventually, environment variables in a user-supplied path.
///
/// TODO: support `$VAR` and `~user`, and only expand the leading component.
pub fn expand_user_path(input: &str) -> PathBuf {
    if let Some(rest) = input.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    } else if input == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    PathBuf::from(input)
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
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
