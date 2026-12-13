//! Extracting an archive, as Extract Here asks it of the core: what bsdtar
//! failed at, and an archive taken out but not yet put in place.

use std::ffi::OsString;
use std::path::PathBuf;

/// Why bsdtar did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// A password is needed, and none was given.
    NeedsPassword,
    /// The password given is not the archive's.
    WrongPassword,
    /// There is no bsdtar to run.
    Missing,
    /// Anything else: what bsdtar said of it.
    Other(String),
}

/// An archive extracted into its hidden folder, waiting to be put in
/// place.
#[derive(Clone, Debug)]
pub struct Unpacked {
    pub archive: PathBuf,
    /// The hidden folder it was extracted into.
    pub work: PathBuf,
    /// The one thing at its top, if that is all: it goes as it is.
    pub single: Option<OsString>,
    /// Where it wants to go: that one thing's name, or the archive's.
    pub wants: PathBuf,
    pub is_dir: bool,
}
