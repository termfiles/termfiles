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
//!
//! A **filter** narrows the rows shown to the names that fuzzily match it,
//! best first (see [`crate::fuzzy`]). The cursor and the selection stay
//! among the rows shown, and the arrow keys and Shift ranges go by the order
//! shown.
//!
//! Without a filter, the rows go in the order the pane's [`ViewOptions`] say,
//! which also say whether the hidden names are among them (see
//! [`crate::view_options`]).
//!
//! The filter is worked in [`filter`], and the cursor and the selection
//! are moved in [`selection`].

mod filter;
mod selection;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::fs::{self, Entry};
use crate::view_options::ViewOptions;

/// What the listing is currently showing.
#[derive(Clone)]
pub enum Listing {
    Empty,
    Entries(Vec<Entry>),
    /// The directory could not be read; the message is shown in place of the list.
    Error(String),
}

/// One row shown: which entry, and what of its name the filter matched.
#[derive(Clone, Debug)]
pub struct Row {
    /// Index into the listing's entries.
    pub entry: usize,
    /// Byte offsets into the name of the characters the filter matched;
    /// empty without a filter.
    pub marks: Vec<usize>,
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
    /// What the rows are narrowed to; empty for every row.
    filter: String,
    /// Whether the hidden names are among the rows, their order, and the
    /// columns beside the name.
    view: ViewOptions,
    /// The rows shown, in the order shown.
    rows: Vec<Row>,
    /// The entry the arrow keys move and Enter opens, always one shown;
    /// `None` before a listing has rows, or, with an empty cursor allowed
    /// (see [`Self::set_empty_cursor`]), until the user puts it on one.
    pub cursor: Option<usize>,
    /// Whether the cursor may be on no entry (`[files] empty-cursor`): a
    /// listing shown starts with it on none rather than on the top row,
    /// and [`Self::clear_cursor`] takes it off. See [`Self::set_empty_cursor`].
    empty_cursor: bool,
    /// Whether a row took the last press: the list, under the rows, takes
    /// it after them and so learns the press was on no row. See
    /// [`Self::press_beside_rows`].
    row_pressed: bool,
    /// Whether the user has moved the cursor to another entry since
    /// [`Self::take_hand_move`] last asked; see [`Self::by_hand`].
    moved_by_hand: bool,
    /// The entries selected, all of them shown.
    selection: BTreeSet<usize>,
    /// Where a Shift range starts: the entry last picked without Shift.
    anchor: Option<usize>,
    /// An entry pressed while it was already selected. What the press does
    /// to the selection waits for the release, since the press may instead
    /// be the start of dragging the whole selection.
    pressed: Option<usize>,
    /// The deepest directory along the way the pane has come: moving up
    /// keeps it, so the way back down is still known; moving anywhere else
    /// (down past it, or off it) makes it where the pane is.
    trail: PathBuf,
    /// The name to put the cursor on when the listing of a directory just
    /// moved to arrives: the next step along the trail, if it goes on below.
    arriving_on: Option<String>,
    /// A name the cursor is to go to once the next listing has it: one just
    /// made or renamed. See [`Self::put_cursor_on`].
    wanted: Option<String>,
    /// The path the header shows for the directory shown, where that is
    /// not the directory's own: an archive's, for its mount. See
    /// [`Self::set_shown_path`].
    shown_path: Option<PathBuf>,
    /// Kept so the view can ask for a repaint without going through the parent.
    pub scroll: gpui::UniformListScrollHandle,
}

impl FilesPane {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            trail: cwd.clone(),
            cwd,
            listing: Listing::Empty,
            filter: String::new(),
            view: ViewOptions {
                show_hidden: true,
                ..ViewOptions::default()
            },
            rows: Vec::new(),
            cursor: None,
            moved_by_hand: false,
            empty_cursor: false,
            row_pressed: false,
            selection: BTreeSet::new(),
            anchor: None,
            pressed: None,
            arriving_on: None,
            wanted: None,
            shown_path: None,
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }

    /// Apply a freshly read listing of `dir`, keeping the cursor and the
    /// selection on the same names where they are still shown.
    ///
    /// Reads finish in any order, so a listing for a directory the pane has
    /// since left is dropped: otherwise a slow read of the old directory that
    /// lands after the new one would show the old contents under the new
    /// path. Returns whether the listing was applied.
    pub fn set_listing(&mut self, dir: &Path, result: Result<Vec<Entry>, String>) -> bool {
        if dir != self.cwd {
            return false;
        }
        let arriving_on = self.arriving_on.take();
        let wanted = self.wanted.take();
        self.regroup(wanted, arriving_on, |pane| {
            pane.listing = match result {
                Ok(entries) => Listing::Entries(entries),
                Err(err) => Listing::Error(err),
            };
        });
        true
    }

    /// Let the cursor be on no entry (`[files] empty-cursor`), or not: a
    /// listing shown then starts with it on none rather than on the top
    /// row, and [`Self::clear_cursor`] takes it off. Set before the first
    /// listing arrives.
    pub fn set_empty_cursor(&mut self, empty: bool) {
        self.empty_cursor = empty;
    }

    /// How the pane shows its listing: hidden names, order and columns.
    pub fn view_options(&self) -> ViewOptions {
        self.view
    }

    /// Show the listing as `view` says, keeping the cursor and the
    /// selection on their names where they are still shown. A column left
    /// out leaves the rows as they are: it still sorts them, by Files: Sort
    /// by Size, say.
    pub fn set_view_options(&mut self, view: ViewOptions) {
        self.regroup(None, None, |pane| pane.view = view);
    }

    /// Make `change` to what the rows are worked out from, and work them out
    /// again, keeping the cursor and the selection on the same names where
    /// they are still shown. `wanted` is a name to put the cursor on ahead
    /// of the one it is on, picked alone; `fallback` one for a cursor that
    /// was on nothing.
    fn regroup(
        &mut self,
        wanted: Option<String>,
        fallback: Option<String>,
        change: impl FnOnce(&mut Self),
    ) {
        let wanted_name = wanted.clone();
        let name = |ix: Option<usize>| ix.and_then(|ix| self.name(ix)).map(str::to_owned);
        let (cursor, anchor) = (
            wanted.or_else(|| name(self.cursor)).or(fallback),
            name(self.anchor),
        );
        let selection: Vec<String> = self
            .selection
            .iter()
            .filter_map(|&ix| self.name(ix).map(str::to_owned))
            .collect();
        let old_place = self.place_of_cursor();
        self.pressed = None;
        change(self);
        self.match_rows();
        let (rows, entries) = (&self.rows, self.entries());
        let find = |name: &str| {
            rows.iter()
                .map(|row| row.entry)
                .find(|&ix| entries[ix].name == name)
        };
        // A cursor whose row went stays at its place, on the row that took
        // it (or the last one); a first listing puts it at the top, or, where
        // the cursor may be empty, on nothing.
        let on_nothing = cursor.is_none() && self.empty_cursor;
        let new_cursor = cursor.and_then(|name| find(&name)).or_else(|| {
            let last = rows.len().checked_sub(1)?;
            (!on_nothing).then(|| rows[old_place.unwrap_or(0).min(last)].entry)
        });
        let new_anchor = anchor.and_then(|name| find(&name)).or(new_cursor);
        let new_selection = selection.iter().filter_map(|name| find(name)).collect();
        self.cursor = new_cursor;
        self.anchor = new_anchor;
        self.selection = new_selection;
        // A name wanted and found is picked alone, as a click would.
        if wanted_name.is_some()
            && wanted_name.as_deref() == self.cursor.and_then(|ix| self.name(ix))
        {
            self.selection = self.cursor.into_iter().collect();
            self.anchor = self.cursor;
        }
        // With nothing it held left, the selection is the cursor's row, as it
        // is when a listing is first shown.
        if self.selection.is_empty() {
            self.selection.extend(self.cursor);
        }
    }

    /// Show `dir` in place of the directory shown, nothing picked or
    /// filtered in it until its listing arrives. Where the trail goes on below
    /// `dir`, the cursor then lands on its next step: from `/a/b/c` up to `/a`
    /// on `b`, and back down to `/a/b` on `c`. Elsewhere it starts at the top.
    pub fn set_cwd(&mut self, dir: PathBuf) {
        if !self.trail.starts_with(&dir) {
            self.trail = dir.clone();
        }
        self.arriving_on = self
            .trail
            .strip_prefix(&dir)
            .ok()
            .and_then(|below| below.components().next())
            .map(|child| child.as_os_str().to_string_lossy().into_owned());
        self.cwd = dir;
        self.shown_path = None;
        self.listing = Listing::Empty;
        self.filter.clear();
        self.rows.clear();
        self.cursor = None;
        self.anchor = None;
        self.pressed = None;
        self.selection.clear();
    }

    /// Put the cursor on the row named `name`, picking it alone: now if it is
    /// shown, else when a listing next has it (a file just made, which the
    /// listing has not been read again with yet).
    pub fn put_cursor_on(&mut self, name: &str) {
        let found = self
            .rows
            .iter()
            .map(|row| row.entry)
            .find(|&ix| self.name(ix) == Some(name));
        match found {
            Some(ix) => {
                self.pick(ix);
                self.scroll_to_cursor();
            }
            None => self.wanted = Some(name.to_owned()),
        }
    }

    /// What an operation on "these files" takes: the selection, or the row
    /// under the cursor when nothing is selected.
    pub fn targets(&self) -> Vec<&Entry> {
        let selected = self.selected_entries();
        if selected.is_empty() {
            self.cursor_entry().into_iter().collect()
        } else {
            selected
        }
    }

    pub fn entries(&self) -> &[Entry] {
        match &self.listing {
            Listing::Entries(entries) => entries,
            _ => &[],
        }
    }

    /// The rows shown, in the order shown.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    fn name(&self, ix: usize) -> Option<&str> {
        self.entries().get(ix).map(|entry| entry.name.as_str())
    }

    /// Where entry `ix` is among the rows shown.
    fn place(&self, ix: usize) -> Option<usize> {
        self.rows.iter().position(|row| row.entry == ix)
    }

    fn place_of_cursor(&self) -> Option<usize> {
        self.place(self.cursor?)
    }

    /// The directory shown as the header shows it (see
    /// [`Self::set_shown_path`]), without reading it.
    pub fn display_path(&self) -> String {
        self.shown_path
            .as_ref()
            .unwrap_or(&self.cwd)
            .display()
            .to_string()
    }

    /// Show `path` for the directory shown, in place of its own, until the
    /// pane moves: what the directory stands for, such as the archive a
    /// mount is of.
    pub fn set_shown_path(&mut self, path: PathBuf) {
        self.shown_path = (path != self.cwd).then_some(path);
    }
}

/// Read a directory and turn failures into a message the UI can show.
pub fn read_listing(dir: &Path) -> Result<Vec<Entry>, String> {
    fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))
}
