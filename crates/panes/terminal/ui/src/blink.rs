//! A cursor blinking: shown and hidden by turns.
//!
//! Each time the cursor is drawn, the timer for its next turn is set, if
//! none is waiting; the timer has the pane drawn again, and that sets the
//! next. So a pane that is not drawn (in a tab behind another, in a window
//! not on screen) stops by itself, and one whose cursor does not blink never
//! has a timer.

use std::time::Duration;

use gpui::{Context, Task};

use crate::pane::TerminalPane;

/// A cursor that is blinking.
pub(crate) struct Blink {
    /// The cell it is in, as a column and a row.
    cell: (u16, u16),
    shown: bool,
    /// What ends this turn; `None` once it has, until the next is drawn.
    turn: Option<Task<()>>,
}

impl Blink {
    /// A cursor that has just come to `cell`, and so is shown.
    fn new(cell: (u16, u16)) -> Self {
        Self {
            cell,
            shown: true,
            turn: None,
        }
    }
}

impl TerminalPane {
    /// Whether to draw the cursor now. `blinking` is the cell of one that
    /// blinks, and how long each of its turns is; `None` for one that does
    /// not.
    ///
    /// For the painter, at each frame. A cursor is shown first wherever it
    /// comes to, so that it is seen as it moves.
    pub fn draws_cursor(
        &mut self,
        blinking: Option<((u16, u16), Duration)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((cell, turn)) = blinking else {
            self.blink = None;
            return true;
        };
        if self.blink.as_ref().is_none_or(|blink| blink.cell != cell) {
            self.blink = Some(Blink::new(cell));
        }
        let Some(blink) = &mut self.blink else {
            return true;
        };
        if blink.turn.is_none() {
            blink.turn = Some(cx.spawn(async move |pane, cx| {
                cx.background_executor().timer(turn).await;
                let _ = pane.update(cx, |pane, cx| {
                    if let Some(blink) = &mut pane.blink {
                        blink.shown = !blink.shown;
                        blink.turn = None;
                        cx.notify();
                    }
                });
            }));
        }
        blink.shown
    }

    /// Whether a blinking cursor was left out of the last frame: it is
    /// between two of its turns.
    pub fn cursor_is_out(&self) -> bool {
        self.blink.as_ref().is_some_and(|blink| !blink.shown)
    }

    /// Whether a blinking cursor's next turn is waited for.
    pub fn is_blinking(&self) -> bool {
        self.blink
            .as_ref()
            .is_some_and(|blink| blink.turn.is_some())
    }
}
