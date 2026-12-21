//! The folders a places pane lists (see `panels::places`), as the core
//! makes them of `[places]` in the config file.

use std::path::PathBuf;

/// One folder to go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// What it is shown as.
    pub name: String,
    pub path: PathBuf,
    /// The Lucide icon it is shown with.
    pub icon: String,
}
