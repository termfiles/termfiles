//! One entry of a folder, as a listing has read it.

use std::path::PathBuf;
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
