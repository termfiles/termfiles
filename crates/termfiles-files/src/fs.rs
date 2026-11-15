//! Directory listing.
//!
//! Reading a directory and stat-ing its entries is the one part of the UI that
//! can block on a slow filesystem, so the read is deliberately isolated here:
//! [`read_dir`] is a plain synchronous function that the caller runs off the
//! main thread.

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    } else if input == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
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

/// Format a modification time as an absolute date.
///
/// TODO: format as a relative age ("2 hours ago") for recent files, and read the
/// local timezone offset instead of rendering UTC.
pub fn format_time(time: Option<SystemTime>) -> String {
    let Some(time) = time else {
        return String::new();
    };
    let Ok(since_epoch) = time.duration_since(SystemTime::UNIX_EPOCH) else {
        return String::new();
    };
    let secs = since_epoch.as_secs();
    let days = secs / 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let seconds_of_day = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60
    )
}

/// Number of days since the Unix epoch to a proleptic Gregorian date.
///
/// Howard Hinnant's `civil_from_days`; avoids pulling in a date crate for the
/// one format the listing needs.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_is_1970() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn known_dates() {
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1_500), "1.5 K");
        assert_eq!(format_size(2_000_000), "2.0 M");
    }
}
