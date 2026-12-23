//! Where each prompt starts.
//!
//! The emulator marks the rows of prompts, but not where one ends and the next
//! starts: a prompt left with nothing typed (Ctrl+C, or Enter alone) has the next
//! right under it, and looks like one prompt of more rows with it. A shell also
//! draws a prompt again and again while it is typed at. What tells the two apart
//! is where: one drawn again starts no lower than what is typed at it, and a new
//! one starts below that.

use std::collections::VecDeque;

use libghostty_vt::screen::TrackedGridRef;

use crate::vt::tracked_row;

/// The prompts drawn, from the top of the scrollback down.
#[derive(Default)]
pub struct Prompts {
    /// The first cell of each.
    starts: VecDeque<TrackedGridRef>,
    /// Where what is typed at the last starts, once that is drawn.
    input: Option<TrackedGridRef>,
}

impl Prompts {
    /// A prompt is drawn from `first`, the first cell of its row, on.
    pub fn draw(&mut self, first: TrackedGridRef) {
        let row = tracked_row(&first);
        let input = self.input.take();
        let is_new =
            input.is_some_and(|input| tracked_row(&input).is_none_or(|input| row > Some(input)));
        let kept = self.starts.len();
        // Those there or further down are drawn over, or were cleared.
        while { self.starts.back() }
            .is_some_and(|last| tracked_row(last).is_none_or(|last| Some(last) >= row))
        {
            self.starts.pop_back();
        }
        if is_new || self.starts.len() < kept || self.starts.is_empty() {
            self.starts.push_back(first);
        }
    }

    /// What is typed at the prompt drawn last starts in the row of this cell.
    pub fn draw_input(&mut self, cell: TrackedGridRef) {
        self.input = Some(cell);
    }

    /// Whether one starts at row `y` of the screen.
    pub fn starts_at(&self, y: usize) -> bool {
        let at = { &self.starts }.partition_point(|start| tracked_row(start) < Some(y));
        self.starts.get(at).and_then(tracked_row) == Some(y)
    }

    /// Let go of those the emulator has let go of the rows of: the oldest.
    pub fn drop_lost(&mut self) {
        while { self.starts.front() }.is_some_and(|first| tracked_row(first).is_none()) {
            self.starts.pop_front();
        }
    }

    /// The cells they are kept by.
    pub fn cells(&mut self) -> impl Iterator<Item = &mut TrackedGridRef> {
        self.starts.iter_mut().chain(&mut self.input)
    }
}
