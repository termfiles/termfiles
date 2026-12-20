//! Folding a command's output in a terminal: from the right-click menu at
//! the output, by a click on a folded line, and from the palette for the
//! last command's output.
//!
//! The core knows the folds and draws them; a folded line is a row of the
//! screen it lists in `Screen::folded`.
//!
//! Folding or unfolding changes the rows in view all at once, so the rows
//! are moved there over a moment ([`Move`]): the rows going into a fold
//! close up into its line, the rows below come up, and unfolding spreads
//! them out again. Which row went where is worked out in
//! [`termfiles_terminal_ui::motion`]; the screen as it was is kept to draw
//! the rows going.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use termfiles_terminal_protocol::{Foldable, Screen};
use termfiles_terminal_ui::motion::{Moves, RowMove};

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
    /// part of a row is dropped. The rows move to where the fold put them.
    pub(super) fn send_fold(&mut self, command: Command, cx: &mut Context<Self>) {
        let before = self.look(cx, Screen::clone);
        let offset = self.wheel.offset();
        self.wheel.stop();
        self.output_scroll = None;
        self.pane
            .update(cx, |terminal, cx| terminal.send(command, cx));
        self.move_from(before, offset, cx);
        self.find_hyperlink(cx);
        cx.notify();
    }

    /// Move the rows from where they were in `before`, the view as it was,
    /// drawn `offset` higher, to where they are now.
    pub(super) fn move_from(&mut self, before: Screen, offset: Pixels, cx: &mut Context<Self>) {
        let moves = self.look(cx, |screen| Moves::new(&before.shows, &screen.shows));
        if let Some(moves) = moves {
            self.move_rows(before, offset, moves, cx);
        }
    }

    /// Start moving the rows from `before`, the view as it was, drawn
    /// `offset` higher. A move under way gives way to this one.
    fn move_rows(&mut self, before: Screen, offset: Pixels, moves: Moves, cx: &mut Context<Self>) {
        let started = cx.background_executor().now();
        self.moving = Some(Move {
            before: Arc::new(Mutex::new(before)),
            offset,
            moves,
            started,
        });
        self.mover = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MOVE_FRAME).await;
                let now = cx.background_executor().now();
                let going = this.update(cx, |panel, cx| {
                    cx.notify();
                    if done(now - started).is_some() {
                        return true;
                    }
                    panel.moving = None;
                    false
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Whether rows are moving after a fold.
    #[cfg(feature = "testing")]
    pub fn is_moving(&self, cx: &App) -> bool {
        self.move_done(cx).is_some()
    }

    /// The move under way, and how much of it is done.
    fn move_done(&self, cx: &App) -> Option<(&Move, f32)> {
        let moving = self.moving.as_ref()?;
        Some((
            moving,
            done(cx.background_executor().now() - moving.started)?,
        ))
    }

    /// Where each row of the view as it is is drawn, while rows move.
    pub(super) fn coming_rows(&self, cx: &App) -> Option<Vec<RowMove>> {
        let (moving, done) = self.move_done(cx)?;
        Some(moving.moves.coming(done))
    }

    /// The rows of the view as it was that are going, drawn over the view
    /// as it is while they move.
    pub(super) fn going_rows(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (moving, done) = self.move_done(cx)?;
        let padding = self.padding;
        let element = TerminalElement::new(moving.before.clone(), self.style.clone(), self.metrics)
            .with_offset(moving.offset)
            .with_going(moving.moves.going(done));
        Some(
            div()
                .absolute()
                .top(padding.top)
                .right(padding.right)
                .bottom(padding.bottom)
                .left(padding.left)
                .overflow_hidden()
                .child(element),
        )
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
        let row = self.pointer_at(position, cx)?.row;
        let label = match self.pane.read(cx).foldable_at(row)? {
            Foldable::Fold => "Fold Output",
            Foldable::Unfold => "Unfold Output",
        };
        Some((label, ToggleFold(row)))
    }
}

/// How long rows take to move after a fold.
const MOVE_TIME: Duration = Duration::from_millis(220);

/// How often moving rows are drawn again.
const MOVE_FRAME: Duration = Duration::from_millis(8);

/// Rows moving after a fold.
pub struct Move {
    /// The view as it was, to draw the rows going.
    before: Arc<Mutex<Screen>>,
    /// The pixel offset it was drawn at, for smooth scrolling.
    offset: Pixels,
    moves: Moves,
    started: Instant,
}

/// How much of a move is done, `elapsed` into it, from 0 to 1: most of it
/// early, slowing to a stop. `None` once it is over.
fn done(elapsed: Duration) -> Option<f32> {
    let time = elapsed.as_secs_f32() / MOVE_TIME.as_secs_f32();
    (time < 1.0).then(|| 1.0 - (1.0 - time).powi(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_goes_most_of_its_way_early() {
        assert_eq!(done(Duration::ZERO), Some(0.0));
        let half = done(MOVE_TIME / 2).expect("under way");
        assert!(half > 0.8, "most of the way at half time: {half}");
        assert_eq!(done(MOVE_TIME), None);
        assert_eq!(done(MOVE_TIME * 2), None);
    }
}
