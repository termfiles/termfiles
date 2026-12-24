//! The filter: narrowing the rows to the names that fuzzily match it, best
//! first.

use crate::fuzzy::fuzzy_match;
use crate::view_options::row_order;
use termfiles_files_protocol::{Entry, Row, ViewOptions};

use super::Files;

/// Which of `entries` are shown without a filter, in order, as `view` says, and
/// the one at `kept` whatever its name.
pub(super) fn rows_in_order(
    entries: &[Entry],
    view: ViewOptions,
    kept: Option<usize>,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..entries.len())
        .filter(|&ix| view.shows(&entries[ix]) || kept == Some(ix))
        .collect();
    order.sort_by(|&a, &b| row_order(view.sort, entries, a, b));
    order
}

impl Files {
    /// Narrow the rows to the names matching `filter`, best first, with
    /// the cursor on the best; an empty filter shows every row again, the
    /// cursor staying where it was.
    pub(super) fn set_filter(&mut self, filter: &str) {
        if filter == self.state.filter {
            return;
        }
        self.by_hand(|pane| {
            pane.state.filter = filter.to_owned();
            pane.pressed = None;
            let cursor = pane.state.cursor;
            pane.match_rows();
            let shown = |ix: &usize| pane.state.rows.iter().any(|row| row.entry == *ix);
            let cursor = match cursor.filter(shown) {
                Some(ix) if pane.state.filter.is_empty() => Some(ix),
                // Back to every row from a cursor on none: still on none.
                None if pane.state.filter.is_empty() && pane.empty_cursor => None,
                _ => pane.state.rows.first().map(|row| row.entry),
            };
            match cursor {
                Some(ix) => pane.pick(ix),
                None => {
                    pane.state.cursor = None;
                    pane.anchor = None;
                    pane.state.selection.clear();
                }
            }
            pane.scroll_to_cursor();
        });
    }

    /// Work out the rows shown from the entries and the filter.
    pub(super) fn match_rows(&mut self) {
        let entries = self.state.listing.entries();
        if self.state.filter.is_empty() {
            self.state.rows = rows_in_order(entries, self.state.view, None)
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
            .filter(|(_, it)| self.state.view.shows(it))
            .filter_map(|(entry, it)| {
                let found = fuzzy_match(&self.state.filter, &it.name)?;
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
        self.state.rows = matched.into_iter().map(|(_, _, row)| row).collect();
    }
}
