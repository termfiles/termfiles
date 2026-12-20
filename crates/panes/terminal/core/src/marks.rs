//! What the shell's marks (OSC 133) say of each row, kept for the rows of
//! the scrollback.
//!
//! Finding the commands takes every row's marks, and reading one from the
//! emulator takes some 50 to 100 ns: a millisecond or two for a full
//! scrollback, each time the screen is drawn or the pointer moves. A row in
//! the scrollback is no longer written to, so its marks are read once, as it
//! gets there. What can still happen to it:
//!
//! - The oldest rows go as the scrollback fills, which moves the others up.
//!   How far is told by the last row kept, which the emulator tracks.
//! - The scrollback is cleared, or the terminal reset: the tracked row is
//!   then lost.
//! - Rows are taken out of the middle of a long output: see
//!   [`KeptMarks::drop_rows`].
//! - The terminal is resized, which rewraps the rows: see
//!   [`KeptMarks::forget`].

use libghostty_vt::screen::{RowSemanticPrompt, TrackedGridRef};

use std::ops::Range;

use crate::vt::tracked_row;

/// What the marks say of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowMarks {
    pub prompt: RowSemanticPrompt,
    /// Whether a prompt starts here, and not only goes on.
    pub starts: bool,
    /// Whether this is a row of output: of no prompt, nor typed at one.
    pub output: bool,
    /// Whether this is a row of a prompt, or typed at one, with nothing on it.
    pub empty: bool,
}

/// The marks of the first rows of the screen, which are in its scrollback.
#[derive(Default)]
pub struct KeptMarks {
    rows: Vec<RowMarks>,
    /// The last row of them.
    last: Option<TrackedGridRef>,
    /// How wide the terminal was: a program can change that itself
    /// (DECCOLM), rewrapping the rows.
    cols: u16,
}

impl KeptMarks {
    /// The marks of the `count` rows of the scrollback. Those not kept yet
    /// are read with `read`, and the last is tracked with `track`.
    pub fn of_scrollback(
        &mut self,
        count: usize,
        cols: u16,
        read: impl Fn(usize) -> RowMarks,
        track: impl Fn(usize) -> Option<TrackedGridRef>,
    ) -> &[RowMarks] {
        if self.cols != cols {
            self.forget();
            self.cols = cols;
        }
        let last = self.last.as_ref().and_then(tracked_row);
        match last.map(|last| last + 1) {
            Some(left) if left <= self.rows.len().min(count) => {
                self.rows.drain(..self.rows.len() - left);
                // The row above, which it may have gone on from, can be gone.
                if let Some(first) = self.rows.first_mut() {
                    first.starts = first.prompt == RowSemanticPrompt::Prompt;
                }
            }
            _ => self.forget(),
        }
        if self.rows.len() < count {
            self.rows.extend((self.rows.len()..count).map(read));
            self.last = track(count - 1);
        }
        &self.rows
    }

    /// Take out those of the rows dropped from the scrollback. The last row
    /// has been moved with the rest, unless it was one of them.
    pub fn drop_rows(&mut self, rows: Range<usize>) {
        if rows.end < self.rows.len() {
            self.rows.drain(rows);
        } else {
            self.forget();
        }
    }

    /// The last row, as it is tracked.
    pub fn last(&mut self) -> Option<&mut TrackedGridRef> {
        self.last.as_mut()
    }

    /// Drop them all, to be read again.
    pub fn forget(&mut self) {
        self.rows.clear();
        self.last = None;
    }
}
