//! The cursor and the selection: moved by the keys, and by the mouse.

use std::collections::BTreeSet;
use std::path::PathBuf;

use termfiles_files_protocol::{Held, Step};

use super::Files;

/// What a move past the first line or the last does.
#[derive(Clone, Copy)]
enum AtEnds {
    /// Comes back in at the other end.
    Wrap,
    /// Goes no further.
    Stop,
}

/// Where among `len` rows a cursor at `place` is after `step`: on the line
/// so far up or down, in the column it was in, or, where a short last line
/// has none there, on the last row. From no row, down starts just before
/// the first and up just past the last. `None` with no rows.
fn landing(place: Option<usize>, len: usize, step: Step, at_ends: AtEnds) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let across = step.across.max(1);
    let lines = len.div_ceil(across) as isize;
    let (line, column) = match place {
        Some(place) => ((place / across) as isize, place % across),
        None if step.lines < 0 => (lines, last % across),
        None => (-1, 0),
    };
    let line = line.saturating_add(step.lines);
    let line = match at_ends {
        // Wrapping keeps `j` at the bottom jumping to the top, which is what
        // arrow-key navigation in a short listing wants.
        AtEnds::Wrap => line.rem_euclid(lines),
        AtEnds::Stop => line.clamp(0, lines - 1),
    };
    Some((line as usize * across + column).min(last))
}

impl Files {
    /// Make `change`, one the user asked for (a key, a click, the search),
    /// noting whether it took the cursor to another entry: see
    /// [`Self::take_hand_move`]. Where a listing or the program puts the
    /// cursor (a new directory, a file just made) is not noted.
    pub(super) fn by_hand(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.state.cursor_entry().map(|entry| entry.path.clone());
        change(self);
        if self.state.cursor_entry().map(|entry| &entry.path) != before.as_ref() {
            self.moved_by_hand = true;
        }
    }

    /// The entry the user has moved the cursor to since this was last
    /// asked, if they have: the one it is on now.
    pub(super) fn take_hand_move(&mut self) -> Option<PathBuf> {
        if !std::mem::take(&mut self.moved_by_hand) {
            return None;
        }
        self.state.cursor_entry().map(|entry| entry.path.clone())
    }

    /// Put the cursor on entry `ix`, picking it alone.
    pub(super) fn pick(&mut self, ix: usize) {
        self.state.cursor = Some(ix);
        self.anchor = Some(ix);
        self.state.selection = BTreeSet::from([ix]);
    }

    /// Put the cursor on entry `ix`, selecting every row shown from the
    /// anchor to it.
    fn reach(&mut self, ix: usize) {
        let Some(to) = self.state.place(ix) else {
            return;
        };
        let from = self
            .anchor
            .and_then(|anchor| self.state.place(anchor))
            .unwrap_or(to);
        self.state.cursor = Some(ix);
        self.state.selection = self.state.rows[from.min(to)..=from.max(to)]
            .iter()
            .map(|row| row.entry)
            .collect();
    }

    /// Have the cursor's row scrolled into view.
    pub(super) fn scroll_to_cursor(&mut self) {
        self.scroll_to_cursor = true;
    }

    /// Move the cursor by `step`, picking the row it lands on alone. Wraps at
    /// both ends.
    pub(super) fn move_cursor(&mut self, step: Step) {
        self.step_to(step, AtEnds::Wrap, Self::pick);
    }

    /// Move the cursor by `step`, selecting every row from the anchor to
    /// where it lands. Stops at the ends rather than wrapping, which would
    /// turn the range inside out.
    pub(super) fn extend_cursor(&mut self, step: Step) {
        if self.state.place_of_cursor().is_none() {
            // From no row there is no range yet: one line picks an end.
            let lines = step.lines.signum();
            return self.move_cursor(Step { lines, ..step });
        }
        self.step_to(step, AtEnds::Stop, Self::reach);
    }

    /// Move the cursor by `step`, picking the row it lands on alone, and
    /// stopping at the ends: a jump of a page, not a step that wraps.
    pub(super) fn jump_cursor(&mut self, step: Step) {
        self.step_to(step, AtEnds::Stop, Self::pick);
    }

    /// Have `go` take the cursor to the row `step` lands on, and scroll
    /// there.
    fn step_to(&mut self, step: Step, at_ends: AtEnds, go: impl FnOnce(&mut Self, usize)) {
        self.by_hand(|pane| {
            let (from, len) = (pane.state.place_of_cursor(), pane.state.rows.len());
            if let Some(place) = landing(from, len, step, at_ends) {
                go(pane, pane.state.rows[place].entry);
                pane.scroll_to_cursor();
            }
        });
    }

    /// Put the cursor on the first row shown, or the last.
    pub(super) fn cursor_to_end(&mut self, last: bool) {
        let lines = if last { isize::MAX } else { isize::MIN };
        self.jump_cursor(Step::entries(lines));
    }

    /// Add the cursor's row to the selection, or take it out, and step the
    /// cursor down to the next row (staying on the last), the selection kept.
    pub(super) fn toggle_and_step(&mut self) {
        self.by_hand(|pane| {
            let Some(ix) = pane.state.cursor else {
                return;
            };
            if !pane.state.selection.remove(&ix) {
                pane.state.selection.insert(ix);
            }
            let place = pane.state.place(ix).unwrap_or(0);
            if let Some(next) = pane.state.rows.get(place + 1) {
                pane.state.cursor = Some(next.entry);
            }
            pane.anchor = pane.state.cursor;
            pane.scroll_to_cursor();
        });
    }

    /// Select every row shown.
    pub(super) fn select_all(&mut self) {
        self.state.selection = self.state.rows.iter().map(|row| row.entry).collect();
    }

    /// Take the cursor off every entry, nothing selected, where it may be
    /// on none (`empty_cursor`, as [`Files::new`] was given it); elsewhere select its row
    /// alone again. What Escape does.
    pub(super) fn clear_cursor(&mut self) {
        if !self.empty_cursor {
            return self.select_cursor_only();
        }
        self.by_hand(|pane| {
            pane.state.cursor = None;
            pane.anchor = None;
            pane.pressed = None;
            pane.state.selection.clear();
        });
    }

    /// The left button pressed in the list: on no row unless a row took
    /// the press first (see [`Self::press`]), which takes the cursor off
    /// as [`Self::clear_cursor`] does where it may be on none.
    pub(super) fn press_beside_rows(&mut self) {
        if !std::mem::take(&mut self.row_pressed) && self.empty_cursor {
            self.clear_cursor();
        }
    }

    /// Select the cursor's row alone again.
    pub(super) fn select_cursor_only(&mut self) {
        if let Some(ix) = self.state.cursor {
            self.pick(ix);
        }
    }

    /// The right button pressed on entry `ix`'s row, for its menu: the menu
    /// acts on the cursor, so it goes there, keeping the selection if the row
    /// is in it and picking the row alone if not.
    pub(super) fn point_at(&mut self, ix: usize) {
        self.by_hand(|pane| {
            if pane.state.place(ix).is_none() {
                return;
            }
            if pane.state.is_selected(ix) {
                pane.state.cursor = Some(ix);
            } else {
                pane.pick(ix);
            }
        });
    }

    /// The left button pressed on entry `ix`'s row, `modifiers` held: Shift
    /// selects from the anchor to it, Ctrl adds it to the selection, and on
    /// its own a press picks it alone. On a row already selected, Ctrl and a
    /// plain press wait for the release: see [`Self::release`].
    pub(super) fn press(&mut self, ix: usize, modifiers: Held) {
        self.row_pressed = true;
        self.by_hand(|pane| {
            pane.pressed = None;
            if pane.state.place(ix).is_none() {
                return;
            }
            if modifiers.shift {
                pane.reach(ix);
            } else if pane.state.is_selected(ix) {
                pane.state.cursor = Some(ix);
                pane.anchor = Some(ix);
                pane.pressed = Some(ix);
            } else if modifiers.control {
                pane.state.cursor = Some(ix);
                pane.anchor = Some(ix);
                pane.state.selection.insert(ix);
            } else {
                pane.pick(ix);
            }
        });
    }

    /// The left button released on entry `ix`'s row without the press
    /// having become a drag. A press on a row that was selected acts now:
    /// with Ctrl the row leaves the selection, without it the row is picked
    /// alone.
    pub(super) fn release(&mut self, ix: usize, modifiers: Held) {
        self.by_hand(|pane| {
            if pane.pressed.take() != Some(ix) || modifiers.shift {
                return;
            }
            if modifiers.control {
                pane.state.selection.remove(&ix);
            } else {
                pane.pick(ix);
            }
        });
    }
}
