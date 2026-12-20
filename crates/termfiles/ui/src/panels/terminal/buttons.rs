//! The buttons at the top right of the block the pointer is in: copying its
//! command or its output, folding the output, and showing it whole.
//!
//! The core says what can be done with each block (`Frame::command` and
//! `Frame::uses`), and only what can be has a button. While a program tracks
//! the mouse there are none, as the mouse is the program's.

use std::time::Duration;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use termfiles_terminal_protocol::{Foldable, Frame, OutputHeight};
use termfiles_terminal_ui::blocks;

use super::*;

/// How long a button that copied something says so.
const COPIED: Duration = Duration::from_millis(1200);

/// The space between the buttons and the frame's right edge.
const INSET: Pixels = px(4.0);

/// What a button does with its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    CopyCommand,
    CopyOutput,
    Fold(Foldable),
    Height(OutputHeight),
}

impl Use {
    fn label(self) -> &'static str {
        match self {
            Use::CopyCommand => "Copy Command",
            Use::CopyOutput => "Copy Output",
            Use::Fold(Foldable::Fold) => "Fold Output",
            Use::Fold(Foldable::Unfold) => "Unfold Output",
            Use::Height(OutputHeight::Limited) => "Show Whole Output",
            Use::Height(OutputHeight::Full) => "Limit Output Height",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Use::CopyCommand => "icons/square-terminal.svg",
            Use::CopyOutput => "icons/copy.svg",
            Use::Fold(Foldable::Fold) => "icons/chevrons-down-up.svg",
            Use::Fold(Foldable::Unfold) => "icons/chevrons-up-down.svg",
            Use::Height(OutputHeight::Limited) => "icons/maximize-2.svg",
            Use::Height(OutputHeight::Full) => "icons/minimize-2.svg",
        }
    }
}

/// What can be done with a block, in the order of its buttons.
fn uses_of(frame: &Frame) -> Vec<Use> {
    let command = frame.command.then_some(Use::CopyCommand);
    let of_output = frame.uses.into_iter().flat_map(|uses| {
        [
            Some(Use::CopyOutput),
            uses.height.map(Use::Height),
            uses.fold.map(Use::Fold),
        ]
    });
    command.into_iter().chain(of_output.flatten()).collect()
}

/// What a button copied last, while it says so.
pub struct Copied {
    block: usize,
    by: Use,
    /// Puts the button back as it was.
    _done: Task<()>,
}

impl TerminalPanel {
    /// The buttons of the block the pointer is in, over the terminal.
    pub(super) fn block_buttons(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (_, modifiers) = self.hyperlinks.pointer?;
        if self.grab.is_some() || self.reports_mouse(modifiers, cx) {
            return None;
        }
        let index = self.hovered_block(cx)?;
        let area = self.area.get()?;
        let (frame, top, background, foreground) = self.look(cx, |screen| {
            let frame = *screen.frames.get(index)?;
            let grid = self.grid_origin(area, screen);
            let top = blocks::buttons_top(area, grid, self.metrics, &frame) - area.top();
            let color = |color: Rgb8| Hsla::from(rgb(color.to_hex()));
            let (background, foreground) = (color(screen.background), color(screen.foreground));
            Some((frame, top, background, foreground))
        })?;
        let uses = uses_of(&frame);
        if uses.is_empty() {
            return None;
        }
        let size = self.metrics.line_height;
        let buttons = uses.into_iter().map(|of| {
            let copied = self
                .copied
                .as_ref()
                .is_some_and(|copied| copied.block == frame.block && copied.by == of);
            let icon = if copied { "icons/check.svg" } else { of.icon() };
            div()
                .id(of.label())
                .debug_selector(move || format!("block {}", of.label()))
                .flex()
                .items_center()
                .justify_center()
                .size(size)
                .rounded(px(4.0))
                .text_color(foreground.opacity(0.6))
                .hover(move |style| style.bg(foreground.opacity(0.12)).text_color(foreground))
                .cursor_pointer()
                .child(Icon::default().path(icon).xsmall())
                .tooltip(move |window, cx| {
                    let label = if copied { "Copied" } else { of.label() };
                    Tooltip::new(label).build(window, cx)
                })
                .on_click(cx.listener(move |panel, _, window, cx| {
                    cx.stop_propagation();
                    panel.use_block(&frame, of, window, cx);
                }))
        });
        let padding = self.padding;
        // Over the command, when it is long enough to be under them.
        let row = div()
            .absolute()
            .top(top)
            .right_0()
            .flex()
            .gap(px(2.0))
            .pl(px(4.0))
            .bg(background.blend(blocks::fill_of(foreground, true)))
            // The press is not the terminal's, to select from there.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, _, window, cx| {
                    cx.stop_propagation();
                    panel.focus.focus(window, cx);
                }),
            )
            .children(buttons);
        Some(
            div()
                .absolute()
                .top(padding.top)
                .right(padding.right - blocks::OUTSET + INSET)
                .bottom(padding.bottom)
                .left(padding.left)
                .overflow_hidden()
                .child(row),
        )
    }

    fn use_block(&mut self, frame: &Frame, of: Use, window: &mut Window, cx: &mut Context<Self>) {
        let row = frame.uses.map(|uses| uses.row);
        match (of, row) {
            (Use::CopyCommand, _) => {
                let command = self.pane.read(cx).command_of(frame.block);
                self.copy_of_block(command, frame.block, of, cx);
            }
            (Use::CopyOutput, Some(row)) => {
                let output = self.pane.read(cx).output_at(row);
                self.copy_of_block(output, frame.block, of, cx);
            }
            (Use::Fold(_), Some(row)) => {
                self.toggle_fold(&crate::actions::terminal::ToggleFold(row), window, cx);
            }
            (Use::Height(_), Some(row)) => {
                let action = crate::actions::terminal::ToggleOutputHeight(row);
                self.toggle_output_height(&action, window, cx);
            }
            (_, None) => {}
        }
    }

    /// Put `text`, from a block, on the clipboard, and have the button say it
    /// was.
    fn copy_of_block(
        &mut self,
        text: Option<String>,
        block: usize,
        by: Use,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = text else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let done = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |panel, cx| {
                panel.copied = None;
                cx.notify();
            });
        });
        self.copied = Some(Copied {
            block,
            by,
            _done: done,
        });
        cx.notify();
    }
}
