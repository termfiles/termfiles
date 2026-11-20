//! The files pane state.
//!
//! Owns the current directory and its listing. Reading happens off the UI thread
//! because a directory on a slow or network filesystem can block for seconds;
//! the result comes back as a message rather than being awaited in place, so a
//! slow listing never freezes the window.
//!
//! Two things are picked out in a listing, and kept apart:
//!
//! - the **cursor**, the one row the arrow keys move and Enter opens;
//! - the **selection**, the rows a drag carries. Most of the time it is the
//!   cursor's row alone; Ctrl+click, Shift+click and Shift with the arrows
//!   make it more, and it can even leave the cursor's row out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gpui::Modifiers;

use crate::fs::{self, Entry};

/// What the listing is currently showing.
#[derive(Clone)]
pub enum Listing {
    Empty,
    Entries(Vec<Entry>),
    /// The directory could not be read; the message is shown in place of the list.
    Error(String),
}

/// The listed directory, the cursor and the selection in it.
///
/// `Clone` because the painter draws from a copy: the entries are behind a `Vec`
/// and the clone happens once per render rather than being held across frames.
#[derive(Clone)]
pub struct FilesPane {
    /// The directory being shown. Always absolute once resolved.
    pub cwd: PathBuf,
    pub listing: Listing,
    /// The row the arrow keys move and Enter opens.
    pub cursor: Option<usize>,
    /// The rows selected, by index into the listing.
    selection: BTreeSet<usize>,
    /// Where a Shift range starts: the row last picked without Shift.
    anchor: Option<usize>,
    /// A row pressed while it was already selected. What the press does to
    /// the selection waits for the release, since the press may instead be
    /// the start of dragging the whole selection.
    pressed: Option<usize>,
    /// Kept so the view can ask for a repaint without going through the parent.
    pub scroll: gpui::UniformListScrollHandle,
}

impl FilesPane {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            listing: Listing::Empty,
            cursor: None,
            selection: BTreeSet::new(),
            anchor: None,
            pressed: None,
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }

    /// Apply a freshly read listing of `dir`, keeping the cursor and the
    /// selection on the same names where they still exist.
    ///
    /// Reads finish in any order, so a listing for a directory the pane has
    /// since left is dropped: otherwise a slow read of the old directory that
    /// lands after the new one would show the old contents under the new
    /// path. Returns whether the listing was applied.
    pub fn set_listing(&mut self, dir: &Path, result: Result<Vec<Entry>, String>) -> bool {
        if dir != self.cwd {
            return false;
        }
        let name = |ix: Option<usize>| ix.and_then(|ix| self.name(ix)).map(str::to_owned);
        let (cursor, anchor) = (name(self.cursor), name(self.anchor));
        let selection: Vec<String> = self
            .selection
            .iter()
            .filter_map(|&ix| self.name(ix).map(str::to_owned))
            .collect();
        let old_cursor = self.cursor;
        self.pressed = None;
        self.listing = match result {
            Ok(entries) => {
                let find = |name: &str| entries.iter().position(|entry| entry.name == name);
                // A cursor whose row went stays where it was, on the row
                // that took its place (or the last one); a first listing
                // puts it at the top.
                self.cursor = cursor.and_then(|name| find(&name)).or_else(|| {
                    let last = entries.len().checked_sub(1)?;
                    Some(old_cursor.unwrap_or(0).min(last))
                });
                self.anchor = anchor.and_then(|name| find(&name)).or(self.cursor);
                self.selection = selection.iter().filter_map(|name| find(name)).collect();
                // With nothing it held left, the selection is the cursor's
                // row, as it is when a listing is first shown.
                if self.selection.is_empty() {
                    self.selection.extend(self.cursor);
                }
                Listing::Entries(entries)
            }
            Err(err) => {
                self.cursor = None;
                self.anchor = None;
                self.selection.clear();
                Listing::Error(err)
            }
        };
        true
    }

    /// Show `dir` in place of the directory in view, nothing picked in it
    /// until its listing arrives.
    pub fn set_cwd(&mut self, dir: PathBuf) {
        self.cwd = dir;
        self.listing = Listing::Empty;
        self.cursor = None;
        self.anchor = None;
        self.pressed = None;
        self.selection.clear();
    }

    pub fn entries(&self) -> &[Entry] {
        match &self.listing {
            Listing::Entries(entries) => entries,
            _ => &[],
        }
    }

    fn name(&self, ix: usize) -> Option<&str> {
        self.entries().get(ix).map(|entry| entry.name.as_str())
    }

    /// The entry under the cursor.
    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.entries().get(self.cursor?)
    }

    pub fn is_selected(&self, ix: usize) -> bool {
        self.selection.contains(&ix)
    }

    /// The selected entries, in the listing's order.
    pub fn selected_entries(&self) -> Vec<&Entry> {
        let entries = self.entries();
        self.selection
            .iter()
            .filter_map(|&ix| entries.get(ix))
            .collect()
    }

    /// What dragging row `ix` carries: the whole selection when the row is
    /// in it, else the row alone.
    pub fn dragged_from(&self, ix: usize) -> Vec<Entry> {
        if self.is_selected(ix) {
            self.selected_entries().into_iter().cloned().collect()
        } else {
            self.entries().get(ix).cloned().into_iter().collect()
        }
    }

    /// Put the cursor on `ix`, picking that row alone.
    fn pick(&mut self, ix: usize) {
        self.cursor = Some(ix);
        self.anchor = Some(ix);
        self.selection = BTreeSet::from([ix]);
    }

    /// Put the cursor on `ix`, selecting every row from the anchor to it.
    fn reach(&mut self, ix: usize) {
        let anchor = self.anchor.unwrap_or(ix);
        self.cursor = Some(ix);
        self.selection = (anchor.min(ix)..=anchor.max(ix)).collect();
    }

    fn scroll_to_cursor(&self) {
        if let Some(ix) = self.cursor {
            self.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
        }
    }

    /// Move the cursor by `delta`, picking the row it lands on alone.
    /// Wraps at both ends.
    pub fn move_cursor(&mut self, delta: isize) {
        let len = self.entries().len();
        if len == 0 {
            return;
        }
        let current = self.cursor.unwrap_or(0) as isize;
        // Wrapping keeps `j` at the bottom jumping to the top, which is what
        // arrow-key navigation in a short listing wants.
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.pick(next);
        self.scroll_to_cursor();
    }

    /// Move the cursor by `delta`, selecting every row from the anchor to
    /// where it lands. Stops at the ends rather than wrapping, which would
    /// turn the range inside out.
    pub fn extend_cursor(&mut self, delta: isize) {
        let len = self.entries().len();
        if len == 0 {
            return;
        }
        let Some(current) = self.cursor else {
            return self.move_cursor(0);
        };
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.reach(next);
        self.scroll_to_cursor();
    }

    /// Select every row.
    pub fn select_all(&mut self) {
        self.selection = (0..self.entries().len()).collect();
    }

    /// Select the cursor's row alone again.
    pub fn select_cursor_only(&mut self) {
        if let Some(ix) = self.cursor {
            self.pick(ix);
        }
    }

    /// The left button pressed on row `ix`, `modifiers` held: Shift
    /// selects from the anchor to it, Ctrl adds it to the selection, and
    /// on its own a press picks it alone. On a row already selected, Ctrl
    /// and a plain press wait for the release: see [`Self::release`].
    pub fn press(&mut self, ix: usize, modifiers: Modifiers) {
        self.pressed = None;
        if ix >= self.entries().len() {
            return;
        }
        if modifiers.shift {
            self.reach(ix);
        } else if self.is_selected(ix) {
            self.cursor = Some(ix);
            self.anchor = Some(ix);
            self.pressed = Some(ix);
        } else if modifiers.control {
            self.cursor = Some(ix);
            self.anchor = Some(ix);
            self.selection.insert(ix);
        } else {
            self.pick(ix);
        }
    }

    /// The left button released on row `ix` without the press having
    /// become a drag. A press on a row that was selected acts now: with
    /// Ctrl the row leaves the selection, without it the row is picked
    /// alone.
    pub fn release(&mut self, ix: usize, modifiers: Modifiers) {
        if self.pressed.take() != Some(ix) || modifiers.shift {
            return;
        }
        if modifiers.control {
            self.selection.remove(&ix);
        } else {
            self.pick(ix);
        }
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

    fn cursor(pane: &FilesPane) -> Option<&str> {
        pane.cursor_entry().map(|e| e.name.as_str())
    }

    fn selected(pane: &FilesPane) -> Vec<&str> {
        pane.selected_entries()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect()
    }

    const CTRL: Modifiers = Modifiers {
        control: true,
        alt: false,
        shift: false,
        platform: false,
        function: false,
    };
    const SHIFT: Modifiers = Modifiers {
        control: false,
        alt: false,
        shift: true,
        platform: false,
        function: false,
    };

    fn click(pane: &mut FilesPane, ix: usize, modifiers: Modifiers) {
        pane.press(ix, modifiers);
        pane.release(ix, modifiers);
    }

    #[test]
    fn listing_puts_the_cursor_on_the_first_entry_and_selects_it() {
        let pane = pane(&["a", "b"]);
        assert_eq!(cursor(&pane), Some("a"));
        assert_eq!(selected(&pane), ["a"]);
    }

    #[test]
    fn the_cursor_and_the_selection_keep_their_names_across_a_reload() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.move_cursor(2);
        click(&mut pane, 0, CTRL);
        assert_eq!(cursor(&pane), Some("a"));
        assert_eq!(selected(&pane), ["a", "c"]);

        // A different directory order must not move the highlight off the entry
        // the user was looking at.
        pane.set_listing(
            Path::new("/tmp"),
            Ok(vec![entry("c"), entry("b"), entry("a")]),
        );
        assert_eq!(cursor(&pane), Some("a"));
        assert_eq!(selected(&pane), ["c", "a"]);

        // A name that went leaves the selection; the cursor stays on its
        // row, now another name's.
        pane.set_listing(Path::new("/tmp"), Ok(vec![entry("b"), entry("c")]));
        assert_eq!(cursor(&pane), Some("c"));
        assert_eq!(selected(&pane), ["c"]);

        // With nothing selected left, the cursor's row is.
        pane.set_listing(Path::new("/tmp"), Ok(vec![entry("x"), entry("y")]));
        assert_eq!(cursor(&pane), Some("y"));
        assert_eq!(selected(&pane), ["y"]);
    }

    #[test]
    fn the_cursor_wraps_at_both_ends() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.move_cursor(-1);
        assert_eq!(pane.cursor, Some(2));
        pane.move_cursor(1);
        assert_eq!(pane.cursor, Some(0));
    }

    #[test]
    fn moving_the_cursor_selects_its_row_alone() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.select_all();
        pane.move_cursor(1);
        assert_eq!(selected(&pane), ["b"]);
    }

    #[test]
    fn shift_with_the_arrows_selects_a_range_and_stops_at_the_ends() {
        let mut pane = pane(&["a", "b", "c", "d"]);
        pane.move_cursor(1);
        pane.extend_cursor(1);
        pane.extend_cursor(1);
        assert_eq!(selected(&pane), ["b", "c", "d"]);
        pane.extend_cursor(1);
        assert_eq!(cursor(&pane), Some("d"), "no wrap");
        pane.extend_cursor(-3);
        assert_eq!(selected(&pane), ["a", "b"], "back past the anchor");
    }

    #[test]
    fn a_click_picks_a_row_alone() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.select_all();
        click(&mut pane, 2, Modifiers::none());
        assert_eq!(cursor(&pane), Some("c"));
        assert_eq!(selected(&pane), ["c"]);
    }

    #[test]
    fn ctrl_click_adds_a_row_and_takes_it_out_again() {
        let mut pane = pane(&["a", "b", "c"]);
        click(&mut pane, 2, CTRL);
        assert_eq!(selected(&pane), ["a", "c"]);
        click(&mut pane, 0, CTRL);
        assert_eq!(selected(&pane), ["c"]);
        assert_eq!(cursor(&pane), Some("a"), "the cursor stays where clicked");
    }

    #[test]
    fn shift_click_selects_from_the_last_row_picked() {
        let mut pane = pane(&["a", "b", "c", "d", "e"]);
        click(&mut pane, 1, Modifiers::none());
        click(&mut pane, 3, SHIFT);
        assert_eq!(selected(&pane), ["b", "c", "d"]);
        click(&mut pane, 0, SHIFT);
        assert_eq!(selected(&pane), ["a", "b"], "the anchor stays");
        click(&mut pane, 4, CTRL);
        click(&mut pane, 2, SHIFT);
        assert_eq!(selected(&pane), ["c", "d", "e"], "ctrl-click moves it");
    }

    #[test]
    fn pressing_a_selected_row_keeps_the_selection_for_a_drag() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.select_all();
        pane.press(1, Modifiers::none());
        assert_eq!(selected(&pane), ["a", "b", "c"]);
        let dragged: Vec<String> = pane.dragged_from(1).into_iter().map(|e| e.name).collect();
        assert_eq!(dragged, ["a", "b", "c"]);
        // No release: it became a drag. A row outside the selection drags
        // alone.
        click(&mut pane, 0, CTRL);
        let dragged: Vec<String> = pane.dragged_from(0).into_iter().map(|e| e.name).collect();
        assert_eq!(dragged, ["a"]);
    }

    #[test]
    fn an_empty_listing_has_no_cursor() {
        let mut pane = FilesPane::new(PathBuf::from("/tmp"));
        pane.move_cursor(1);
        pane.extend_cursor(1);
        assert_eq!(pane.cursor, None);
        assert!(pane.cursor_entry().is_none());
        assert!(pane.selected_entries().is_empty());
    }

    #[test]
    fn an_error_replaces_the_listing() {
        let mut pane = pane(&["a"]);
        pane.set_listing(Path::new("/tmp"), Err("permission denied".into()));
        assert!(pane.entries().is_empty());
        assert_eq!(pane.cursor, None);
        assert!(pane.selected_entries().is_empty());
        assert!(matches!(pane.listing, Listing::Error(message) if message == "permission denied"));
    }

    #[test]
    fn an_empty_directory_is_empty_not_an_error() {
        let mut pane = pane(&["a"]);
        pane.set_listing(Path::new("/tmp"), Ok(Vec::new()));
        assert!(pane.entries().is_empty());
        assert!(matches!(pane.listing, Listing::Entries(entries) if entries.is_empty()));
        assert_eq!(pane.cursor, None);
    }

    /// A slow read of a directory the pane has already left must not land on
    /// top of the directory it moved to.
    #[test]
    fn a_listing_for_a_directory_already_left_is_dropped() {
        let mut pane = pane(&["a"]);
        pane.set_cwd(PathBuf::from("/new"));

        assert!(!pane.set_listing(Path::new("/tmp"), Ok(vec![entry("stale")])));
        assert!(pane.entries().is_empty());

        assert!(pane.set_listing(Path::new("/new"), Ok(vec![entry("fresh")])));
        assert_eq!(cursor(&pane), Some("fresh"));
    }
}
