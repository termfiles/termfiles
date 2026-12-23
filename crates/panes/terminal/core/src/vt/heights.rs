//! How much of a tall output is shown, and scrolling it within that.

use libghostty_vt::screen::TrackedGridRef;
use termfiles_terminal_protocol::{Blocks, OutputHeight};

use super::view::KeptTop;
use super::{Vt, tracked_row};
use crate::layout::{Place, Span, Top, Window};

/// An output of which a window shows other rows than the last: its first
/// cell, and the first of the row at the window's top.
pub(super) struct Scrolled {
    pub(super) output: TrackedGridRef,
    pub(super) top: TrackedGridRef,
}

/// An output that is not to be as tall as is allowed for any, told by its
/// first cell: the most rows shown of it, or `None` for all of them.
pub(super) struct Height {
    pub(super) output: TrackedGridRef,
    pub(super) rows: Option<usize>,
}

impl Vt {
    /// How many rows of an output are shown at most: as many as asked, but
    /// leaving room in the view for the command and the next prompt.
    pub(super) fn allowed_rows(&self, blocks: Blocks) -> Option<usize> {
        let most = self.rows().saturating_sub(5).max(3);
        (blocks.output_rows > 0).then(|| usize::from(blocks.output_rows).min(most))
    }

    /// The output at row `row` of the view.
    fn output_in(&self, row: u16) -> Option<Span> {
        let y = self.pointed().rows.get(usize::from(row))?.pressed()?;
        self.commands(self.end(self.total_rows()))
            .iter()
            .filter_map(|command| command.output)
            .find(|output| output.contains(y))
    }

    /// Whether the output at this row of the view is taller than is
    /// allowed, and if so whether it is shown whole all the same.
    pub fn output_height_at(&self, row: u16) -> Option<OutputHeight> {
        let blocks = self.blocks?;
        let y = self.pointed().rows.get(usize::from(row))?.row()?;
        if self.layout().window_at(y).is_some() {
            return Some(OutputHeight::Limited);
        }
        let output = self.output_in(row)?;
        let is_taller = output.rows() > self.allowed_rows(blocks)?;
        (is_taller && self.has_own_height(output.first)).then_some(OutputHeight::Full)
    }

    /// Whether the output that starts at row `output` of the screen was given
    /// a height of its own.
    pub(super) fn has_own_height(&self, output: usize) -> bool {
        self.heights
            .iter()
            .any(|height| tracked_row(&height.output) == Some(output))
    }

    /// Give the output that starts at row `output` of the screen a height of
    /// its own, or take the one it has.
    fn keep_height(&mut self, output: usize, height: Option<Option<usize>>) {
        self.heights
            .retain(|height| tracked_row(&height.output) != Some(output));
        if let Some(rows) = height
            && let Some(output) = self.track_row(output)
        {
            self.heights.push(Height { output, rows });
        }
        self.redraw = true;
    }

    /// Show all of the output at this row of the view, or only as much as
    /// is allowed again.
    pub fn toggle_output_height(&mut self, row: u16) {
        let Some(height) = self.output_height_at(row) else {
            return;
        };
        let Some(output) = self.output_in(row) else {
            return;
        };
        // What is at the top of a view scrolled back stays there.
        if let Some(y) = self.pointed().rows.iter().find_map(|shown| shown.row())
            && matches!(self.top, KeptTop::At { .. })
        {
            self.keep_top(Top::At(Place::row(y)));
        }
        match height {
            OutputHeight::Limited => self.keep_height(output.first, Some(None)),
            OutputHeight::Full => self.keep_height(output.first, None),
        }
    }

    /// Show at most `rows` rows of the output that starts at row `output` of
    /// the screen. With all it has it is shown whole from then on, also when
    /// a narrower pane wraps it into more, unless it is still being printed:
    /// what comes then scrolls in as many rows as it was given.
    pub fn set_output_height(&mut self, output: usize, rows: usize) {
        let commands = self.commands(self.end(self.total_rows()));
        let Some(index) = commands
            .iter()
            .position(|command| command.output.is_some_and(|span| span.first == output))
        else {
            return;
        };
        let Some(span) = commands[index].output else {
            return;
        };
        let rows = rows.clamp(1, span.rows());
        let is_whole = rows == span.rows() && index + 1 < commands.len();
        self.keep_height(output, Some((!is_whole).then_some(rows)));
        // With its last rows shown it follows them again.
        let last_top = span.last + 1 - rows;
        self.scrolled.retain(|scrolled| {
            tracked_row(&scrolled.output) != Some(output)
                || tracked_row(&scrolled.top).is_some_and(|top| top < last_top)
        });
    }

    /// Scroll the output at this row of the view within the rows shown of
    /// it, by `lines`; negative goes back.
    pub fn scroll_output(&mut self, row: u16, lines: isize) {
        let Some(y) = self
            .pointed()
            .rows
            .get(usize::from(row))
            .and_then(|shown| shown.row())
        else {
            return;
        };
        if let Some(window) = self.layout().window_at(y) {
            self.scroll_window(window, window.top.saturating_add_signed(lines));
        }
    }

    /// Show the rows of an output from `to` in its window, or as near that as
    /// there are rows to fill it.
    pub(super) fn scroll_window(&mut self, window: Window, to: usize) {
        let Window {
            span, top, rows, ..
        } = window;
        let last_top = span.last + 1 - rows;
        let to = to.clamp(span.first, last_top);
        if to == top {
            return;
        }
        self.scrolled
            .retain(|scrolled| tracked_row(&scrolled.output) != Some(span.first));
        // At its end it goes on showing the last rows as more come.
        if to < last_top
            && let (Some(output), Some(top)) = (self.track_row(span.first), self.track_row(to))
        {
            self.scrolled.push(Scrolled { output, top });
        }
        self.redraw = true;
    }
}
