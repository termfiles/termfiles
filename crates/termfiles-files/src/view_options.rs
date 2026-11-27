//! How a file pane shows its listing, apart from what is in it: whether the
//! hidden names are among the rows, the order they go in, and the columns
//! beside each name ([`ViewOptions`]). Each pane has its own; the listing
//! ([`crate::listing`]) works its rows out by them.

use std::cmp::Ordering;

use crate::fs::Entry;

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

impl ViewOptions {
    /// Whether `entry` is among the rows: a hidden name only when they are
    /// shown.
    pub(crate) fn shows(self, entry: &Entry) -> bool {
        self.show_hidden || !entry.name.starts_with('.')
    }
}

/// How `a` and `b` go by `sort`: directories first, then by its key; a tie
/// is left to the listing's own order (by name), which the entries come in.
fn sort_order(sort: Sort, a: &Entry, b: &Entry) -> Ordering {
    let dirs_first = b.kind.is_dir().cmp(&a.kind.is_dir());
    let by_key = match sort.key {
        // The entries are in name order already.
        SortKey::Name => Ordering::Equal,
        SortKey::Size if a.kind.is_dir() => Ordering::Equal,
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
pub(crate) fn row_order(sort: Sort, entries: &[Entry], a: usize, b: usize) -> Ordering {
    let by_name = if sort.reverse && sort.key == SortKey::Name {
        b.cmp(&a)
    } else {
        a.cmp(&b)
    };
    sort_order(sort, &entries[a], &entries[b]).then(by_name)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::fs::Kind;

    /// An entry with a size and a time, a directory when `dir`.
    fn sized(name: &str, dir: bool, len: u64, secs: u64) -> Entry {
        Entry {
            name: name.to_string(),
            path: PathBuf::from("/tmp").join(name),
            kind: if dir { Kind::Directory } else { Kind::File },
            len,
            ok: true,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
        }
    }

    /// The names of `entries` in `sort`'s order.
    fn sorted(sort: Sort, entries: &[Entry]) -> Vec<&str> {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|&a, &b| row_order(sort, entries, a, b));
        order
            .into_iter()
            .map(|ix| entries[ix].name.as_str())
            .collect()
    }

    #[test]
    fn rows_sort_by_name_size_or_time_with_directories_first() {
        // As a listing comes, by name, directories first.
        let entries = [
            sized("docs", true, 0, 30),
            sized("src", true, 0, 10),
            sized("big", false, 900, 20),
            sized("new", false, 50, 40),
            sized("small", false, 5, 0),
        ];
        let by = |key, reverse| Sort { key, reverse };
        assert_eq!(
            sorted(by(SortKey::Name, false), &entries),
            ["docs", "src", "big", "new", "small"]
        );
        assert_eq!(
            sorted(by(SortKey::Name, true), &entries),
            ["src", "docs", "small", "new", "big"]
        );
        assert_eq!(
            sorted(by(SortKey::Size, false), &entries),
            ["docs", "src", "small", "new", "big"],
            "directories by name"
        );
        assert_eq!(
            sorted(by(SortKey::Size, true), &entries),
            ["docs", "src", "big", "new", "small"]
        );
        assert_eq!(
            sorted(by(SortKey::Modified, false), &entries),
            ["src", "docs", "small", "big", "new"]
        );
        assert_eq!(
            sorted(by(SortKey::Modified, true), &entries),
            ["docs", "src", "new", "big", "small"]
        );
    }

    #[test]
    fn a_time_the_filesystem_would_not_give_goes_last() {
        let entries = [
            Entry {
                modified: None,
                ..sized("unknown", false, 0, 0)
            },
            sized("known", false, 0, 5),
        ];
        let by_time = Sort {
            key: SortKey::Modified,
            reverse: false,
        };
        assert_eq!(sorted(by_time, &entries), ["known", "unknown"]);
    }

    #[test]
    fn hidden_names_are_shown_only_when_asked_and_columns_name_themselves() {
        let hidden = Entry {
            modified: None,
            ..sized(".config", false, 0, 0)
        };
        let view = ViewOptions::default();
        assert!(!view.shows(&hidden));
        assert!(view.shows(&sized("notes", false, 0, 0)));
        let all = ViewOptions {
            show_hidden: true,
            ..view
        };
        assert!(all.shows(&hidden));

        assert_eq!(Columns::default().names(), ["size", "modified"]);
        let only_time = Columns {
            size: false,
            modified: true,
        };
        assert_eq!(only_time.names(), ["modified"]);
    }
}
