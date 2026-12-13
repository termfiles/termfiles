//! What the operations on files (see the core's `ops` and `transfer`) are
//! asked with and answer, and the checks on them that touch no file.

use std::path::{Path, PathBuf};

/// What a transfer does with the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// Take them out of where they are. Across filesystems they are copied,
    /// then the originals removed.
    Move,
    /// Leave them where they are, and put a copy in the directory.
    Copy,
}

/// Where a file went in the trash, to put it back from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Where it was.
    pub from: PathBuf,
    /// Where it is now, in a trash's `files`.
    pub stored: PathBuf,
    /// Its `.trashinfo`, which goes when it is put back.
    pub info: PathBuf,
}

/// Where each of `paths` lands, moved or copied into `into` with its name:
/// a pair of where it is and where it goes. One dropped back on itself, or
/// moved to where it is already, is left out, as there is nothing to do.
pub fn destinations(
    paths: &[PathBuf],
    into: &Path,
    how: Transfer,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut pairs = Vec::new();
    for path in paths {
        let Some(name) = path.file_name() else {
            return Err(format!("{} has no name to keep", path.display()));
        };
        if path == into || (how == Transfer::Move && path.parent() == Some(into)) {
            continue;
        }
        pairs.push((path.clone(), into.join(name)));
    }
    Ok(pairs)
}

/// Whether `name` is a name for something in a directory: not empty, no
/// `/`, not `.` or `..`.
pub fn is_name(name: &str) -> bool {
    !(name.is_empty() || name == "." || name == ".." || name.contains('/'))
}

/// Whether the core's `create` can make `path` (its `/` at the end taken
/// off) in a directory: not empty, inside it, and not going up out of it.
pub fn is_makeable(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('/') && !path.split('/').any(|part| part == "..")
}
