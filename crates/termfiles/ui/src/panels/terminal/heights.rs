//! Changing how much of an output is shown, by dragging the bottom edge of
//! its block.
//!
//! The height goes by whole rows, as many more or fewer as the pointer is from
//! where it was pressed. While the drag lasts the core holds the view at its
//! top, so that the edge stays under the pointer; a view that followed the
//! output does so again after.

use termfiles_terminal_protocol::{FrameOutput, Screen};
use termfiles_terminal_ui::blocks;

use super::mouse::MouseGrab;
use super::*;

/// The bottom edge of a block, held by the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldEdge {
    /// The block's output as it was when pressed.
    output: FrameOutput,
    /// Where the pointer was then.
    y: Pixels,
}

impl TerminalPanel {
    /// The output whose block has its bottom edge at `position`.
    fn edge_under(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<FrameOutput> {
        let area = self.area.get()?;
        let is_in_view = (area.top()..area.bottom()).contains(&position.y);
        if !is_in_view || self.is_beside(position) || self.on_pinned(position, cx) {
            return None;
        }
        self.look(cx, |screen| {
            let grid = self.grid_origin(area, screen);
            let index = blocks::edge_at(grid, self.metrics, screen, position.y)?;
            screen.frames[index].output
        })
    }

    /// Whether the pointer holds a block's edge, or would with a press.
    pub fn resizes_output(&self, cx: &App) -> bool {
        match self.grab {
            Some(MouseGrab::Edge(_)) => true,
            Some(_) => false,
            None => self
                .hyperlinks
                .pointer
                .filter(|(_, modifiers)| !self.reports_mouse(*modifiers, cx))
                .is_some_and(|(position, _)| self.edge_under(position, cx).is_some()),
        }
    }

    /// Which of the blocks in view has its edge held.
    pub(super) fn held_block(&self, cx: &App) -> Option<usize> {
        let Some(MouseGrab::Edge(held)) = self.grab else {
            return None;
        };
        self.look(cx, |screen| {
            let frames = &mut screen.frames.iter();
            frames.position(|frame| frame.output.is_some_and(|it| it.first == held.output.first))
        })
    }

    /// A press at `position`: whether it is on a block's edge, and so holds
    /// it.
    pub(super) fn press_edge(
        &mut self,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(output) = self.edge_under(position, cx) else {
            return false;
        };
        self.grab = Some(MouseGrab::Edge(HeldEdge {
            output,
            y: position.y,
        }));
        // A glide under way would move the edge from under the pointer.
        self.wheel.finish();
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::HoldView(true), cx)
        });
        cx.notify();
        true
    }

    /// The pointer holding an edge is at `position`: show as many rows as
    /// that makes. Only up and down count, wherever the pointer is.
    pub(super) fn drag_edge(
        &mut self,
        held: HeldEdge,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let first = held.output.first;
        let now = self.look(cx, |screen| {
            let outputs = &mut screen.frames.iter().filter_map(|frame| frame.output);
            outputs.find(|output| output.first == first)
        });
        let Some(now) = now else {
            return;
        };
        let by = ((position.y - held.y) / self.metrics.line_height).round() as isize;
        let rows = held
            .output
            .shown
            .saturating_add_signed(by)
            .clamp(1, now.rows);
        if rows == now.shown {
            return;
        }
        // The part of a row it was scrolled to may not be there any more.
        self.output_scroll = None;
        let command = Command::SetOutputHeight {
            output: first,
            rows,
        };
        self.pane
            .update(cx, |terminal, cx| terminal.send(command, cx));
        cx.notify();
    }

    /// Let go of an edge. Where that lets the view go back to the end of the
    /// output, the rows move there.
    pub(super) fn release_edge(&mut self, cx: &mut Context<Self>) {
        self.grab = None;
        let before = self.look(cx, Screen::clone);
        let offset = self.wheel.offset();
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::HoldView(false), cx)
        });
        if self.look(cx, |screen| screen.scroll_above) != before.scroll_above {
            self.wheel.stop();
            self.move_from(before, offset, cx);
        }
        self.find_hyperlink(cx);
        cx.notify();
    }
}
