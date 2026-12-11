//! Telling an archive: by its name, or, for a file whose name says nothing
//! of what it is (no extension at all), by its first bytes. A name with
//! another extension is left alone, even with an archive inside: a `.docx`,
//! an `.epub` or a `.jar` is a zip, and still opens with its application.
//!
//! What is told is only whether to try: whether the file mounts is for
//! archivemount to find.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The name endings an archive is known by, compared without case.
const ARCHIVE_ENDINGS: &[&str] = &[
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
const READ_ONLY_ENDINGS: &[&str] = &[".rar", ".iso", ".cab"];

/// The ending of `path`'s name among `endings`, if it has one.
fn ending_in(path: &Path, endings: &[&'static str]) -> Option<&'static str> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    endings
        .iter()
        .copied()
        .find(|ending| name.len() > ending.len() && name.ends_with(ending))
}

/// What an archive can be mounted as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One libarchive writes too: what changes in it is written back.
    Writable,
    /// One libarchive reads but cannot write (rar, iso, cab).
    ReadOnly,
}

/// Whether `path` is taken for an archive, and what kind: by its name's
/// ending, or with no extension at all, by its first bytes (which reads
/// them). `None` for anything else.
pub fn kind_of(path: &Path) -> Option<Kind> {
    if ending_in(path, ARCHIVE_ENDINGS).is_some() {
        return Some(if ending_in(path, READ_ONLY_ENDINGS).is_some() {
            Kind::ReadOnly
        } else {
            Kind::Writable
        });
    }
    if path.extension().is_some() {
        return None;
    }
    File::open(path)
        .ok()
        .and_then(|mut file| kind_inside(&mut file))
}

/// [`kind_of`] as a yes or no.
pub fn is_archive(path: &Path) -> bool {
    kind_of(path).is_some()
}

/// Whether `path` could be entered as an archive, whatever its extension
/// says: one [`is_archive`] takes, or one with an archive inside, as a
/// `.docx`, an `.epub` or a `.jar` has (which reads its first bytes).
pub fn holds_archive(path: &Path) -> bool {
    is_archive(path)
        || File::open(path)
            .ok()
            .and_then(|mut file| kind_inside(&mut file))
            .is_some()
}

/// The kind of archive `file` holds, by the signature of its format: zip,
/// 7z, tar, cpio (as text), rar, cab, or iso. Compressed tars without a
/// name (gzip, xz, zstd, ...) are not told: telling a tarball from any other
/// compressed file would mean decompressing it.
fn kind_inside(file: &mut (impl Read + Seek)) -> Option<Kind> {
    let mut head = [0u8; 512];
    let read = read_up_to(file, &mut head);
    let head = &head[..read];
    let writable: [&[u8]; 7] = [
        b"PK\x03\x04",
        // An empty zip, and one written as a stream.
        b"PK\x05\x06",
        b"PK\x07\x08",
        b"7z\xBC\xAF\x27\x1C",
        b"070701",
        b"070702",
        b"070707",
    ];
    if writable.iter().any(|magic| head.starts_with(magic)) || head.get(257..262) == Some(b"ustar")
    {
        return Some(Kind::Writable);
    }
    if head.starts_with(b"Rar!\x1A\x07") || head.starts_with(b"MSCF") {
        return Some(Kind::ReadOnly);
    }
    // An ISO 9660 image is marked as one in its first volume descriptor, 32 KiB in.
    let mut iso = [0u8; 5];
    let at_iso = file.seek(SeekFrom::Start(0x8001)).is_ok();
    (at_iso && read_up_to(file, &mut iso) == iso.len() && &iso == b"CD001")
        .then_some(Kind::ReadOnly)
}

/// Read into `buf` until it is full or the file ends; how much was read.
fn read_up_to(file: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(read) => filled += read,
        }
    }
    filled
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
