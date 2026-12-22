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

/// How full a file system is, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub used: u64,
    /// What the user can still write: less than what is not used, where some
    /// is kept for the system.
    pub free: u64,
    pub total: u64,
}

impl Space {
    /// How much of what the user can fill is full, 0 to 1, as `df` counts it.
    pub fn fullness(self) -> f32 {
        let whole = self.used as f64 + self.free as f64;
        if whole == 0.0 {
            return 1.0;
        }
        (self.used as f64 / whole) as f32
    }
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
