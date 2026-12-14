//! Text input for the terminal pane.
//!
//! A terminal is not a text field, so the IME cannot edit a document: committed
//! text has to become bytes for the child. gpui routes IME through an
//! [`InputHandler`](gpui::InputHandler), and this is the terminal's: it reports
//! no document (there is none — the child owns the line) and forwards commits
//! to the pane as if they had been typed.
//!
//! The pre-edit (composing) text is not the child's until it is committed, so
//! it is never sent: the pane keeps it, and the painter lays it over the
//! screen at the cursor (see `composing`).

use std::ops::Range;

use gpui::{
    Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Pixels, Point,
    UTF16Selection, Window,
};

use termfiles_terminal_protocol::Command;

use crate::pane::TerminalPane;

/// Register the pane as the window's IME and text-input target.
///
/// Must be called during paint, from the terminal element's
/// [`gpui::Element::paint`], where gpui collects the frame's input handler.
pub fn handle_ime(
    window: &mut Window,
    focus: &FocusHandle,
    pane: Entity<TerminalPane>,
    bounds: Bounds<Pixels>,
    cx: &gpui::App,
) {
    window.handle_input(focus, ElementInputHandler::new(bounds, pane), cx);
}

impl EntityInputHandler for TerminalPane {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // Nothing is selected. The child owns its cursor position, and reporting
        // a range here would let the IME delete text it cannot see.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        // A terminal has no document being composed, but this is also the only
        // hook Wayland gives us to say where the caret is: `get_ime_area` asks
        // for the marked range first and skips `bounds_for_range` entirely when
        // it is `None`. Reporting the caret's own cell (a zero-width range,
        // since nothing is marked) is what lets the candidate window follow the
        // cursor instead of sitting in the pane's corner.
        self.ime_caret_range()
    }

    /// The composition is over, its text kept: what was composed is input.
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composing().to_owned();
        self.replace_text_in_range(None, &text, window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        _replacement_range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_composing("", cx);
        // What the IME committed: the user finished composing, so this is
        // input. Nothing, when they gave the composition up.
        if !text.is_empty() {
            self.send(Command::TypeText(text.to_owned()), cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The whole of it each time, and not sent: only a commit is input.
        // See the module comment.
        self.set_composing(new_text, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Where the IME should put its candidate window: the caret the last
        // frame painted. The pane recorded that quad during paint; this is asked
        // between paints, which is why it is stored rather than recomputed.
        self.ime_bounds(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}
