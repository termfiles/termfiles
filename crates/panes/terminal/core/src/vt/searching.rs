//! Searching the screen with its scrollback: keeping what is read of it (see
//! [`crate::search`]) up to date, and bringing a match into view.

use libghostty_vt::fmt::Format;
use libghostty_vt::screen::{Screen as ActiveScreen, TrackedGridRef};
use libghostty_vt::selection::{FormatOptions, Selection};
use libghostty_vt::terminal::PointCoordinate;
use std::ops::Range;
use termfiles_terminal_protocol::{Cell, MatchSpan, Matches, Query, Screen};

use super::folds::fold_span;
use super::{Vt, tracked_row};
use crate::hyperlink::char_of;
use crate::layout::{Shown, View};
use crate::search::Search;

/// How near the edges of the view a match may be without the view being
/// scrolled for it: the search bar and the command kept at the top are over
/// the first rows.
const MARGIN_ABOVE: usize = 3;
const MARGIN_BELOW: usize = 1;

/// A search that is open.
#[derive(Default)]
pub(super) struct Searching {
    found: Search,
    /// How many of the rows read are in the scrollback, where they stay as
    /// they are, and the last of them.
    settled: usize,
    last: Option<TrackedGridRef>,
    /// The first cell of the output that is searched alone, if one is.
    output: Option<TrackedGridRef>,
    /// How wide the terminal was: another width wraps the rows anew.
    cols: u16,
}

impl Searching {
    /// The cells it keeps track of, which have to move with the rows.
    pub(super) fn cells(&mut self) -> impl Iterator<Item = &mut TrackedGridRef> {
        self.last.iter_mut().chain(&mut self.output)
    }

    /// Take out the rows that have gone from the top of the scrollback. The
    /// others have moved up by as many.
    fn drop_gone(&mut self) {
        let left = { self.last.as_ref() }
            .and_then(tracked_row)
            .map_or(0, |last| last + 1);
        let gone = self.settled.saturating_sub(left);
        self.found.drop_rows(0..gone);
        self.settled -= gone;
    }
}

/// The columns that these characters of a row take.
fn columns(cells: &[Cell], characters: &Range<usize>) -> Range<u16> {
    let (mut col, mut read) = (0u16, 0);
    let mut columns: Option<Range<u16>> = None;
    for cell in cells.iter().filter(|cell| cell.width > 0) {
        if read >= characters.end {
            break;
        }
        let next = col + u16::from(cell.width);
        read += cell.text.chars().count().max(1);
        if read > characters.start {
            columns = Some(columns.map_or(col, |columns| columns.start)..next);
        }
        col = next;
    }
    columns.unwrap_or(0..0)
}

impl Vt {
    /// Search for `query` and go to the nearest match going back from the end of
    /// the view, which is where it is when the search is opened.
    pub fn search(&mut self, query: &Query) {
        if self.searching.is_none() {
            self.searching = Some(Searching::default());
            self.read_searched();
            let last = self.pointed().rows.iter().rev().find_map(|it| it.pressed());
            if let (Some(searching), Some(last)) = (&mut self.searching, last) {
                searching.found.start_from(last);
            }
        } else {
            self.read_searched();
        }
        if let Some(searching) = &mut self.searching {
            searching.found.set_query(query);
        }
        self.show_match();
    }

    /// Search only the output at this row of the view, or with `None` the last
    /// command's, and go to its last match. Whether there is one.
    pub fn search_output(&mut self, row: Option<u16>) -> bool {
        let view = self.pointed();
        let y = match row {
            Some(row) => view.rows.get(usize::from(row)).and_then(|it| it.pressed()),
            None => self.last_output_row(),
        };
        let output = y.and_then(|y| self.printed_rows(y));
        let Some((output, first)) =
            output.and_then(|output| Some((output, self.track_row(output.first)?)))
        else {
            return false;
        };
        self.searching.get_or_insert_default().output = Some(first);
        self.read_searched();
        if let Some(searching) = &mut self.searching {
            searching.found.start_from(output.last);
            searching.found.go_to_nearest();
        }
        self.show_match();
        true
    }

    /// Search everything again, staying on the match gone to.
    pub fn widen_search(&mut self) {
        if let Some(searching) = &mut self.searching {
            searching.output = None;
            self.redraw = true;
            self.read_searched();
        }
    }

    /// Go to the match before the one gone to last, or after it.
    pub fn go_to_match(&mut self, back: bool) {
        self.read_searched();
        if let Some(searching) = &mut self.searching {
            searching.found.step(back);
            self.show_match();
        }
    }

    /// Search no more. The view stays where it is.
    pub fn end_search(&mut self) {
        self.redraw |= self.searching.take().is_some();
        self.folds.retain(|fold| !fold.opened);
    }

    /// How many matches there are and which is gone to, while searching.
    pub fn matches(&self) -> Option<Matches> {
        let found = &self.searching.as_ref()?.found;
        Some(Matches {
            count: found.count(),
            has_more: found.has_more(),
            current: found.current().map(|index| index + 1),
            in_output: found.within().is_some(),
            problem: found.problem().map(str::to_string),
        })
    }

    /// Read what may have changed since the last time, and search it.
    pub(super) fn read_searched(&mut self) {
        let Some(mut searching) = self.searching.take() else {
            return;
        };
        // A program with a screen of its own has no scrollback there.
        let is_primary = matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary));
        let settled = if is_primary { self.active_top() } else { 0 };
        let cols = self.terminal.cols().unwrap_or(1).max(1);
        let mut before = None;
        if is_primary && searching.cols == cols {
            searching.drop_gone();
            before = searching.found.within();
        } else {
            searching.settled = 0;
        }
        searching.cols = cols;
        // A taller screen takes rows back from the scrollback.
        let kept = searching.settled.min(settled);
        searching.found.truncate(kept);
        self.read_rows(kept..self.total_rows(), cols, &mut searching.found);
        let within = searching.output.as_mut().map(|output| {
            if is_primary {
                self.searched_rows(output, before)
            } else {
                0..0
            }
        });
        searching.found.set_within(within, kept);
        searching.settled = settled;
        searching.last = settled.checked_sub(1).and_then(|last| self.track_row(last));
        self.searching = Some(searching);
    }

    /// The rows of the output that starts at `first`, which were `before`. When
    /// its first rows are gone it starts at the first of those left.
    fn searched_rows(
        &self,
        first: &mut TrackedGridRef,
        before: Option<Range<usize>>,
    ) -> Range<usize> {
        let row = tracked_row(first).or_else(|| {
            let left = before.filter(|before| !before.is_empty())?.start;
            *first = self.track_row(left)?;
            Some(left)
        });
        let output = row.and_then(|row| self.printed_rows(row));
        output.map_or(0..0, |output| output.first..output.last + 1)
    }

    fn read_rows(&self, rows: Range<usize>, cols: u16, into: &mut Search) {
        let text = self.text_of_rows(rows.clone(), cols).unwrap_or_default();
        // The blank rows at the end are left out of it.
        let texts = text.split('\n').chain(std::iter::repeat(""));
        for (y, text) in rows.zip(texts) {
            let continues = self.continues_line(y);
            let blanks = if continues && y > 0 {
                self.blanks_at_end(y - 1, cols)
            } else {
                0
            };
            into.push(text, continues, blanks);
        }
    }

    /// The text of rows, a line to each, without the blanks they end with.
    fn text_of_rows(&self, rows: Range<usize>, cols: u16) -> Option<String> {
        let cell = |x: u16, y: usize| {
            let y = u32::try_from(y).ok()?;
            self.cell(PointCoordinate { x, y })
        };
        let last = rows.end.checked_sub(1)?;
        let selection = Selection::new(cell(0, rows.start)?, cell(cols - 1, last)?, false);
        let options = FormatOptions::new()
            .with_emit_format(Format::Plain)
            .with_unwrap(false)
            .with_trim(true)
            .with_selection(&selection);
        match self.terminal.format_selection_alloc(None, options) {
            Ok(bytes) => bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
            Err(err) => {
                log::warn!("failed to read the rows to search: {err}");
                None
            }
        }
    }

    /// How many blank cells a row that wraps ends with. A wide character that
    /// did not fit there leaves one that is not counted.
    fn blanks_at_end(&self, y: usize, cols: u16) -> usize {
        let Ok(y) = u32::try_from(y) else {
            return 0;
        };
        (0..cols)
            .rev()
            .filter_map(|x| char_of(&self.cell(PointCoordinate { x, y })?))
            .take_while(|&char| char == ' ')
            .count()
    }

    /// Get ready for rows of the scrollback to be dropped.
    pub(super) fn before_drop_searched(&mut self) {
        if let Some(searching) = &mut self.searching {
            searching.drop_gone();
        }
    }

    /// These rows of the scrollback were dropped.
    pub(super) fn drop_searched(&mut self, rows: Range<usize>) {
        let Some(mut searching) = self.searching.take() else {
            return;
        };
        searching.found.truncate(searching.settled);
        searching.found.drop_rows(rows);
        searching.settled = searching.found.rows();
        searching.last = { searching.settled.checked_sub(1) }.and_then(|last| self.track_row(last));
        self.searching = Some(searching);
    }

    /// Bring the match gone to into view: out of a fold, which is folded again
    /// once another is gone to, and in an output of which only some is shown.
    fn show_match(&mut self) {
        self.redraw = true;
        let row = { self.searching.as_ref() }.and_then(|searching| searching.found.current_row());
        for fold in &mut self.folds {
            let span = fold_span(fold);
            fold.opened = span.is_some_and(|span| row.is_some_and(|row| span.contains(row)));
        }
        let Some(row) = row else {
            return;
        };
        if let Some(window) = self.layout().window_at(row)
            && !(window.top..window.top + window.rows).contains(&row)
        {
            self.scroll_window(window, row.saturating_sub(window.rows / 2));
        }
        let layout = self.layout();
        let (rows, line) = (self.rows(), layout.line_of(row));
        let above = layout.view(rows, self.top()).above;
        let is_seen =
            (above + MARGIN_ABOVE <= line || above == 0) && line + MARGIN_BELOW < above + rows;
        if !is_seen {
            self.keep_top(layout.top(rows, line.saturating_sub(rows / 2)));
        }
    }

    /// Say in `screen` where the matches in view are.
    pub(super) fn place_matches(&self, view: &View, screen: &mut Screen) {
        screen.matches.clear();
        let Some(searching) = &self.searching else {
            return;
        };
        let cols = usize::from(screen.cols);
        for (index, shown) in view.rows.iter().enumerate() {
            let Shown::Row(y) = shown else {
                continue;
            };
            let Some(cells) = screen.cells.get(index * cols..(index + 1) * cols) else {
                break;
            };
            for (characters, is_current) in searching.found.in_row(*y) {
                let columns = columns(cells, &characters);
                screen.matches.push(MatchSpan {
                    row: index as u16,
                    start: columns.start,
                    end: columns.end,
                    is_current,
                });
            }
        }
    }
}
