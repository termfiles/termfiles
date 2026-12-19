//! Folding a command's output in a terminal: from the right-click menu at
//! the output, by a click on a folded line, and from the palette for the
//! last command's output.
//!
//! The core knows the folds and draws them; a folded line is a row of the
//! screen it lists in `Screen::folded`.

use termfiles_terminal_protocol::Foldable;

use super::*;
use crate::actions::terminal::{FoldLastOutput, ToggleFold, UnfoldAll};

impl TerminalPanel {
    pub fn toggle_fold(
        &mut self,
        action: &ToggleFold,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_fold(Command::ToggleFold { row: action.0 }, cx);
    }

    pub fn fold_last_output(
        &mut self,
        _: &FoldLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_fold(Command::FoldLastOutput, cx);
    }

    pub fn unfold_all(&mut self, _: &UnfoldAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.send_fold(Command::UnfoldAll, cx);
    }

    /// Rows come and go from the view as a fold does, so a smooth scroll's
    /// part of a row is dropped.
    fn send_fold(&mut self, command: Command, cx: &mut Context<Self>) {
        self.wheel.stop();
        self.pane
            .update(cx, |terminal, cx| terminal.send(command, cx));
        self.find_hyperlink(cx);
        cx.notify();
    }

    /// Whether this row of the view is a folded line, which a click unfolds.
    pub fn is_folded_line(&self, row: u16, cx: &App) -> bool {
        let screen = self.pane.read(cx).screen();
        let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
        screen.folded.contains(&row)
    }

    /// Fold Output or Unfold Output, for the menu opened at `position`: what
    /// it says, and the action for the row there.
    pub fn fold_item(
        &self,
        position: gpui::Point<Pixels>,
        cx: &App,
    ) -> Option<(&'static str, ToggleFold)> {
        let row = self.pointer_at(position)?.row;
        let label = match self.pane.read(cx).foldable_at(row)? {
            Foldable::Fold => "Fold Output",
            Foldable::Unfold => "Unfold Output",
        };
        Some((label, ToggleFold(row)))
    }
}
