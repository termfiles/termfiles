//! The files pane state.
//!
//! Owns the current directory and its listing. Reading happens off the UI thread
//! because a directory on a slow or network filesystem can block for seconds;
//! the result comes back as a message rather than being awaited in place, so a
//! slow listing never freezes the window.

use std::path::{Path, PathBuf};

use crate::fs::{self, Entry};

/// What the listing is currently showing.
pub enum Listing {
    Empty,
    Entries(Vec<Entry>),
    /// The directory could not be read; the message is shown in place of the list.
    Error(String),
}

pub struct FilesPane {
    /// The directory being shown. Always absolute once resolved.
    pub cwd: PathBuf,
    pub listing: Listing,
    pub selected: Option<usize>,
    /// Kept so the view can ask for a repaint without going through the parent.
    pub scroll: gpui::UniformListScrollHandle,
}

impl FilesPane {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            listing: Listing::Empty,
            selected: None,
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }

    /// Apply a freshly read listing, keeping the selection on the same name if
    /// it still exists.
    pub fn set_listing(&mut self, result: Result<Vec<Entry>, String>) {
        let previous = self.selected_name().map(str::to_owned);
        self.listing = match result {
            Ok(entries) => {
                self.selected = previous
                    .and_then(|name| entries.iter().position(|entry| entry.name == name))
                    .or(if entries.is_empty() { None } else { Some(0) });
                Listing::Entries(entries)
            }
            Err(err) => {
                self.selected = None;
                Listing::Error(err)
            }
        };
    }

    pub fn entries(&self) -> &[Entry] {
        match &self.listing {
            Listing::Entries(entries) => entries,
            _ => &[],
        }
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.entries().get(self.selected?)
    }

    fn selected_name(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.name.as_str())
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.entries().len();
        if len == 0 {
            self.selected = None;
            return;
        }
        let current = self.selected.unwrap_or(0) as isize;
        // Wrapping keeps `j` at the bottom jumping to the top, which is what
        // arrow-key navigation in a short listing wants.
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.selected = Some(next);
        self.scroll.scroll_to_item(next, gpui::ScrollStrategy::Center);
    }

    /// The path a listing of `cwd` should show, without reading it.
    pub fn display_path(&self) -> String {
        self.cwd.display().to_string()
    }
}

/// Read a directory and turn failures into a message the UI can show.
pub fn read_listing(dir: &Path) -> Result<Vec<Entry>, String> {
    fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))
}
