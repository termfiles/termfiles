//! The cursor and the selection: moved by the keys, and by the mouse.

use std::collections::BTreeSet;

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
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let current = self.place_of_cursor().unwrap_or(0) as isize;
        // Wrapping keeps `j` at the bottom jumping to the top, which is what
        // arrow-key navigation in a short listing wants.
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.pick(self.rows[next].entry);
        self.scroll_to_cursor();
    }

    /// Move the cursor by `delta` rows, selecting every row from the anchor
    /// to where it lands. Stops at the ends rather than wrapping, which
    /// would turn the range inside out.
    pub fn extend_cursor(&mut self, delta: isize) {
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let Some(current) = self.place_of_cursor() else {
            return self.move_cursor(0);
        };
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.reach(self.rows[next].entry);
        self.scroll_to_cursor();
    }

    /// Move the cursor by `delta` rows, picking the row it lands on alone,
    /// and stopping at the ends: a jump of a page, not a step that wraps.
    pub fn jump_cursor(&mut self, delta: isize) {
        let len = self.rows.len();
        if len == 0 {
            return;
        }
        let current = self.place_of_cursor().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, len as isize - 1) as usize;
        self.pick(self.rows[next].entry);
        self.scroll_to_cursor();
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
        let Some(ix) = self.cursor else {
            return;
        };
        if !self.selection.remove(&ix) {
            self.selection.insert(ix);
        }
        let place = self.place(ix).unwrap_or(0);
        if let Some(next) = self.rows.get(place + 1) {
            self.cursor = Some(next.entry);
        }
        self.anchor = self.cursor;
        self.scroll_to_cursor();
    }

    /// Select every row shown.
    pub fn select_all(&mut self) {
        self.selection = self.rows.iter().map(|row| row.entry).collect();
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
        if self.place(ix).is_none() {
            return;
        }
        if self.is_selected(ix) {
            self.cursor = Some(ix);
        } else {
            self.pick(ix);
        }
    }

    /// The left button pressed on entry `ix`'s row, `modifiers` held: Shift
    /// selects from the anchor to it, Ctrl adds it to the selection, and on
    /// its own a press picks it alone. On a row already selected, Ctrl and a
    /// plain press wait for the release: see [`Self::release`].
    pub fn press(&mut self, ix: usize, modifiers: Modifiers) {
        self.pressed = None;
        if self.place(ix).is_none() {
            return;
        }
        if modifiers.shift {
            self.reach(ix);
        } else if self.is_selected(ix) {
            self.cursor = Some(ix);
            self.anchor = Some(ix);
            self.pressed = Some(ix);
        } else if modifiers.control {
            self.cursor = Some(ix);
            self.anchor = Some(ix);
            self.selection.insert(ix);
        } else {
            self.pick(ix);
        }
    }

    /// The left button released on entry `ix`'s row without the press
    /// having become a drag. A press on a row that was selected acts now:
    /// with Ctrl the row leaves the selection, without it the row is picked
    /// alone.
    pub fn release(&mut self, ix: usize, modifiers: Modifiers) {
        if self.pressed.take() != Some(ix) || modifiers.shift {
            return;
        }
        if modifiers.control {
            self.selection.remove(&ix);
        } else {
            self.pick(ix);
        }
    }
}
