//! Dropping the oldest rows of a long output, so that it does not push the
//! commands before it out of the scrollback. How they are dropped is in
//! [`crate::trim`].

use std::ops::Range;

use libghostty_vt::error::Result as VtResult;
use libghostty_vt::screen::{Screen as ActiveScreen, TrackedGridRef};
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};

use super::searching::Searching;
use super::view::KeptTop;
use super::{Vt, tracked_row};
use crate::layout::Block;
use crate::trim::{self, Way};

/// How many rows of one output are kept, so that it does not push what came
/// before it out of the scrollback.
const OUTPUT_ROWS: usize = 10_000;

/// How many rows more than that an output has before its oldest are dropped.
/// They are moved a row at a time, so as many coloured ones take some ten
/// milliseconds, and plain ones a few.
const OUTPUT_ROWS_OVER: usize = 500;

/// The same while the rows come so fast that this many are printed at once,
/// and where those kept have to be printed again. Dropping them then mostly
/// takes as long however many go (see [`crate::trim`]).
const OUTPUT_ROWS_OVER_FAST: usize = 5_000;
const FAST: usize = 1_000;

/// How many rows of output there are between looks at how long it is.
pub(super) const OUTPUT_CHECK: usize = 500;

/// How long an output is before its rows are read, to tell whether its oldest
/// can be dropped. At each look as many are read as [`OUTPUT_READ`] times
/// those that came since the last, so that all have been once some have to
/// go, with no long wait for it.
const OUTPUT_READ_FROM: usize = OUTPUT_ROWS - 6 * OUTPUT_CHECK;
const OUTPUT_READ: usize = 4;

impl Vt {
    /// Drop the oldest rows of the output being printed, once it has well
    /// over [`OUTPUT_ROWS`]. `fed` is how many rows may have come since the last
    /// time.
    pub(super) fn limit_output(&mut self, fed: usize) {
        if !self.limits_outputs
            || self.total_rows() < OUTPUT_READ_FROM
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
            || !self.escapes.is_between()
        {
            return;
        }
        let commands = self.commands(self.end(self.total_rows()));
        let Some(Block {
            rows,
            output: Some(output),
        }) = commands.last().copied()
        else {
            return;
        };
        // An output with no prompt before it is of no command that is known,
        // or of one with nothing left before it to keep.
        if rows.first == output.first || output.rows() < OUTPUT_READ_FROM {
            self.checked.forget();
            return;
        }
        if let Err(err) = self
            .checked
            .read(&self.terminal, output.first, OUTPUT_READ * fed)
        {
            log::warn!("failed to read the rows of an output: {err}");
            self.checked.forget();
        }
        let over = if fed < FAST && self.checked.all_fit() {
            OUTPUT_ROWS_OVER
        } else {
            OUTPUT_ROWS_OVER_FAST
        };
        if output.rows() < OUTPUT_ROWS + over {
            return;
        }
        // Not from within a line that wraps.
        let first = output.first;
        let keep = (output.last + 1 - OUTPUT_ROWS..output.last).find(|&y| !self.continues_line(y));
        let Some(keep) = keep else {
            return;
        };
        match self.drop_rows(first..keep, fed >= FAST) {
            Ok(true) => self.redraw = true,
            // It is looked at again as more comes: what stops it can have
            // gone by then.
            Ok(false) => {}
            Err(err) => {
                log::error!("failed to drop the oldest rows of an output: {err}");
                self.limits_outputs = false;
            }
        }
    }

    /// Whether row `y` goes on with the line of the row above.
    pub(super) fn continues_line(&self, y: usize) -> bool {
        let Ok(y) = u32::try_from(y) else {
            return false;
        };
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .and_then(|grid| grid.row())
            .and_then(|row| row.is_wrap_continuation())
            .unwrap_or(false)
    }

    /// Drop the first rows of an output, `rows`, and note that they were.
    /// Returns whether it did. `fast` is whether the rows come fast.
    fn drop_rows(&mut self, rows: Range<usize>, fast: bool) -> VtResult<bool> {
        let way = trim::way(
            &self.terminal,
            rows.start,
            rows.len(),
            &self.checked,
            |way| match way {
                Way::Scroll => true,
                Way::Delete => fast && !self.selection.is_selecting(),
                // Where the button went down cannot be moved with the rows.
                Way::Reprint => !self.selection.is_held(),
            },
        )?;
        let Some(way) = way else {
            return Ok(false);
        };
        self.before_drop_searched();
        let Self {
            terminal,
            folds,
            following,
            searching,
            scrolled,
            heights,
            runs,
            prompts,
            held,
            dropped,
            top,
            checked,
            marks,
            selection,
            ..
        } = self;
        let selection_goes = selection.before_drop(terminal, &rows, way.leaves_tracked());
        let start = rows.start;
        // What is kept by one of the rows goes to the first left. A fold
        // wholly in them then ends before it starts, and is let go of below.
        let to = |row: usize, is_last: bool| match row {
            row if row < start => None,
            row if row >= rows.end => Some(row - rows.len()),
            _ if is_last => Some(start - 1),
            _ => Some(start),
        };
        let top = match top {
            KeptTop::Bottom => None,
            KeptTop::At { row, .. } => Some(row),
        };
        let (firsts, lasts): (Vec<_>, Vec<_>) = folds
            .iter_mut()
            .map(|fold| (&mut fold.first, &mut fold.last))
            .unzip();
        let of_scrolled = scrolled
            .iter_mut()
            .flat_map(|of| [&mut of.output, &mut of.top]);
        let kept = firsts
            .into_iter()
            .chain(of_scrolled)
            .chain(heights.iter_mut().map(|height| &mut height.output))
            .chain(following.iter_mut().map(|of| &mut of.next))
            .chain(searching.iter_mut().flat_map(Searching::cells))
            .chain(runs.cells())
            .chain(prompts.cells())
            .chain(held.as_mut().map(|held| &mut held.row))
            .chain(dropped.iter_mut().map(|(row, _)| row))
            .chain(top)
            .chain(marks.get_mut().last())
            .chain(selection.ends())
            .map(|row| (row, false))
            .chain(lasts.into_iter().map(|row| (row, true)));
        let moved: Vec<(&mut TrackedGridRef, PointCoordinate)> = kept
            .filter_map(|(row, is_last)| {
                let at = row.point(PointSpace::Screen).ok().flatten()?;
                let y = u32::try_from(to(at.y as usize, is_last)?).ok()?;
                Some((row, PointCoordinate { x: at.x, y }))
            })
            .collect();
        let dropped_them = trim::drop_rows(
            terminal,
            rows.start,
            rows.len(),
            self.cell_size,
            checked,
            moved,
            way,
        )?;
        if way.leaves_tracked() {
            self.selection.install_again(&self.terminal)?;
        }
        if !dropped_them {
            return Ok(false);
        }
        self.marks.get_mut().drop_rows(rows.clone());
        self.drop_searched(rows.clone());
        if selection_goes {
            self.clear_selection();
        }
        self.drop_lost();
        let before = self
            .dropped
            .iter_mut()
            .find(|(row, _)| tracked_row(row) == Some(rows.start));
        match before {
            Some((_, count)) => *count += rows.len(),
            None => {
                if let Some(row) = self.track_row(rows.start) {
                    self.dropped.push((row, rows.len()));
                }
            }
        }
        Ok(true)
    }
}
