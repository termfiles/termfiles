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

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gpui::Modifiers;

use crate::fs::{self, Entry};
use crate::fuzzy::fuzzy_match;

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

/// What a listing's rows are put in order by, without a filter (which
/// orders them by how well they match). Directories come first whatever it
/// is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    /// By name, as the case folds.
    #[default]
    Name,
    /// By size, the smallest first; directories, which have none, by name.
    Size,
    /// By when they were last written to, the oldest first.
    Modified,
}

impl SortKey {
    /// The key as the header, the settings and a layout write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Modified => "modified",
        }
    }
}

/// The order a listing's rows go in: by `key`, the other way round when
/// `reverse`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub reverse: bool,
}

/// Which columns a listing's rows show beside the name, which they always
/// show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    /// How big a file is.
    pub size: bool,
    /// When it was last written to.
    pub modified: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            size: true,
            modified: true,
        }
    }
}

impl Columns {
    /// The names of the columns shown, as the settings and a layout write
    /// them, in the order they are drawn.
    pub fn names(self) -> Vec<&'static str> {
        [(self.size, "size"), (self.modified, "modified")]
            .into_iter()
            .filter_map(|(shown, name)| shown.then_some(name))
            .collect()
    }
}

/// How a pane shows its listing: whether with the hidden names, in what
/// order, and with which columns. Each pane has its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewOptions {
    /// Whether names starting with `.` are shown.
    pub show_hidden: bool,
    /// The order the rows go in without a filter.
    pub sort: Sort,
    /// The columns shown beside the name.
    pub columns: Columns,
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
    /// Whether names starting with `.` are shown.
    show_hidden: bool,
    /// The order the rows go in without a filter.
    sort: Sort,
    /// The columns shown beside the name.
    columns: Columns,
    /// The rows shown, in the order shown.
    rows: Vec<Row>,
    /// The entry the arrow keys move and Enter opens; always one shown.
    pub cursor: Option<usize>,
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
            show_hidden: true,
            sort: Sort::default(),
            columns: Columns::default(),
            rows: Vec::new(),
            cursor: None,
            selection: BTreeSet::new(),
            anchor: None,
            pressed: None,
            arriving_on: None,
            wanted: None,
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

    /// Whether names starting with `.` are shown.
    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// Show the names starting with `.`, or leave them out.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.regroup(None, None, |pane| pane.show_hidden = show);
    }

    /// The order the rows go in without a filter.
    pub fn sort(&self) -> Sort {
        self.sort
    }

    /// Put the rows in `sort`'s order.
    pub fn set_sort(&mut self, sort: Sort) {
        self.regroup(None, None, |pane| pane.sort = sort);
    }

    /// The columns shown beside the name.
    pub fn columns(&self) -> Columns {
        self.columns
    }

    /// Show `columns` beside the name. The rows stay as they are: a column
    /// left out still sorts them, by Files: Sort by Size, say.
    pub fn set_columns(&mut self, columns: Columns) {
        self.columns = columns;
    }

    /// How the pane shows its listing, all of it.
    pub fn view_options(&self) -> ViewOptions {
        ViewOptions {
            show_hidden: self.show_hidden,
            sort: self.sort,
            columns: self.columns,
        }
    }

    /// Show the listing as `view` says, the rows worked out again once.
    pub fn set_view_options(&mut self, view: ViewOptions) {
        self.regroup(None, None, |pane| {
            pane.show_hidden = view.show_hidden;
            pane.sort = view.sort;
            pane.columns = view.columns;
        });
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
        // it (or the last one); a first listing puts it at the top.
        let new_cursor = cursor.and_then(|name| find(&name)).or_else(|| {
            let last = rows.len().checked_sub(1)?;
            Some(rows[old_place.unwrap_or(0).min(last)].entry)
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

    /// Show `dir` in place of the directory in view, nothing picked or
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

    /// What the rows are narrowed to; empty when they are not.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Narrow the rows to the names matching `filter`, best first, with
    /// the cursor on the best; an empty filter shows every row again, the
    /// cursor staying where it was.
    pub fn set_filter(&mut self, filter: &str) {
        if filter == self.filter {
            return;
        }
        self.filter = filter.to_owned();
        self.pressed = None;
        let cursor = self.cursor;
        self.match_rows();
        let shown = |ix: &usize| self.rows.iter().any(|row| row.entry == *ix);
        let cursor = match cursor.filter(shown) {
            Some(ix) if self.filter.is_empty() => Some(ix),
            _ => self.rows.first().map(|row| row.entry),
        };
        match cursor {
            Some(ix) => self.pick(ix),
            None => {
                self.cursor = None;
                self.anchor = None;
                self.selection.clear();
            }
        }
        self.scroll_to_cursor();
    }

    /// Work out the rows shown from the entries and the filter.
    fn match_rows(&mut self) {
        let entries = match &self.listing {
            Listing::Entries(entries) => entries.as_slice(),
            _ => &[],
        };
        let shown = |it: &Entry| self.show_hidden || !it.name.starts_with('.');
        if self.filter.is_empty() {
            let mut order: Vec<usize> = (0..entries.len())
                .filter(|&ix| shown(&entries[ix]))
                .collect();
            order.sort_by(|&a, &b| row_order(self.sort, entries, a, b));
            self.rows = order
                .into_iter()
                .map(|entry| Row {
                    entry,
                    marks: Vec::new(),
                })
                .collect();
            return;
        }
        let mut matched: Vec<(i32, usize, Row)> = entries
            .iter()
            .enumerate()
            .filter(|(_, it)| shown(it))
            .filter_map(|(entry, it)| {
                let found = fuzzy_match(&self.filter, &it.name)?;
                let row = Row {
                    entry,
                    marks: found.positions,
                };
                Some((found.score, it.name.len(), row))
            })
            .collect();
        // Best first; between equals, the shorter name, then the listing's
        // own order (directories first, by name).
        matched.sort_by(|a, b| (b.0, a.1, a.2.entry).cmp(&(a.0, b.1, b.2.entry)));
        self.rows = matched.into_iter().map(|(_, _, row)| row).collect();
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

    /// The entry under the cursor.
    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.entries().get(self.cursor?)
    }

    pub fn is_selected(&self, ix: usize) -> bool {
        self.selection.contains(&ix)
    }

    /// The selected entries, in the order shown.
    pub fn selected_entries(&self) -> Vec<&Entry> {
        let entries = self.entries();
        self.rows
            .iter()
            .filter(|row| self.is_selected(row.entry))
            .filter_map(|row| entries.get(row.entry))
            .collect()
    }

    /// What dragging entry `ix` carries: the whole selection when it is in
    /// it, else the entry alone.
    pub fn dragged_from(&self, ix: usize) -> Vec<Entry> {
        if self.is_selected(ix) {
            self.selected_entries().into_iter().cloned().collect()
        } else {
            self.entries().get(ix).cloned().into_iter().collect()
        }
    }

    /// Put the cursor on entry `ix`, picking it alone.
    fn pick(&mut self, ix: usize) {
        self.cursor = Some(ix);
        self.anchor = Some(ix);
        self.selection = BTreeSet::from([ix]);
    }

    /// Put the cursor on entry `ix`, selecting every row shown from the
    /// anchor to it.
    fn reach(&mut self, ix: usize) {
        let Some(to) = self.place(ix) else {
            return;
        };
        let from = self
            .anchor
            .and_then(|anchor| self.place(anchor))
            .unwrap_or(to);
        self.cursor = Some(ix);
        self.selection = self.rows[from.min(to)..=from.max(to)]
            .iter()
            .map(|row| row.entry)
            .collect();
    }

    fn scroll_to_cursor(&self) {
        if let Some(place) = self.place_of_cursor() {
            self.scroll
                .scroll_to_item(place, gpui::ScrollStrategy::Center);
        }
    }

    /// Move the cursor by `delta` rows, picking the row it lands on alone.
    /// Wraps at both ends.
    pub fn move_cursor(&mut self, delta: isize) {
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let current = self.place_of_cursor().unwrap_or(0) as isize;
        // Wrapping keeps `j` at the bottom jumping to the top, which is what
        // arrow-key navigation in a short listing wants.
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.pick(self.rows[next].entry);
        self.scroll_to_cursor();
    }

    /// Move the cursor by `delta` rows, selecting every row from the anchor
    /// to where it lands. Stops at the ends rather than wrapping, which
    /// would turn the range inside out.
    pub fn extend_cursor(&mut self, delta: isize) {
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let Some(current) = self.place_of_cursor() else {
            return self.move_cursor(0);
        };
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.reach(self.rows[next].entry);
        self.scroll_to_cursor();
    }

    /// Move the cursor by `delta` rows, picking the row it lands on alone,
    /// and stopping at the ends: a jump of a page, not a step that wraps.
    pub fn jump_cursor(&mut self, delta: isize) {
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let current = self.place_of_cursor().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, len as isize - 1) as usize;
        self.pick(self.rows[next].entry);
        self.scroll_to_cursor();
    }

    /// Put the cursor on the first row shown, or the last.
    pub fn cursor_to_end(&mut self, last: bool) {
        let delta = if last { isize::MAX / 2 } else { isize::MIN / 2 };
        self.jump_cursor(delta);
    }

    /// How many rows the list shows at once, as last drawn; 10 before it
    /// has been.
    pub fn page_rows(&self) -> usize {
        let height = f32::from(self.scroll.0.borrow().base_handle.bounds().size.height);
        let rows = (height / crate::view::ROW_HEIGHT).floor() as usize;
        if rows == 0 { 10 } else { rows }
    }

    /// Add the cursor's row to the selection, or take it out, and step the
    /// cursor down to the next row (staying on the last), the selection kept.
    pub fn toggle_and_step(&mut self) {
        let Some(ix) = self.cursor else {
            return;
        };
        if !self.selection.remove(&ix) {
            self.selection.insert(ix);
        }
        let place = self.place(ix).unwrap_or(0);
        if let Some(next) = self.rows.get(place + 1) {
            self.cursor = Some(next.entry);
        }
        self.anchor = self.cursor;
        self.scroll_to_cursor();
    }

    /// Select every row shown.
    pub fn select_all(&mut self) {
        self.selection = self.rows.iter().map(|row| row.entry).collect();
    }

    /// Select the cursor's row alone again.
    pub fn select_cursor_only(&mut self) {
        if let Some(ix) = self.cursor {
            self.pick(ix);
        }
    }

    /// The right button pressed on entry `ix`'s row, for its menu: the menu
    /// acts on the cursor, so it goes there, keeping the selection if the row
    /// is in it and picking the row alone if not.
    pub fn point_at(&mut self, ix: usize) {
        if self.place(ix).is_none() {
            return;
        }
        if self.is_selected(ix) {
            self.cursor = Some(ix);
        } else {
            self.pick(ix);
        }
    }

    /// The left button pressed on entry `ix`'s row, `modifiers` held: Shift
    /// selects from the anchor to it, Ctrl adds it to the selection, and on
    /// its own a press picks it alone. On a row already selected, Ctrl and a
    /// plain press wait for the release: see [`Self::release`].
    pub fn press(&mut self, ix: usize, modifiers: Modifiers) {
        self.pressed = None;
        if self.place(ix).is_none() {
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

    /// The left button released on entry `ix`'s row without the press
    /// having become a drag. A press on a row that was selected acts now:
    /// with Ctrl the row leaves the selection, without it the row is picked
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

/// How `a` and `b` go by `sort`: directories first, then by its key; a tie
/// is left to the listing's own order (by name), which the entries come in.
fn sort_order(sort: Sort, a: &Entry, b: &Entry) -> std::cmp::Ordering {
    let dirs_first = b.kind.is_dir().cmp(&a.kind.is_dir());
    let by_key = match sort.key {
        // The entries are in name order already.
        SortKey::Name => std::cmp::Ordering::Equal,
        SortKey::Size if a.kind.is_dir() => std::cmp::Ordering::Equal,
        SortKey::Size => a.len.cmp(&b.len),
        // A time the filesystem would not give goes last.
        SortKey::Modified => match (a.modified, b.modified) {
            (Some(a), Some(b)) => a.cmp(&b),
            (a, b) => b.is_some().cmp(&a.is_some()),
        },
    };
    // Reversing turns the key round, but not the directories.
    let by_key = if sort.reverse {
        by_key.reverse()
    } else {
        by_key
    };
    dirs_first.then(by_key)
}

/// How the entries at `a` and `b` go by `sort`, a tie by [`sort_order`] left
/// to where they are in the listing: by name, the other way round for a
/// reversed sort by name.
fn row_order(sort: Sort, entries: &[Entry], a: usize, b: usize) -> std::cmp::Ordering {
    let by_name = if sort.reverse && sort.key == SortKey::Name {
        b.cmp(&a)
    } else {
        a.cmp(&b)
    };
    sort_order(sort, &entries[a], &entries[b]).then(by_name)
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
            modified: None,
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
    fn the_right_button_moves_the_cursor_keeping_a_selection_it_lands_in() {
        let mut pane = pane(&["a", "b", "c"]);
        click(&mut pane, 1, SHIFT);
        pane.point_at(0);
        assert_eq!(cursor(&pane), Some("a"));
        assert_eq!(selected(&pane), ["a", "b"]);
        pane.point_at(2);
        assert_eq!(selected(&pane), ["c"]);
    }

    #[test]
    fn a_jump_stops_at_the_ends_and_space_toggles_and_steps() {
        let mut pane = pane(&["a", "b", "c", "d"]);
        pane.jump_cursor(10);
        assert_eq!(cursor(&pane), Some("d"), "no wrap");
        pane.cursor_to_end(false);
        assert_eq!(cursor(&pane), Some("a"));
        pane.cursor_to_end(true);
        assert_eq!(cursor(&pane), Some("d"));
        pane.cursor_to_end(false);

        // "a" is selected as the cursor's row: Space takes it out.
        pane.toggle_and_step();
        assert_eq!(selected(&pane), Vec::<&str>::new());
        assert_eq!(cursor(&pane), Some("b"));
        pane.toggle_and_step();
        pane.toggle_and_step();
        assert_eq!(selected(&pane), ["b", "c"]);
        assert_eq!(cursor(&pane), Some("d"));
        pane.toggle_and_step();
        pane.toggle_and_step();
        assert_eq!(
            selected(&pane),
            ["b", "c"],
            "d in, then out again, on the last"
        );
        assert_eq!(cursor(&pane), Some("d"));
        assert_eq!(pane.page_rows(), 10, "not drawn yet");
    }

    #[test]
    fn going_up_lands_on_the_directory_come_out_of() {
        let mut pane = FilesPane::new(PathBuf::from("/a/b/c"));
        pane.set_cwd(PathBuf::from("/a"));
        pane.set_listing(
            Path::new("/a"),
            Ok(vec![entry("alpha"), entry("b"), entry("zeta")]),
        );
        assert_eq!(cursor(&pane), Some("b"));
        assert_eq!(selected(&pane), ["b"]);

        // Back down the way it came, the next step along it.
        pane.set_cwd(PathBuf::from("/a/b"));
        pane.set_listing(Path::new("/a/b"), Ok(vec![entry("a"), entry("c")]));
        assert_eq!(cursor(&pane), Some("c"));
        // Up twice and down again: still known.
        pane.set_cwd(PathBuf::from("/"));
        pane.set_listing(Path::new("/"), Ok(vec![entry("a"), entry("z")]));
        assert_eq!(cursor(&pane), Some("a"));
        pane.set_cwd(PathBuf::from("/a"));
        pane.set_listing(Path::new("/a"), Ok(vec![entry("alpha"), entry("b")]));
        assert_eq!(cursor(&pane), Some("b"));

        // Off the trail (to a sibling), or past its end, starts at the top,
        // and the trail is where the pane is now.
        pane.set_cwd(PathBuf::from("/a/zeta"));
        pane.set_listing(Path::new("/a/zeta"), Ok(vec![entry("one"), entry("two")]));
        assert_eq!(cursor(&pane), Some("one"));
        pane.set_cwd(PathBuf::from("/elsewhere"));
        pane.set_listing(Path::new("/elsewhere"), Ok(vec![entry("x"), entry("zeta")]));
        assert_eq!(cursor(&pane), Some("x"));
    }

    #[test]
    fn the_cursor_goes_to_a_name_wanted_once_a_listing_has_it() {
        let mut pane = pane(&["a", "b"]);
        pane.put_cursor_on("b");
        assert_eq!(cursor(&pane), Some("b"));
        pane.put_cursor_on("new");
        assert_eq!(cursor(&pane), Some("b"), "not there yet");
        pane.set_listing(
            Path::new("/tmp"),
            Ok(vec![entry("a"), entry("b"), entry("new")]),
        );
        assert_eq!(cursor(&pane), Some("new"));
        assert_eq!(selected(&pane), ["new"]);
        let targets: Vec<&str> = pane.targets().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(targets, ["new"]);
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

    fn shown(pane: &FilesPane) -> Vec<&str> {
        pane.rows()
            .iter()
            .map(|row| pane.entries()[row.entry].name.as_str())
            .collect()
    }

    #[test]
    fn a_filter_shows_the_matching_names_best_first_with_the_cursor_on_the_best() {
        let mut pane = pane(&["Cargo.lock", "Cargo.toml", "crates", "README.md"]);
        pane.move_cursor(3);
        pane.set_filter("cr");
        assert_eq!(shown(&pane), ["crates", "Cargo.lock", "Cargo.toml"]);
        assert_eq!(cursor(&pane), Some("crates"));
        assert_eq!(selected(&pane), ["crates"]);
        assert_eq!(pane.rows()[0].marks, [0, 1]);

        pane.set_filter("zzz");
        assert!(shown(&pane).is_empty());
        assert_eq!(pane.cursor, None);
        assert!(pane.selected_entries().is_empty());
    }

    #[test]
    fn clearing_the_filter_shows_every_row_and_keeps_the_cursor() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.set_filter("c");
        pane.set_filter("");
        assert_eq!(shown(&pane), ["a", "b", "c"]);
        assert_eq!(cursor(&pane), Some("c"));
    }

    #[test]
    fn keys_and_ranges_go_by_the_rows_shown() {
        let mut pane = pane(&["ab", "b", "xab", "yab"]);
        pane.set_filter("ab");
        assert_eq!(shown(&pane), ["ab", "xab", "yab"]);
        pane.move_cursor(1);
        assert_eq!(cursor(&pane), Some("xab"));
        pane.extend_cursor(1);
        assert_eq!(selected(&pane), ["xab", "yab"]);
        pane.select_all();
        assert_eq!(selected(&pane), ["ab", "xab", "yab"], "not the hidden b");
        pane.move_cursor(1);
        assert_eq!(cursor(&pane), Some("ab"), "wraps among the rows shown");
    }

    #[test]
    fn a_reread_keeps_the_filter() {
        let mut pane = pane(&["note", "other"]);
        pane.set_filter("no");
        pane.set_listing(
            Path::new("/tmp"),
            Ok(vec![entry("new-note"), entry("note"), entry("other")]),
        );
        assert_eq!(shown(&pane), ["note", "new-note"]);
        assert_eq!(cursor(&pane), Some("note"));

        pane.set_cwd(PathBuf::from("/elsewhere"));
        assert_eq!(pane.filter(), "", "a move clears it");
    }

    /// An entry with a size and a time, a directory when `dir`.
    fn sized(name: &str, dir: bool, len: u64, secs: u64) -> Entry {
        Entry {
            kind: if dir {
                crate::fs::Kind::Directory
            } else {
                crate::fs::Kind::File
            },
            len,
            modified: Some(
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs),
            ),
            ..entry(name)
        }
    }

    #[test]
    fn hidden_names_come_and_go_and_the_cursor_keeps_its_name() {
        let mut pane = pane(&[".config", "a", "b"]);
        pane.move_cursor(2);
        assert_eq!(cursor(&pane), Some("b"));
        pane.set_show_hidden(false);
        assert_eq!(shown(&pane), ["a", "b"]);
        assert_eq!(cursor(&pane), Some("b"));
        pane.set_filter("c");
        assert!(
            shown(&pane).is_empty(),
            "the filter does not find it either"
        );
        pane.set_filter("");
        pane.set_show_hidden(true);
        assert_eq!(shown(&pane), [".config", "a", "b"]);
    }

    #[test]
    fn rows_sort_by_name_size_or_time_with_directories_first() {
        let mut pane = FilesPane::new(PathBuf::from("/tmp"));
        // As the listing comes, by name, directories first.
        pane.set_listing(
            Path::new("/tmp"),
            Ok(vec![
                sized("docs", true, 0, 30),
                sized("src", true, 0, 10),
                sized("big", false, 900, 20),
                sized("new", false, 50, 40),
                sized("small", false, 5, 0),
            ]),
        );
        let by = |key, reverse| Sort { key, reverse };
        pane.set_sort(by(SortKey::Name, true));
        assert_eq!(shown(&pane), ["src", "docs", "small", "new", "big"]);
        pane.set_sort(by(SortKey::Size, false));
        assert_eq!(
            shown(&pane),
            ["docs", "src", "small", "new", "big"],
            "directories by name"
        );
        pane.set_sort(by(SortKey::Size, true));
        assert_eq!(shown(&pane), ["docs", "src", "big", "new", "small"]);
        pane.set_sort(by(SortKey::Modified, false));
        assert_eq!(shown(&pane), ["src", "docs", "small", "big", "new"]);
        pane.set_sort(by(SortKey::Modified, true));
        assert_eq!(shown(&pane), ["docs", "src", "new", "big", "small"]);
        assert_eq!(pane.sort(), by(SortKey::Modified, true));
    }
}
