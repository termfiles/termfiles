//! An archive told by its name: the endings archives are known by, and a
//! name without them.

use std::path::Path;

/// The name endings an archive is known by, compared without case.
pub const ARCHIVE_ENDINGS: &[&str] = &[
    ".tar",
    ".tar.gz",
    ".tgz",
    ".tar.bz2",
    ".tbz",
    ".tbz2",
    ".tar.xz",
    ".txz",
    ".tar.zst",
    ".tzst",
    ".tar.lz",
    ".tar.lzma",
    ".tlz",
    ".zip",
    ".7z",
    ".rar",
    ".iso",
    ".cpio",
    ".cab",
];

/// The endings of the formats libarchive reads but cannot write.
pub const READ_ONLY_ENDINGS: &[&str] = &[".rar", ".iso", ".cab"];

/// The ending of `path`'s name among `endings`, if it has one.
pub fn ending_in(path: &Path, endings: &[&'static str]) -> Option<&'static str> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    endings
        .iter()
        .copied()
        .find(|ending| name.len() > ending.len() && name.ends_with(ending))
}

/// `path`'s name without what says it is an archive: `photos.tar.gz` →
/// `photos`, and for one told otherwise, without its extension
/// (`book.epub` → `book`).
pub fn archive_stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match ending_in(path, ARCHIVE_ENDINGS) {
        Some(ending) => name[..name.len() - ending.len()].to_string(),
        None => path.file_stem().map_or_else(
            || name.to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
    }
}
