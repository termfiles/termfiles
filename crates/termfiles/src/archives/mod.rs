//! Archives as folders: a tar, zip, 7z (and the rest libarchive reads)
//! opened like a directory, and changed like one.
//!
//! An archive is mounted with archivemount, a FUSE file system over
//! libarchive, under `$XDG_RUNTIME_DIR/termfiles/archives/<pid>/`, and a
//! file pane goes into the mount. The mount is a real directory, so a
//! terminal can `cd` into it and everything that works on files works there.
//! What is changed in it is written back into the archive when it is
//! unmounted, which happens once no pane is inside it any more, and at quit.
//!
//! [`Archives`] (a gpui global) keeps what is mounted, and maps a path in a
//! mount back to the path through the archive the UI shows (`~/a.zip/sub`).
//! Mounting and unmounting block, on a large archive for seconds, so they
//! are run off the UI thread, through a [`mounter::Mounter`]; the tests give one that
//! makes a directory in place of a mount.
//!
//! Three things archivemount 1b does that this works around:
//! - Entries a zip or 7z records no owner for are root's in the mount, and
//!   cannot be changed; the mount is made with the user's `uid` and `gid`.
//! - `-o nobackup` is not heeded: writing back leaves the old archive beside
//!   it as `<name>.orig`. The backup is removed once the archive is written,
//!   unless a file of that name was there before; then the archive is
//!   mounted read-only, so that file is not overwritten.
//! - A format libarchive reads but does not write (rar, iso, cab) is
//!   mounted read-only.
//!
//! The parts: [`mounter`] runs archivemount and fusermount, [`mounts`] keeps
//! what is mounted, and [`lifecycle`] mounts, unmounts and looks into a
//! mount. What is here tells an archive by its name, and finds one in a
//! path.

mod lifecycle;
mod mounter;
mod mounts;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use lifecycle::{clean_up_after_others, fingerprint, mount, throw_away, unmount};
pub use mounter::MountError;
// For a test's own mounter; the app's is archivemount, known to [`Archives`].
#[cfg(test)]
pub use mounter::Mounter;
pub use mounts::{Archives, Mount, Mounting};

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

/// Whether `path` is named as an archive is. Only the name is looked at:
/// whether it is a file, and an archive at all, is for the mount to find.
pub fn is_archive(path: &Path) -> bool {
    ending_in(path, ARCHIVE_ENDINGS).is_some()
}

/// The backup archivemount leaves beside an archive it wrote back.
fn backup_of(archive: &Path) -> PathBuf {
    let mut name = archive.file_name().unwrap_or_default().to_os_string();
    name.push(".orig");
    archive.with_file_name(name)
}

/// Where `path` goes into an archive: the first ancestor of it that is an
/// archive file, and the rest of the path inside it. `None` when it goes
/// through none.
pub fn through_archive(path: &Path) -> Option<(PathBuf, PathBuf)> {
    // Ancestors come innermost first: the first going in is the last.
    path.ancestors()
        .filter(|ancestor| is_archive(ancestor) && ancestor.is_file())
        .last()
        .map(|archive| {
            let rest = path.strip_prefix(archive).unwrap_or(Path::new(""));
            (archive.to_path_buf(), rest.to_path_buf())
        })
}

/// The nearest of `path` and its ancestors that is a directory: where a
/// terminal saved inside an archive starts, the archive not yet mounted.
pub fn nearest_dir(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| ancestor.is_dir())
        .map(Path::to_path_buf)
}
