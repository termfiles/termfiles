//! The files pane state.
//!
//! Owns the current directory and its listing. Reading happens off the UI thread
//! because a directory on a slow or network filesystem can block for seconds;
//! the result comes back as a message rather than being awaited in place, so a
//! slow listing never freezes the window.

use std::path::{Path, PathBuf};

use crate::fs::{self, Entry};

/// What the listing is currently showing.
#[derive(Clone)]
pub enum Listing {
    Empty,
    Entries(Vec<Entry>),
    /// The directory could not be read; the message is shown in place of the list.
    Error(String),
}

/// The listed directory and what is selected in it.
///
/// `Clone` because the painter draws from a copy: the entries are behind a `Vec`
/// and the clone happens once per render rather than being held across frames.
#[derive(Clone)]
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

    /// Apply a freshly read listing of `dir`, keeping the selection on the same
    /// name if it still exists.
    ///
    /// Reads finish in any order, so a listing for a directory the pane has
    /// since left is dropped: otherwise a slow read of the old directory that
    /// lands after the new one would show the old contents under the new
    /// path. Returns whether the listing was applied.
    pub fn set_listing(&mut self, dir: &Path, result: Result<Vec<Entry>, String>) -> bool {
        if dir != self.cwd {
            return false;
        }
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
        true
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
        self.scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Center);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry {
            name: name.to_string(),
            path: PathBuf::from("/tmp").join(name),
            kind: crate::fs::Kind::File,
            len: 0,
            ok: true,
        }
    }

    fn pane(names: &[&str]) -> FilesPane {
        let mut pane = FilesPane::new(PathBuf::from("/tmp"));
        pane.set_listing(
            Path::new("/tmp"),
            Ok(names.iter().map(|name| entry(name)).collect()),
        );
        pane
    }

    #[test]
    fn listing_selects_the_first_entry() {
        let pane = pane(&["a", "b"]);
        assert_eq!(pane.selected, Some(0));
        assert_eq!(pane.selected_entry().map(|e| e.name.as_str()), Some("a"));
    }

    #[test]
    fn selection_keeps_its_name_across_a_reload() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.move_selection(2);
        assert_eq!(pane.selected_entry().map(|e| e.name.as_str()), Some("c"));

        // A different directory order must not move the highlight off the entry
        // the user was looking at.
        pane.set_listing(Path::new("/tmp"), Ok(vec![entry("c"), entry("a")]));
        assert_eq!(pane.selected_entry().map(|e| e.name.as_str()), Some("c"));
    }

    #[test]
    fn selection_wraps_at_both_ends() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.move_selection(-1);
        assert_eq!(pane.selected, Some(2));
        pane.move_selection(1);
        assert_eq!(pane.selected, Some(0));
    }

    #[test]
    fn an_empty_listing_has_no_selection() {
        let mut pane = FilesPane::new(PathBuf::from("/tmp"));
        pane.move_selection(1);
        assert_eq!(pane.selected, None);
        assert!(pane.selected_entry().is_none());
    }

    #[test]
    fn an_error_replaces_the_listing() {
        let mut pane = pane(&["a"]);
        pane.set_listing(Path::new("/tmp"), Err("permission denied".into()));
        assert!(pane.entries().is_empty());
        assert_eq!(pane.selected, None);
        assert!(matches!(pane.listing, Listing::Error(message) if message == "permission denied"));
    }

    #[test]
    fn an_empty_directory_is_empty_not_an_error() {
        let mut pane = pane(&["a"]);
        pane.set_listing(Path::new("/tmp"), Ok(Vec::new()));
        assert!(pane.entries().is_empty());
        assert!(matches!(pane.listing, Listing::Entries(entries) if entries.is_empty()));
        assert_eq!(pane.selected, None);
    }

    /// A slow read of a directory the pane has already left must not land on
    /// top of the directory it moved to.
    #[test]
    fn a_listing_for_a_directory_already_left_is_dropped() {
        let mut pane = pane(&["a"]);
        pane.cwd = PathBuf::from("/new");

        assert!(!pane.set_listing(Path::new("/tmp"), Ok(vec![entry("stale")])));
        assert_eq!(pane.selected_entry().map(|e| e.name.as_str()), Some("a"));

        assert!(pane.set_listing(Path::new("/new"), Ok(vec![entry("fresh")])));
        assert_eq!(
            pane.selected_entry().map(|e| e.name.as_str()),
            Some("fresh")
        );
    }
}
