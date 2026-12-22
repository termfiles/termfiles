//! The folders a places pane lists (see `panels::places`), as the core
//! makes them of `[places]` in the config file, or of the list as it was
//! edited in the window, and the edits a UI asks for.

use std::path::PathBuf;

/// One folder to go to, or a drive mounted now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// What it is shown as.
    pub name: String,
    pub path: PathBuf,
    /// The Lucide icon it is shown with.
    pub icon: String,
}

/// The folders listed, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub places: Vec<Place>,
    /// Whether they were edited in the window, and so are no longer those the
    /// config file says.
    pub edited: bool,
}

/// A change to the list. What it is about is told by the place itself, not
/// its number: another termfiles may have edited the list since it was drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// List these folders before `before`, or last. One listed already is
    /// moved there.
    Add {
        paths: Vec<PathBuf>,
        before: Option<Place>,
    },
    /// Move `place` before `before`, or last.
    Move { place: Place, before: Option<Place> },
    /// Show `place` as `name`, or by its folder's name if that is blank.
    Rename { place: Place, name: String },
    /// Show `place` with this Lucide icon.
    SetIcon { place: Place, icon: String },
    /// List this one no more. The folder itself stays.
    Remove(Place),
    /// List what the config file says again.
    Reset,
}
