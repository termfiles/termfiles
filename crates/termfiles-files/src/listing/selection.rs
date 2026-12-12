//! The cursor and the selection: moved by the keys, and by the mouse.

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui::Modifiers;

use crate::fs::Entry;

use super::FilesPane;

impl FilesPane {
    /// The entry under the cursor.
    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.entries().get(self.cursor?)
    }

    pub fn is_selected(&self, ix: usize) -> bool {
        self.selection.contains(&ix)
    }

    /// The selected entries, in the order shown.
    pub fn selected_entries(&self) -> Vec<&Entry> {
        let entries = self.entries();
        self.rows
            .iter()
            .filter(|row| self.is_selected(row.entry))
            .filter_map(|row| entries.get(row.entry))
            .collect()
    }

    /// What dragging entry `ix` carries: the whole selection when it is in
    /// it, else the entry alone.
    pub fn dragged_from(&self, ix: usize) -> Vec<Entry> {
        if self.is_selected(ix) {
            self.selected_entries().into_iter().cloned().collect()
        } else {
            self.entries().get(ix).cloned().into_iter().collect()
        }
    }

    /// Make `change`, one the user asked for (a key, a click, the search),
    /// noting whether it took the cursor to another entry: see
    /// [`Self::take_hand_move`]. Where a listing or the program puts the
    /// cursor (a new directory, a file just made) is not noted.
    pub(super) fn by_hand(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.cursor_entry().map(|entry| entry.path.clone());
        change(self);
        if self.cursor_entry().map(|entry| &entry.path) != before.as_ref() {
            self.moved_by_hand = true;
        }
    }

    /// The entry the user has moved the cursor to since this was last
    /// asked, if they have: the one it is on now.
    pub fn take_hand_move(&mut self) -> Option<PathBuf> {
        if !std::mem::take(&mut self.moved_by_hand) {
            return None;
        }
        self.cursor_entry().map(|entry| entry.path.clone())
    }

    /// Put the cursor on entry `ix`, picking it alone.
    pub(super) fn pick(&mut self, ix: usize) {
        self.cursor = Some(ix);
        self.anchor = Some(ix);
        self.selection = BTreeSet::from([ix]);
    }

    /// Put the cursor on entry `ix`, selecting every row shown from the
    /// anchor to it.
    fn reach(&mut self, ix: usize) {
        let Some(to) = self.place(ix) else {
            return;
        };
        let from = self
            .anchor
            .and_then(|anchor| self.place(anchor))
            .unwrap_or(to);
        self.cursor = Some(ix);
        self.selection = self.rows[from.min(to)..=from.max(to)]
            .iter()
            .map(|row| row.entry)
            .collect();
    }

    pub(super) fn scroll_to_cursor(&self) {
        if let Some(place) = self.place_of_cursor() {
            self.scroll
                .scroll_to_item(place, gpui::ScrollStrategy::Center);
        }
    }

    /// Move the cursor by `delta` rows, picking the row it lands on alone.
    /// Wraps at both ends.
    pub fn move_cursor(&mut self, delta: isize) {
        self.by_hand(|pane| {
            let len = pane.rows.len();
            if len == 0 {
                return;
            }
            // From no row, down is the first row and up the last: as if the
            // cursor were just past the end it moves away from.
            let current = match pane.place_of_cursor() {
                Some(place) => place as isize,
                None if delta < 0 => len as isize,
                None => -1,
            };
            // Wrapping keeps `j` at the bottom jumping to the top, which is what
            // arrow-key navigation in a short listing wants.
            let next = (current + delta).rem_euclid(len as isize) as usize;
            pane.pick(pane.rows[next].entry);
            pane.scroll_to_cursor();
        });
    }

    /// Move the cursor by `delta` rows, selecting every row from the anchor
    /// to where it lands. Stops at the ends rather than wrapping, which
    /// would turn the range inside out.
    pub fn extend_cursor(&mut self, delta: isize) {
        self.by_hand(|pane| {
            let len = pane.rows.len();
            if len == 0 {
                return;
            }
            let Some(current) = pane.place_of_cursor() else {
                return pane.move_cursor(delta.signum());
            };
            let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
            pane.reach(pane.rows[next].entry);
            pane.scroll_to_cursor();
        });
    }

    /// Move the cursor by `delta` rows, picking the row it lands on alone,
    /// and stopping at the ends: a jump of a page, not a step that wraps.
    pub fn jump_cursor(&mut self, delta: isize) {
        self.by_hand(|pane| {
            let len = pane.rows.len();
            if len == 0 {
                return;
            }
            let current = match pane.place_of_cursor() {
                Some(place) => place as isize,
                None if delta < 0 => len as isize,
                None => -1,
            };
            let next = (current + delta).clamp(0, len as isize - 1) as usize;
            pane.pick(pane.rows[next].entry);
            pane.scroll_to_cursor();
        });
    }

    /// Put the cursor on the first row shown, or the last.
    pub fn cursor_to_end(&mut self, last: bool) {
        let delta = if last { isize::MAX / 2 } else { isize::MIN / 2 };
        self.jump_cursor(delta);
    }

    /// How many rows the list shows at once, as last drawn; 10 before it
    /// has been.
    pub fn page_rows(&self) -> usize {
        let height = f32::from(self.scroll.0.borrow().base_handle.bounds().size.height);
        let rows = (height / crate::view::ROW_HEIGHT).floor() as usize;
        if rows == 0 { 10 } else { rows }
    }

    /// Add the cursor's row to the selection, or take it out, and step the
    /// cursor down to the next row (staying on the last), the selection kept.
    pub fn toggle_and_step(&mut self) {
        self.by_hand(|pane| {
            let Some(ix) = pane.cursor else {
                return;
            };
            if !pane.selection.remove(&ix) {
                pane.selection.insert(ix);
            }
            let place = pane.place(ix).unwrap_or(0);
            if let Some(next) = pane.rows.get(place + 1) {
                pane.cursor = Some(next.entry);
            }
            pane.anchor = pane.cursor;
            pane.scroll_to_cursor();
        });
    }

    /// Select every row shown.
    pub fn select_all(&mut self) {
        self.selection = self.rows.iter().map(|row| row.entry).collect();
    }

    /// Take the cursor off every entry, nothing selected, where it may be
    /// on none (see [`Self::set_empty_cursor`]); elsewhere select its row
    /// alone again. What Escape does.
    pub fn clear_cursor(&mut self) {
        if !self.empty_cursor {
            return self.select_cursor_only();
        }
        self.by_hand(|pane| {
            pane.cursor = None;
            pane.anchor = None;
            pane.pressed = None;
            pane.selection.clear();
        });
    }

    /// The left button pressed in the list: on no row unless a row took
    /// the press first (see [`Self::press`]), which takes the cursor off
    /// as [`Self::clear_cursor`] does where it may be on none.
    pub fn press_beside_rows(&mut self) {
        if !std::mem::take(&mut self.row_pressed) && self.empty_cursor {
            self.clear_cursor();
        }
    }

    /// Select the cursor's row alone again.
    pub fn select_cursor_only(&mut self) {
        if let Some(ix) = self.cursor {
            self.pick(ix);
        }
    }

    /// The right button pressed on entry `ix`'s row, for its menu: the menu
    /// acts on the cursor, so it goes there, keeping the selection if the row
    /// is in it and picking the row alone if not.
    pub fn point_at(&mut self, ix: usize) {
        self.by_hand(|pane| {
            if pane.place(ix).is_none() {
                return;
            }
            if pane.is_selected(ix) {
                pane.cursor = Some(ix);
            } else {
                pane.pick(ix);
            }
        });
    }

    /// The left button pressed on entry `ix`'s row, `modifiers` held: Shift
    /// selects from the anchor to it, Ctrl adds it to the selection, and on
    /// its own a press picks it alone. On a row already selected, Ctrl and a
    /// plain press wait for the release: see [`Self::release`].
    pub fn press(&mut self, ix: usize, modifiers: Modifiers) {
        self.row_pressed = true;
        self.by_hand(|pane| {
            pane.pressed = None;
            if pane.place(ix).is_none() {
                return;
            }
            if modifiers.shift {
                pane.reach(ix);
            } else if pane.is_selected(ix) {
                pane.cursor = Some(ix);
                pane.anchor = Some(ix);
                pane.pressed = Some(ix);
            } else if modifiers.control {
                pane.cursor = Some(ix);
                pane.anchor = Some(ix);
                pane.selection.insert(ix);
            } else {
                pane.pick(ix);
            }
        });
    }

    /// The left button released on entry `ix`'s row without the press
    /// having become a drag. A press on a row that was selected acts now:
    /// with Ctrl the row leaves the selection, without it the row is picked
    /// alone.
    pub fn release(&mut self, ix: usize, modifiers: Modifiers) {
        self.by_hand(|pane| {
            if pane.pressed.take() != Some(ix) || modifiers.shift {
                return;
            }
            if modifiers.control {
                pane.selection.remove(&ix);
            } else {
                pane.pick(ix);
            }
        });
    }
}
