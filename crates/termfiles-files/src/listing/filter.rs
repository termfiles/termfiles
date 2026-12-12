//! The filter: narrowing the rows to the names that fuzzily match it, best
//! first.

use crate::fs::Entry;
use crate::fuzzy::fuzzy_match;
use crate::view_options::row_order;

use super::{FilesPane, Listing, Row};

impl FilesPane {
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
        self.by_hand(|pane| {
            pane.filter = filter.to_owned();
            pane.pressed = None;
            let cursor = pane.cursor;
            pane.match_rows();
            let shown = |ix: &usize| pane.rows.iter().any(|row| row.entry == *ix);
            let cursor = match cursor.filter(shown) {
                Some(ix) if pane.filter.is_empty() => Some(ix),
                // Back to every row from a cursor on none: still on none.
                None if pane.filter.is_empty() && pane.empty_cursor => None,
                _ => pane.rows.first().map(|row| row.entry),
            };
            match cursor {
                Some(ix) => pane.pick(ix),
                None => {
                    pane.cursor = None;
                    pane.anchor = None;
                    pane.selection.clear();
                }
            }
            pane.scroll_to_cursor();
        });
    }

    /// Work out the rows shown from the entries and the filter.
    pub(super) fn match_rows(&mut self) {
        let entries = match &self.listing {
            Listing::Entries(entries) => entries.as_slice(),
            _ => &[],
        };
        let shown = |it: &Entry| self.view.shows(it);
        if self.filter.is_empty() {
            let mut order: Vec<usize> = (0..entries.len())
                .filter(|&ix| shown(&entries[ix]))
                .collect();
            order.sort_by(|&a, &b| row_order(self.view.sort, entries, a, b));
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
}
