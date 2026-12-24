//! What is in view of a pane's listing: how far it is scrolled, and how its
//! entries were laid out when last drawn, which says where each one is.
//!
//! It is the UI's alone. The core keeps the cursor and asks for it to be
//! scrolled into view, but only the drawing knows how many entries a line
//! holds, and so which line that is: the asking is kept until the listing is
//! next drawn ([`Viewport::lay_out`]).

pub(crate) mod columns;

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Pixels, Point, ScrollStrategy, UniformListScrollHandle, point, px};

use columns::Columns;

/// How entries are laid out: lines of `across` side by side (one, in a
/// list), each `height` tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lines {
    pub across: usize,
    pub height: Pixels,
    /// The room left at each end of a line.
    pub margin: Pixels,
    /// The room above the first line and below the last.
    pub padding: Pixels,
}

#[derive(Clone, Default)]
pub(crate) struct Viewport {
    pub scroll: UniformListScrollHandle,
    /// The lines as last drawn; `None` before they have been.
    drawn: Rc<Cell<Option<Lines>>>,
    /// Whether the cursor is to be in view once drawn.
    reveal: Rc<Cell<bool>>,
    /// The columns, while the pane shows them.
    pub columns: Columns,
}

impl Viewport {
    /// Have the cursor in view when the listing is next drawn.
    pub fn reveal_cursor(&self) {
        self.reveal.set(true);
        self.columns.reveal();
    }

    /// Have the first line in view when the listing is next drawn.
    pub fn to_top(&self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    /// The listing is about to be drawn in `lines`, the cursor on the entry
    /// at `cursor` of those shown: scroll to it if that was asked for.
    ///
    /// Where the lines are not those last drawn (the pane's width took
    /// another tile, or a list became a grid), what was in view stays so:
    /// the cursor, if it was, or else the entry at the top.
    pub fn lay_out(&self, lines: Lines, cursor: Option<usize>) {
        let was = self.drawn.replace(Some(lines));
        let reveal = self.reveal.take();
        let center = |place: usize| {
            self.scroll
                .scroll_to_item(place / lines.across, ScrollStrategy::Center);
        };
        if let Some(was) = was.filter(|was| *was != lines) {
            // A list may have been scrolled sideways, which a grid cannot be.
            let handle = &self.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.0), handle.offset().y));
            let top = (-handle.offset().y - was.padding).max(px(0.0));
            let bottom = top + handle.bounds().size.height - was.padding;
            let in_view = cursor.filter(|place| {
                let line = was.height * (place / was.across);
                line >= top && line + was.height <= bottom
            });
            match in_view {
                Some(place) => center(place),
                None => {
                    let first = (top / was.height) as usize * was.across;
                    self.scroll
                        .scroll_to_item_strict(first / lines.across, ScrollStrategy::Top);
                }
            }
        }
        if let Some(place) = cursor.filter(|_| reveal) {
            center(place);
        }
    }

    /// Which of the entries shown is at `at`, in the window, as last drawn:
    /// past the last one where there is none.
    pub fn place_at(&self, at: Point<Pixels>) -> Option<usize> {
        let lines = self.drawn.get()?;
        let handle = &self.scroll.0.borrow().base_handle;
        let bounds = handle.bounds();
        if !bounds.contains(&at) {
            return None;
        }
        let down = at.y - bounds.top() - handle.offset().y - lines.padding;
        // A list's rows have no side a pointer could miss.
        let column = if lines.across > 1 {
            let width = (bounds.size.width - lines.margin * 2.0) / lines.across as f32;
            let column = ((at.x - bounds.left() - lines.margin) / width).floor();
            if column < 0.0 || column >= lines.across as f32 {
                return None;
            }
            column as usize
        } else {
            0
        };
        (down >= px(0.0)).then(|| (down / lines.height) as usize * lines.across + column)
    }

    /// How many entries a line holds, as last drawn; 1 before it has been.
    pub fn across(&self) -> usize {
        self.drawn.get().map_or(1, |lines| lines.across)
    }

    /// How many lines are in view at once, as last drawn; 10 before they
    /// have been. What a page up or down moves by.
    pub fn page_lines(&self) -> usize {
        let Some(lines) = self.drawn.get() else {
            return 10;
        };
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        let page = ((height - lines.padding * 2.0) / lines.height).floor() as usize;
        page.max(1)
    }
}
