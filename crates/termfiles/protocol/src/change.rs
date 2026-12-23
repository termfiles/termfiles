//! A change to files, as the UI asks the core for it, and what came of it:
//! what it made, what takes it back, and why it failed, if it did. One that
//! fails partway still says what takes back the part it did.

use std::path::PathBuf;

use termfiles_files_protocol::Transfer;

use crate::compress::Making;
use crate::extract::Unpacked;
use crate::undo::Undo;

/// A change to files. None writes over what is there: a name taken fails it.
#[derive(Clone, Debug)]
pub enum Change {
    /// Move each path to the trash.
    Trash(Vec<PathBuf>),
    /// Delete each path, and what is in it, for good.
    DeletePermanently(Vec<PathBuf>),
    /// Move or copy each pair's first to its second.
    Transfer {
        pairs: Vec<(PathBuf, PathBuf)>,
        how: Transfer,
    },
    /// Rename `path` to `name` in its directory.
    Rename { path: PathBuf, name: String },
    /// Make `name` in `dir`: a directory if it ends in `/`, else an empty
    /// file, and the directories on the way.
    Create { dir: PathBuf, name: String },
    /// Make the file `path`, in a directory there is, with `text` in it.
    Write { path: PathBuf, text: String },
    /// Make the archive `to` as `making` says.
    Compress { making: Making, to: PathBuf },
    /// Put what was unpacked at `to`; failing, it is thrown away.
    Place { unpacked: Unpacked, to: PathBuf },
    /// Take an operation back by these steps.
    TakeBack(Undo),
}

/// What came of a [`Change`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// What it made or renamed, for the cursor to go to.
    pub made: Option<PathBuf>,
    /// What takes it back; of one that failed, the part it did.
    pub undo: Undo,
    /// Why it failed, if it did.
    pub failed: Option<String>,
}
