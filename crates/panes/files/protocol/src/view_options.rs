//! How a file pane shows its listing, apart from what is in it: as a list, a
//! grid or columns, whether the hidden names are among the rows, the order they go in,
//! and the columns beside each name ([`ViewOptions`]). Each pane has its own; the listing
//! (in the core) works its rows out by them.

use crate::entry::Entry;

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

/// How the entries are laid out. Their order is the same whichever it is: a
/// grid's goes along each line, then on to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrangement {
    /// A row each, the columns beside the name.
    #[default]
    List,
    /// A tile each, its icon over its name, as many side by side as fit.
    Grid,
    /// A row each, the name alone, with the folders it is in beside it, and what
    /// is in the folder under the cursor (see `Levels`).
    Columns,
}

impl Arrangement {
    /// The arrangement as the settings and a layout write it (`view`).
    pub fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Grid => "grid",
            Self::Columns => "columns",
        }
    }
}

/// How a pane shows its listing: laid out how, whether with the hidden
/// names, in what order, with which columns, and whether with a preview. Each pane has its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewOptions {
    /// Whether the entries are a list, a grid or columns.
    pub arrangement: Arrangement,
    /// Whether names starting with `.` are shown.
    pub show_hidden: bool,
    /// The order the rows go in without a filter.
    pub sort: Sort,
    /// The columns shown beside the name, in a list.
    pub columns: Columns,
    /// Whether the file under the cursor is previewed after the last column, in
    /// columns.
    pub preview: bool,
}

impl ViewOptions {
    /// Whether `entry` is among the rows: a hidden name only when they are
    /// shown.
    pub fn shows(self, entry: &Entry) -> bool {
        self.show_hidden || !entry.name.starts_with('.')
    }
}
