//! `termfiles pick`, termfiles as a file chooser (see the core's
//! `picking`): what it was asked to choose.

use std::path::PathBuf;

/// What `termfiles pick` was asked to choose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickRequest {
    /// More than one may be chosen.
    pub multiple: bool,
    /// Folders are chosen, not files.
    pub directory: bool,
    /// A place to save to: a folder and a name, which need not exist.
    pub save: bool,
    /// Where the choice is written; standard output when `None`.
    pub output: Option<PathBuf>,
    /// Where to start: a folder, or a file (its folder, and to save, the name
    /// offered).
    pub path: Option<PathBuf>,
}

impl PickRequest {
    /// What the bar says is being chosen.
    pub fn prompt(&self) -> &'static str {
        match (self.save, self.directory, self.multiple) {
            (true, _, _) => "Save as",
            (false, true, true) => "Choose folders",
            (false, true, false) => "Choose a folder",
            (false, false, true) => "Choose files",
            (false, false, false) => "Choose a file",
        }
    }
}
