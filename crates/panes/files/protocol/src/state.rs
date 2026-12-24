//! What a file pane shows: the folder, its listing, the rows shown of it,
//! and the cursor and the selection among them.
//!
//! Two things are picked out in a listing, and kept apart:
//!
//! - the **cursor**, the one row the arrow keys move and Enter opens;
//! - the **selection**, the rows a drag carries. Most of the time it is the
//!   cursor's row alone; Ctrl+click, Shift+click and Shift with the arrows
//!   make it more, and it can even leave the cursor's row out.
//!
//! The core decides each; the UI draws a copy of them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::entry::Entry;
use crate::view_options::ViewOptions;

/// What the listing is currently showing.
#[derive(Clone, Debug, Default)]
pub enum Listing {
    #[default]
    Empty,
    /// Shared, as each copy of the state has them.
    Entries(Arc<[Entry]>),
    /// The directory could not be read; the message is shown in place of the list.
    Error(String),
}

impl Listing {
    /// The entries, or none where there is no listing.
    pub fn entries(&self) -> &[Entry] {
        match self {
            Self::Entries(entries) => entries,
            Self::Empty | Self::Error(_) => &[],
        }
    }
}

impl From<Result<Vec<Entry>, String>> for Listing {
    fn from(read: Result<Vec<Entry>, String>) -> Self {
        match read {
            Ok(entries) => Self::Entries(entries.into()),
            Err(err) => Self::Error(err),
        }
    }
}

/// The folders shown beside the one listed, a column each, while the pane shows
/// columns; none otherwise. Each has its place in the path from the top to the
/// cursor, and so is called a level: the view options' columns are something
/// else.
#[derive(Clone, Debug, Default)]
pub struct Levels {
    /// The folders the one listed is in, from the top.
    pub above: Vec<Arc<Level>>,
    /// The folder under the cursor, if it is on one.
    pub below: Option<Arc<Level>>,
}

impl Levels {
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Level>> {
        self.above.iter().chain(&self.below)
    }
}

/// One folder shown beside the one listed.
#[derive(Clone, Debug)]
pub struct Level {
    pub dir: PathBuf,
    /// What is in it: empty until it is read.
    pub listing: Listing,
    /// The entries shown, in the order shown.
    pub rows: Vec<usize>,
    /// The entry that leads to the folder listed, in one it is in.
    pub on: Option<usize>,
}

impl Level {
    /// The entry in the row at `place`.
    pub fn row(&self, place: usize) -> Option<&Entry> {
        self.listing.entries().get(*self.rows.get(place)?)
    }

    /// The path that leads to the folder listed.
    pub fn on_path(&self) -> Option<&Path> {
        Some(&self.listing.entries().get(self.on?)?.path)
    }
}

/// One row shown: which entry, and what of its name the filter matched.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Index into the listing's entries.
    pub entry: usize,
    /// Byte offsets into the name of the characters the filter matched;
    /// empty without a filter.
    pub marks: Vec<usize>,
}

/// The listed directory, the cursor and the selection in it.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The directory being shown. Always absolute once resolved.
    pub cwd: PathBuf,
    pub listing: Listing,
    /// What the rows are narrowed to; empty for every row.
    pub filter: String,
    /// Whether the hidden names are among the rows, their order, and the
    /// columns beside the name.
    pub view: ViewOptions,
    /// The rows shown, in the order shown.
    pub rows: Vec<Row>,
    /// The entry the arrow keys move and Enter opens, always one shown;
    /// `None` before a listing has rows, or, with an empty cursor allowed
    /// (`[files] empty-cursor`), until the user puts it on one.
    pub cursor: Option<usize>,
    /// The entries selected, all of them shown.
    pub selection: BTreeSet<usize>,
    /// The path the header shows for the directory shown, where that is
    /// not the directory's own: an archive's, for its mount.
    pub shown_path: Option<PathBuf>,
    pub levels: Levels,
}

impl State {
    pub fn entries(&self) -> &[Entry] {
        self.listing.entries()
    }

    /// The rows shown, in the order shown.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// What the rows are narrowed to; empty when they are not.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// How the pane shows its listing: hidden names, order and columns.
    pub fn view_options(&self) -> ViewOptions {
        self.view
    }

    /// The name of entry `ix`.
    pub fn name(&self, ix: usize) -> Option<&str> {
        self.entries().get(ix).map(|entry| entry.name.as_str())
    }

    /// Where entry `ix` is among the rows shown.
    pub fn place(&self, ix: usize) -> Option<usize> {
        self.rows.iter().position(|row| row.entry == ix)
    }

    /// Where the cursor is among the rows shown.
    pub fn place_of_cursor(&self) -> Option<usize> {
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

    /// The directory shown as the header shows it: an archive's mount
    /// through the archive.
    pub fn display_path(&self) -> String {
        self.shown_path
            .as_ref()
            .unwrap_or(&self.cwd)
            .display()
            .to_string()
    }
}
