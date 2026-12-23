//! Commands shown as blocks, in a terminal: which one the pointer is in,
//! the command kept at the top of the view, and outputs taller than is
//! allowed, which scroll on their own.
//!
//! The core lays the blocks out (`Screen::frames`, `windows` and `pinned`)
//! and keeps which rows of an output are shown; the part of a row a smooth
//! scroll is at is kept here, as it is for the whole view.

use std::time::{Duration, Instant};

use termfiles_terminal_protocol::{OutputHeight, OutputWindow, Screen};
use termfiles_terminal_ui::blocks;

use super::mouse::Wheel;
use super::*;
use crate::actions::terminal::ToggleOutputHeight;

/// Wheel events no further apart than this are one gesture, and go on
/// scrolling what the first did: the pointer may come to be over something
/// else as the view moves, and an output reaching its end does not hand the
/// rest of the gesture to the view.
const GESTURE_GAP: Duration = Duration::from_millis(250);

/// An output scrolled on its own, told by [`OutputWindow::output`].
pub struct OutputScroll {
    output: usize,
    pub(super) wheel: Wheel,
    /// Moves it a frame at a time after a wheel notch.
    glider: Option<Task<()>>,
}

/// A selecting drag that is past the top or bottom of the output it began in,
/// with more of that to show there.
#[derive(Debug, PartialEq, Eq)]
pub struct PastOutput {
    pub(super) output: usize,
    /// The row of the view at the edge it is past.
    pub(super) edge: u16,
    /// How many rows to scroll the output by, each time it does; negative goes
    /// back. It grows faster than the distance, so that an output of thousands
    /// of rows is got through without a long wait.
    pub(super) scroll: isize,
}

/// Whether a pointer `row` rows down a view of `rows` is past an edge of
/// `window`. One out of view is not: the view scrolls until it is in it.
fn past_window(window: &OutputWindow, row: f32, rows: u16) -> Option<PastOutput> {
    let end = window.top + i32::from(window.rows);
    let (distance, edge, back) = if window.above > 0 && window.top >= 0 && row < window.top as f32 {
        (window.top as f32 - row, window.top, true)
    } else if window.below > 0 && end <= i32::from(rows) && row >= end as f32 {
        (row - end as f32, end - 1, false)
    } else {
        return None;
    };
    // A part of a row counts as one.
    let distance = (distance.ceil() as isize).max(1);
    let scroll = distance * (distance + 1) / 2;
    Some(PastOutput {
        output: window.output,
        edge: u16::try_from(edge).ok()?,
        scroll: if back { -scroll } else { scroll },
    })
}

/// What the wheel last scrolled, and when: an output, or with `None` the
/// whole view.
pub struct Gesture {
    output: Option<usize>,
    at: Instant,
}

impl TerminalPanel {
    /// Look at the screen as it is.
    pub(super) fn look<T>(&self, cx: &App, look: impl FnOnce(&Screen) -> T) -> T {
        let screen = self.pane.read(cx).screen();
        let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
        look(&screen)
    }

    /// Where the rows are drawn from, up by the part of a row scrolled.
    pub(super) fn grid_origin(&self, area: Bounds<Pixels>, screen: &Screen) -> gpui::Point<Pixels> {
        let shift = blocks::scrolled_by(self.wheel.offset(), self.metrics, screen);
        area.origin - gpui::point(px(0.0), shift)
    }

    /// Whether `position` is beside the blocks, where the wheel is the
    /// terminal's.
    pub(super) fn is_beside(&self, position: gpui::Point<Pixels>) -> bool {
        self.area
            .get()
            .is_some_and(|area| blocks::is_beside(area, position.x))
    }

    /// Whether the pointer is beside the blocks.
    pub fn pointer_beside(&self) -> bool {
        self.hyperlinks
            .pointer
            .is_some_and(|(position, _)| self.is_beside(position))
    }

    /// Which of the blocks in view the pointer is in, or holds the edge of.
    pub fn hovered_block(&self, cx: &App) -> Option<usize> {
        if let Some(held) = self.held_block(cx) {
            return Some(held);
        }
        if self.pointer_beside() {
            return None;
        }
        let (position, _) = self.hyperlinks.pointer?;
        let area = self.area.get()?;
        self.look(cx, |screen| {
            let grid = self.grid_origin(area, screen);
            blocks::frame_at(grid, self.metrics, screen, position.y)
        })
    }

    /// Whether `position` is on the command kept at the top of the view.
    pub(super) fn on_pinned(&self, position: gpui::Point<Pixels>, cx: &App) -> bool {
        let pinned = self.area.get().and_then(|area| {
            self.look(cx, |screen| {
                let grid = self.grid_origin(area, screen);
                blocks::pinned(area, grid, self.metrics, screen)
            })
        });
        pinned.is_some_and(|pinned| (pinned.top()..pinned.bottom()).contains(&position.y))
    }

    /// Whether the selecting drag at `position` is past the output it began in.
    pub(super) fn past_output(
        &self,
        position: gpui::Point<Pixels>,
        cx: &App,
    ) -> Option<PastOutput> {
        let window = self.window_of(self.drag_output?, cx)?;
        let area = self.area.get()?;
        let grid = self.look(cx, |screen| self.grid_origin(area, screen));
        let row = (position.y - grid.y) / self.metrics.line_height;
        past_window(&window, row, self.pty_size.rows)
    }

    /// The output at this row of the view of which only some is shown.
    pub(super) fn window_at(&self, row: u16, cx: &App) -> Option<OutputWindow> {
        self.look(cx, |screen| {
            let covers = |window: &&OutputWindow| {
                let end = window.top + i32::from(window.rows);
                (window.top..end).contains(&i32::from(row))
            };
            screen.windows.iter().find(covers).cloned()
        })
    }

    /// The window on this output, if it is in view.
    pub(super) fn window_of(&self, output: usize, cx: &App) -> Option<OutputWindow> {
        self.look(cx, |screen| {
            let windows = &mut screen.windows.iter();
            windows.find(|window| window.output == output).cloned()
        })
    }

    /// The output scrolled on its own, and how far into a row.
    pub fn output_offset(&self) -> Option<(usize, Pixels)> {
        let scroll = self.output_scroll.as_ref()?;
        Some((scroll.output, scroll.wheel.offset()))
    }

    /// The row and the part of a row at `row` rows down the view, as drawn:
    /// in an output scrolled into a row, its rows are drawn higher.
    pub(super) fn row_in_output(&self, row: f32, cx: &App) -> f32 {
        let Some((output, offset)) = self.output_offset().filter(|(_, at)| *at > px(0.0)) else {
            return row;
        };
        let Some(window) = self.window_of(output, cx) else {
            return row;
        };
        let end = window.top as f32 + f32::from(window.rows);
        if !(window.top as f32..end).contains(&row) {
            return row;
        }
        (row + offset / self.metrics.line_height).min(end - 0.01)
    }

    /// Scroll the output under the pointer, if this turn of the wheel is for
    /// it and not for the view.
    pub(super) fn scroll_output_under(
        &mut self,
        event: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let up = match event.delta {
            ScrollDelta::Lines(point) => point.y,
            ScrollDelta::Pixels(point) => f32::from(point.y),
        };
        if up == 0.0 {
            return false;
        }
        let now = cx.background_executor().now();
        let going_on = self.gesture.as_ref().filter(|gesture| {
            event.touch_phase != gpui::TouchPhase::Started && now - gesture.at < GESTURE_GAP
        });
        let output = match going_on {
            // At once, though an output was being scrolled just before: the
            // pointer was moved here for it.
            _ if self.is_beside(event.position) => None,
            Some(gesture) => gesture.output,
            None => self
                .pointer_at(event.position, cx)
                .filter(|_| !self.on_pinned(event.position, cx))
                .and_then(|pos| self.window_at(pos.row, cx))
                // At its end already, it leaves the turn to the view.
                .filter(|window| {
                    let into_a_row = self
                        .output_offset()
                        .is_some_and(|(output, at)| output == window.output && at > px(0.0));
                    if up > 0.0 {
                        window.above > 0 || into_a_row
                    } else {
                        window.below > 0
                    }
                })
                .map(|window| window.output),
        };
        self.gesture = Some(Gesture { output, at: now });
        let Some(output) = output else {
            return false;
        };
        self.take_output(output);
        let line_height = self.metrics.line_height;
        let smooth = crate::settings::get(cx).terminal.scroll == crate::settings::Scrolling::Smooth;
        match event.delta {
            ScrollDelta::Lines(point) if smooth => {
                self.glide_output_by(line_height * (point.y * mouse::ROWS_PER_NOTCH), cx);
            }
            ScrollDelta::Pixels(_) if smooth => self.glide_output(event.delta, cx),
            _ => {
                let Some(scroll) = &mut self.output_scroll else {
                    return true;
                };
                let rows = scroll
                    .wheel
                    .take(event.delta, event.touch_phase, line_height, false);
                self.scroll_output(output, -rows, cx);
            }
        }
        self.find_hyperlink(cx);
        cx.notify();
        true
    }

    /// Have this output be the one scrolled on its own.
    pub(super) fn take_output(&mut self, output: usize) -> &mut OutputScroll {
        self.output_scroll = self
            .output_scroll
            .take()
            .filter(|scroll| scroll.output == output);
        self.output_scroll.get_or_insert_with(|| OutputScroll {
            output,
            wheel: Wheel::default(),
            glider: None,
        })
    }

    /// Scroll an output by whole rows. How many it did scroll, and how many
    /// there still are below; `None` once it is not in view.
    pub(super) fn scroll_output(
        &mut self,
        output: usize,
        lines: isize,
        cx: &mut Context<Self>,
    ) -> Option<(isize, usize)> {
        let before = self.window_of(output, cx)?;
        if lines == 0 {
            return Some((0, before.below));
        }
        let command = Command::ScrollOutput {
            row: before.top.max(0) as u16,
            lines,
        };
        self.pane
            .update(cx, |terminal, cx| terminal.send(command, cx));
        let after = self.window_of(output, cx)?;
        Some((after.above as isize - before.above as isize, after.below))
    }

    /// Smooth scrolling of an output, as [`Self::glide`] does of the view.
    pub(super) fn glide_output(&mut self, delta: ScrollDelta, cx: &mut Context<Self>) {
        let line_height = self.metrics.line_height;
        let Some(scroll) = &mut self.output_scroll else {
            return;
        };
        let output = scroll.output;
        let rows = scroll.wheel.glide(delta, line_height);
        let Some((moved, below)) = self.scroll_output(output, rows, cx) else {
            self.output_scroll = None;
            return;
        };
        if let Some(scroll) = &mut self.output_scroll
            && (moved != rows || below == 0)
        {
            scroll.wheel.stop();
        }
        self.find_hyperlink(cx);
        cx.notify();
    }

    /// Scroll an output over the next few frames, as [`Self::glide_by`] does
    /// the view.
    fn glide_output_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        let line_height = self.metrics.line_height;
        let Some(output) = self.output_scroll.as_ref().map(|scroll| scroll.output) else {
            return;
        };
        let Some(window) = self.window_of(output, cx) else {
            return;
        };
        let Some(scroll) = &mut self.output_scroll else {
            return;
        };
        let was_gliding = scroll.wheel.gliding();
        let height = line_height * f32::from(window.rows);
        let jump = scroll.wheel.aim(distance, height, line_height);
        let begins = !was_gliding && scroll.wheel.gliding();
        self.scroll_output(output, jump, cx);
        if !begins {
            return;
        }
        let glider = mouse::each_glide_frame(cx, Self::glide_output_frame);
        if let Some(scroll) = &mut self.output_scroll {
            scroll.glider = Some(glider);
        }
    }

    fn glide_output_frame(&mut self, elapsed: Duration, cx: &mut Context<Self>) -> bool {
        let Some(scroll) = self.output_scroll.as_mut().filter(|it| it.wheel.gliding()) else {
            return false;
        };
        let step = scroll.wheel.ease(elapsed);
        self.glide_output(ScrollDelta::Pixels(gpui::point(px(0.0), step)), cx);
        self.output_scroll
            .as_ref()
            .is_some_and(|scroll| scroll.wheel.gliding())
    }

    /// Show all of the output at a row, or as much as is allowed again.
    pub fn toggle_output_height(
        &mut self,
        action: &ToggleOutputHeight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_fold(Command::ToggleOutputHeight { row: action.0 }, cx);
    }

    /// Show Whole Output or Limit Output Height, for the menu opened at
    /// `position`: what it says, and the action for the row there.
    pub fn output_height_item(
        &self,
        position: gpui::Point<Pixels>,
        cx: &App,
    ) -> Option<(&'static str, ToggleOutputHeight)> {
        let row = self.pointer_at(position, cx)?.row;
        let label = match self.pane.read(cx).output_height_at(row)? {
            OutputHeight::Limited => "Show Whole Output",
            OutputHeight::Full => "Limit Output Height",
        };
        Some((label, ToggleOutputHeight(row)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(top: i32, above: usize, below: usize) -> OutputWindow {
        OutputWindow {
            output: 7,
            top,
            rows: 10,
            above,
            below,
            next: Vec::new(),
        }
    }

    fn past(window: &OutputWindow, row: f32) -> Option<(u16, isize)> {
        past_window(window, row, 30).map(|past| (past.edge, past.scroll))
    }

    #[test]
    fn past_an_edge_an_output_scrolls_faster_farther_out() {
        let window = window(5, 100, 100);
        assert_eq!(past(&window, 5.0), None);
        assert_eq!(past(&window, 14.9), None);
        assert_eq!(past(&window, 4.9), Some((5, -1)));
        assert_eq!(past(&window, 3.5), Some((5, -3)));
        assert_eq!(past(&window, -1.0), Some((5, -21)));
        assert_eq!(past(&window, 15.0), Some((14, 1)));
        assert_eq!(past(&window, 18.0), Some((14, 6)));
    }

    #[test]
    fn at_its_end_an_output_is_left() {
        assert_eq!(past(&window(5, 0, 100), 2.0), None);
        assert_eq!(past(&window(5, 100, 0), 20.0), None);
    }

    #[test]
    fn an_edge_out_of_view_waits_for_the_view() {
        assert_eq!(past(&window(-2, 100, 100), -5.0), None);
        assert_eq!(past(&window(25, 100, 100), 40.0), None);
        assert_eq!(past(&window(20, 100, 100), 31.0), Some((29, 1)));
    }
}
