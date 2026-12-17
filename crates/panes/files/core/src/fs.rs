//! Directory listing.
//!
//! Reading a directory and stat-ing its entries is the one part of the UI that
//! can block on a slow filesystem, so the read is deliberately isolated here:
//! [`read_dir`] is a plain synchronous function that the caller runs off the
//! main thread.

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use termfiles_files_protocol::{Entry, Kind};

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

/// `path` as a listing has it: not `ok` where there is nothing. Blocks.
pub fn entry_for(path: PathBuf) -> Entry {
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

pub use termfiles_files_protocol::expand_user_path;

/// The user's home, by `HOME`; `None` for a process with none.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where the user's config goes: `$XDG_CONFIG_HOME`, or `~/.config` when
/// that is unset or not absolute (which the XDG spec says to ignore).
pub fn config_home() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

/// Where the user's data goes: `$XDG_DATA_HOME`, or `~/.local/share` when
/// that is unset or not absolute.
pub fn data_home() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

/// The XDG base directory `var` names, or `under_home` in the home.
fn xdg_dir(var: &str, under_home: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home_dir().map(|home| home.join(under_home)))
}
