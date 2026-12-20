//! Dragging the bars: the terminal's own, in the lane beside the blocks, and
//! that of an output scrolled on its own, at the right of its frame.
//!
//! A press on a bar holds it where it was pressed, and one beside it in its
//! track brings the bar's middle there first. The bar is thin, so the whole
//! width of the lane, or of the frame's margin, is pressed for it.

use termfiles_terminal_ui::blocks::{self, Bar};

use super::mouse::MouseGrab;
use super::*;

/// A bar held by the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Held {
    /// The output whose bar it is, or `None` for the whole terminal's.
    output: Option<usize>,
    /// How far down the bar it is held.
    at: Pixels,
}

impl TerminalPanel {
    /// Whether the terminal's own bar is being dragged.
    pub fn drags_lane_bar(&self) -> bool {
        matches!(self.grab, Some(MouseGrab::Bar(held)) if held.output.is_none())
    }

    /// The bar of this output, or of the whole terminal, as it is now.
    fn bar(&self, output: Option<usize>, cx: &App) -> Option<Bar> {
        let area = self.area.get()?;
        let Some(output) = output else {
            return self.look(cx, |screen| {
                let offset = blocks::scrolled_by(self.wheel.offset(), self.metrics, screen);
                blocks::lane_bar(area, self.metrics, screen, offset)
            });
        };
        let window = self.window_of(output, cx)?;
        let offset = self
            .output_offset()
            .filter(|(scrolled, _)| *scrolled == output && window.below > 0)
            .map_or(px(0.0), |(_, offset)| offset);
        let grid = self.look(cx, |screen| self.grid_origin(area, screen));
        blocks::output_bar(Bounds::new(grid, area.size), self.metrics, &window, offset)
    }

    /// The bar whose place `position` is in, and which output's it is.
    fn bar_under(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<(Option<usize>, Bar)> {
        let area = self.area.get()?;
        if position.x < area.right() {
            return None;
        }
        if self.is_beside(position) {
            return Some((None, self.bar(None, cx)?));
        }
        if self.on_pinned(position, cx) {
            return None;
        }
        let outputs: Vec<usize> = self.look(cx, |screen| {
            screen.windows.iter().map(|it| it.output).collect()
        });
        outputs.into_iter().find_map(|output| {
            let bar = self.bar(Some(output), cx)?;
            let track = bar.track();
            (track.top()..track.bottom())
                .contains(&position.y)
                .then_some((Some(output), bar))
        })
    }

    /// A press at `position`: whether it is on a bar's place, and so holds it.
    pub(super) fn press_bar(
        &mut self,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((output, bar)) = self.bar_under(position, cx) else {
            return false;
        };
        let bounds = bar.bounds();
        let on_bar = (bounds.top()..bounds.bottom()).contains(&position.y);
        let at = if on_bar {
            position.y - bounds.top()
        } else {
            bounds.size.height / 2.0
        };
        let held = Held { output, at };
        self.grab = Some(MouseGrab::Bar(held));
        // A glide under way would go on from under the pointer.
        match output {
            None => self.wheel.finish(),
            Some(output) => self.take_output(output).wheel.finish(),
        };
        if !on_bar {
            self.drag_bar(held, position, cx);
        }
        cx.notify();
        true
    }

    /// The pointer holding a bar is at `position`: scroll to where that has
    /// it. Only up and down count, wherever the pointer is.
    pub(super) fn drag_bar(
        &mut self,
        held: Held,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.bar(held.output, cx) else {
            return;
        };
        let to = bar.above_at(position.y - held.at);
        let line = self.metrics.line_height;
        let smooth = crate::settings::get(cx).terminal.scroll == crate::settings::Scrolling::Smooth;
        // Up is positive, as a wheel turns.
        let turn = |rows: f32| ScrollDelta::Pixels(gpui::point(px(0.0), line * -rows));
        match held.output {
            None => {
                let above = self.look(cx, |screen| screen.scroll_above) as f32;
                if smooth {
                    let from = above + self.wheel.offset() / line;
                    self.glide(turn(to - from), cx);
                } else {
                    let rows = (to - above).round() as isize;
                    self.pane
                        .update(cx, |terminal, cx| terminal.send(Command::Scroll(rows), cx));
                }
            }
            Some(output) => {
                let Some(window) = self.window_of(output, cx) else {
                    return;
                };
                let offset = self.take_output(output).wheel.offset();
                if smooth {
                    let from = window.above as f32 + offset / line;
                    self.glide_output(turn(to - from), cx);
                } else {
                    let rows = (to - window.above as f32).round() as isize;
                    self.scroll_output(output, rows, cx);
                }
            }
        }
        cx.notify();
    }
}
