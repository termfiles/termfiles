//! Where the view is, scrolling it, and the screen as it is laid out in it
//! (see [`crate::layout`]).

use libghostty_vt::screen::{Screen as ActiveScreen, TrackedGridRef};
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};

use super::{Vt, tracked_row};
use crate::layout::{Cut, Dropped, Layout, Place, Top, View};

/// Where the top of the view is, kept by a cell, as a [`Place`] is by a row.
pub(super) enum KeptTop {
    Bottom,
    At { row: TrackedGridRef, offset: isize },
}

/// A place the top of the view is held at, kept as [`KeptTop`] is.
pub(super) struct HeldTop {
    pub(super) row: TrackedGridRef,
    offset: isize,
    /// Whether the view followed the output before.
    followed: bool,
}

impl Vt {
    /// The screen as it is laid out now. The alternate screen, which a
    /// full-screen program draws on and which has no scrollback, is shown
    /// as it is.
    pub(super) fn layout(&self) -> Layout {
        let total = self.total_rows();
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return Layout::rows(total, Vec::new(), &[]);
        }
        let dropped: Vec<Dropped> = self
            .dropped
            .iter()
            .filter_map(|(row, rows)| {
                Some(Dropped {
                    row: tracked_row(row)?,
                    rows: *rows,
                })
            })
            .collect();
        let folds = self.folded_spans();
        let mut cuts: Vec<Cut> = folds.iter().copied().map(Cut::Folded).collect();
        let Some(blocks) = self.blocks else {
            return Layout::rows(total, cuts, &dropped);
        };
        let end = self.end(total);
        let commands = self.commands(end);
        if commands.is_empty() {
            return Layout::rows(total, cuts, &dropped);
        }
        let allowed = self.allowed_rows(blocks);
        if allowed.is_some() || !self.heights.is_empty() {
            let heights: Vec<(usize, Option<usize>)> = self
                .heights
                .iter()
                .filter_map(|height| Some((tracked_row(&height.output)?, height.rows)))
                .collect();
            let scrolled: Vec<(usize, usize)> = self
                .scrolled
                .iter()
                .filter_map(|scrolled| {
                    Some((tracked_row(&scrolled.output)?, tracked_row(&scrolled.top)?))
                })
                .collect();
            for (index, command) in commands.iter().enumerate() {
                let live = self.reading_keys && index + 1 == commands.len();
                let Some(span) = command.output.filter(|span| !live && !folds.contains(span))
                else {
                    continue;
                };
                let own = heights.iter().find(|(output, _)| *output == span.first);
                let Some(rows) = own
                    .map_or(allowed, |(_, rows)| *rows)
                    .filter(|rows| span.rows() > *rows)
                else {
                    continue;
                };
                // The last rows are shown until it is scrolled: they come
                // last as it runs, and say how it went.
                let top = scrolled
                    .iter()
                    .find(|(output, _)| *output == span.first)
                    .map_or(span.last + 1 - rows, |(_, top)| *top);
                cuts.push(Cut::Window { span, top, rows });
            }
        }
        if blocks.trims_prompts {
            let edges = self.empty_edges(&commands, end);
            cuts.extend(edges.into_iter().map(Cut::Hidden));
        }
        let start = self.cleared.as_ref().and_then(tracked_row);
        let mut layout = Layout::blocks(&commands, cuts, &dropped, start);
        if let Some(held) = &self.held
            && let Some(row) = tracked_row(&held.row)
        {
            layout.hold(Place {
                row,
                offset: held.offset,
            });
        }
        layout
    }

    /// Keep the top of the view where it is, whatever height the outputs
    /// get, or let go of it. A view that followed the output does so again.
    pub fn hold_view(&mut self, hold: bool) {
        if hold == self.held.is_some() {
            return;
        }
        if hold {
            let layout = self.layout();
            let top = layout.place(layout.view(self.rows(), self.top()).above);
            self.held = self.track_row(top.row).map(|row| HeldTop {
                row,
                offset: top.offset,
                followed: matches!(self.top, KeptTop::Bottom),
            });
            self.keep_top(Top::At(top));
        } else if let Some(held) = self.held.take() {
            let layout = self.layout();
            let first = layout.view(self.rows(), self.top()).above;
            self.keep_top(if held.followed {
                Top::Bottom
            } else {
                layout.top(self.rows(), first)
            });
        }
    }

    /// Where the view is, as a place in the layout. A place whose row the
    /// emulator has let go of is at the top of what is left.
    pub(super) fn top(&self) -> Top {
        match &self.top {
            KeptTop::Bottom => Top::Bottom,
            KeptTop::At { row, offset } => Top::At(tracked_row(row).map_or(
                Place { row: 0, offset: -1 },
                |row| Place {
                    row,
                    offset: *offset,
                },
            )),
        }
    }

    pub(super) fn keep_top(&mut self, top: Top) {
        self.top = match top {
            Top::Bottom => KeptTop::Bottom,
            Top::At(Place { row, offset }) => match self.track_row(row) {
                Some(row) => KeptTop::At { row, offset },
                None => KeptTop::Bottom,
            },
        };
        self.redraw = true;
    }

    /// The view as it is now, which the pointer is over.
    pub(super) fn pointed(&self) -> View {
        self.layout().view(self.rows(), self.top())
    }

    /// The row of the screen at the top of the emulator's viewport.
    pub(super) fn viewport_row(&self) -> usize {
        self.terminal
            .grid_ref(Point::Viewport(PointCoordinate { x: 0, y: 0 }))
            .ok()
            .and_then(|grid| {
                self.terminal
                    .point_from_grid_ref(&grid, PointSpace::Screen)
                    .ok()
                    .flatten()
            })
            .map_or(0, |point| point.y as usize)
    }

    /// Scroll the view by `lines`, negative moving back into history. Rows
    /// not shown are not counted.
    pub fn scroll(&mut self, lines: isize) {
        let top = self.layout().scrolled(self.rows(), self.top(), lines);
        self.keep_top(top);
    }

    /// Scroll so that a prompt is at the top of the view: the `count`th one
    /// above the top row when negative, below it when positive. Going
    /// forward past the last prompt scrolls back to the bottom; going back
    /// past the first stays at the first.
    ///
    /// A prompt is a row where the shell marked one starting (OSC 133),
    /// which termfiles' shell integration does. Without the marks there are
    /// none, and going back does nothing.
    pub fn scroll_to_prompt(&mut self, count: isize) {
        let rows = self.rows_to_prompt(count);
        self.scroll(rows);
    }

    /// How many rows of the view [`Self::scroll_to_prompt`] scrolls, with
    /// the sign [`Self::scroll`] takes: a folded output counts as one.
    pub fn rows_to_prompt(&self, count: isize) -> isize {
        let layout = self.layout();
        let rows = self.rows();
        let total = self.total_rows();
        let from = layout.view(rows, self.top()).above;
        let prompts: Vec<usize> = (0..total)
            .filter(|&y| self.starts_prompt(y))
            .map(|y| layout.line_of(y))
            .collect();
        let to = if count < 0 {
            let above = prompts.partition_point(|&line| line < from);
            match above.checked_sub(count.unsigned_abs()) {
                Some(index) => prompts[index],
                None => prompts.first().map_or(from, |&first| first.min(from)),
            }
        } else {
            let below = prompts.partition_point(|&line| line <= from);
            match (below + count.unsigned_abs()).checked_sub(1) {
                Some(index) => prompts.get(index).copied().unwrap_or(usize::MAX),
                None => from,
            }
        };
        // Too near the end for a whole view below it, the view is at the
        // bottom, and follows the output from there.
        let last = layout.view(rows, Top::Bottom).above;
        to.min(last) as isize - from as isize
    }

    /// Jump back to the live end of the buffer.
    pub fn scroll_to_bottom(&mut self) {
        if matches!(self.top, KeptTop::At { .. }) {
            self.top = KeptTop::Bottom;
            self.redraw = true;
        }
    }
}
