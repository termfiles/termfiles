//! What a row of the pane is: a place, or a drive listed under them.

use std::path::{Path, PathBuf};

use gpui::App;
use termfiles_files_ui::format_size;

use crate::places::{Drive, Place};

/// A row, as it was when it was drawn: the list may have changed since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Place(Place),
    Drive(Drive),
}

/// The rows, top to bottom: the places, and then the drives.
pub fn rows(cx: &App) -> Vec<Row> {
    let places = crate::places::get(cx).iter().cloned().map(Row::Place);
    let drives = crate::places::drives(cx).into_iter().map(Row::Drive);
    places.chain(drives).collect()
}

impl Row {
    pub fn name(&self) -> String {
        match self {
            Self::Place(place) => place.name.clone(),
            Self::Drive(drive) => name_of(drive),
        }
    }

    /// The Lucide icon it is shown with.
    pub fn icon(&self) -> &str {
        match self {
            Self::Place(place) => &place.icon,
            Self::Drive(drive) => &drive.icon,
        }
    }

    /// The folder to go to; `None` for a drive that is not mounted.
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::Place(place) => Some(&place.path),
            Self::Drive(drive) => drive.at.as_ref(),
        }
    }

    /// The place it is, which can be edited.
    pub fn place(&self) -> Option<&Place> {
        match self {
            Self::Place(place) => Some(place),
            Self::Drive(_) => None,
        }
    }

    /// The drive it is, or is where one is mounted.
    pub fn drive(&self, cx: &App) -> Option<Drive> {
        match self {
            Self::Drive(drive) => Some(drive.clone()),
            Self::Place(place) => drive_at(&place.path, cx),
        }
    }
}

/// The drive mounted at `path`.
fn drive_at(path: &Path, cx: &App) -> Option<Drive> {
    { crate::places::all_drives(cx).iter() }
        .find(|drive| drive.at.as_deref() == Some(path))
        .cloned()
}

/// What `drive` is called: one with no label by its size.
pub fn name_of(drive: &Drive) -> String {
    { drive.label.clone() }.unwrap_or_else(|| format!("{} drive", format_size(drive.size)))
}
