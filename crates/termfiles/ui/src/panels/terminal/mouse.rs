//! The mouse on a terminal: deciding at a press who the button goes to,
//! reporting it to a child that asked for the mouse, selecting by dragging
//! (on past the edge of the pane, or of the output it began in, scrolling
//! that), and the wheel.

use super::*;

/// How often a selection held past the top or bottom scrolls the view.
const EDGE_SCROLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// Where the mouse button that is down was sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseGrab {
    /// The terminal itself took it: the left button selects.
    Selecting,
    /// The child asked for the mouse, and this button is being reported.
    Reporting(TermMouseButton),
    /// It is on a bar, which is dragged: see [`super::bars`].
    Bar(super::bars::Held),
    /// It is on a block's bottom edge, which is dragged: see
    /// [`super::heights`].
    Edge(super::heights::HeldEdge),
}

/// An element that paints nothing and, for the frame it is in, hears every
/// mouse move in the window and hands it to the panel's
/// [`TerminalPanel::on_drag`] — so a drag goes on when the pointer leaves the
/// pane. The render includes it only while a drag lasts.
pub fn drag_listener(panel: WeakEntity<TerminalPanel>) -> impl IntoElement {
    canvas(
        |_bounds, _window, _cx| {},
        move |_bounds, (), window, _cx| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble {
                    let _ = panel.update(cx, |panel, cx| panel.on_drag(event, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// The terminal's name for a gpui button, if the terminal has one.
fn terminal_button(button: MouseButton) -> Option<TermMouseButton> {
    match button {
        MouseButton::Left => Some(TermMouseButton::Left),
        MouseButton::Middle => Some(TermMouseButton::Middle),
        MouseButton::Right => Some(TermMouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

impl TerminalPanel {
    /// Whether the mouse goes to the child: it asked for it, and Shift is not
    /// held. Shift is the usual way to select text in spite of a program
    /// that tracks the mouse, so it is never reported.
    pub fn reports_mouse(&self, modifiers: gpui::Modifiers, cx: &App) -> bool {
        !modifiers.shift && self.pane.read(cx).is_mouse_tracking()
    }

    /// Send one mouse event to the child.
    pub fn report(
        &self,
        action: MouseAction,
        button: Option<TermMouseButton>,
        modifiers: gpui::Modifiers,
        pos: PointerPos,
        cx: &mut App,
    ) {
        let input = MouseInput {
            action,
            button,
            modifiers: mods_from(&modifiers),
            pos,
        };
        self.pane
            .update(cx, |terminal, cx| terminal.send(Command::Mouse(input), cx));
    }

    /// The grid position under a window-space point.
    ///
    /// The cell comes from the painted metrics, which may be fractional; the
    /// pixel position is restated in the pane's whole-pixel cells, which is
    /// the grid the selection gesture is told about, so the two agree on
    /// which side of a cell the pointer is on. A point off the grid is
    /// clamped onto its nearest edge, which is where a drag that has left
    /// the pane goes on selecting (or is reported) from.
    pub fn pointer_at(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<PointerPos> {
        // Just short of the far edge, so it still falls in the last cell.
        let within = |value: f32, cells: u16| value.clamp(0.0, (f32::from(cells) - 0.01).max(0.0));
        let area = self.area.get()?;
        // The rows are drawn higher by the offset, so add it back.
        let local = position - area.origin + gpui::point(px(0.0), self.wheel.offset());
        let col = within(local.x / self.metrics.advance, self.pty_size.cols);
        let row = within(local.y / self.metrics.line_height, self.pty_size.rows);
        let row = self.row_in_output(row, cx);
        Some(PointerPos {
            col: col as u16,
            row: row as u16,
            x: col * f32::from(self.pty_size.cell_width),
            y: row * f32::from(self.pty_size.cell_height),
        })
    }

    pub fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        // A second button going down mid-gesture belongs to that gesture.
        if self.grab.is_some() {
            return;
        }
        let (Some(pos), Some(button)) = (
            self.pointer_at(event.position, cx),
            terminal_button(event.button),
        ) else {
            return;
        };
        if self.reports_mouse(event.modifiers, cx) {
            self.grab = Some(MouseGrab::Reporting(button));
            self.report(MouseAction::Press, Some(button), event.modifiers, pos, cx);
            cx.notify(); // the render starts hearing the drag window-wide
            return;
        }
        match button {
            TermMouseButton::Left if self.press_bar(event.position, cx) => {}
            TermMouseButton::Left if self.press_edge(event.position, cx) => {}
            // A click on the command kept at the top goes back to it.
            TermMouseButton::Left if self.on_pinned(event.position, cx) => {
                self.scroll_to_prompt(-1, cx);
            }
            // A click on a folded line unfolds it.
            TermMouseButton::Left
                if event.modifiers == gpui::Modifiers::none()
                    && self.is_folded_line(pos.row, cx) =>
            {
                self.send_fold(Command::ToggleFold { row: pos.row }, cx);
            }
            TermMouseButton::Left => {
                self.grab = Some(MouseGrab::Selecting);
                self.drag_output = self.window_at(pos.row, cx).map(|window| window.output);
                self.press_hyperlink(event, cx);
                self.pane.update(cx, |terminal, cx| {
                    terminal.send(Command::SelectPress(pos), cx)
                });
                self.start_edge_scroll(cx);
                cx.notify();
            }
            // The X11 and Wayland convention: a middle click pastes what was
            // last selected anywhere on the desktop.
            TermMouseButton::Middle => {
                if let Some(text) = cx.read_from_primary().and_then(|item| item.text())
                    && !text.is_empty()
                    && self.pane.read(cx).is_running()
                {
                    self.pane.update(cx, |terminal, cx| {
                        terminal.send(Command::Paste(text.to_string()), cx)
                    });
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// A move over the panel: a link there is pointed out while Ctrl is held.
    /// With no button held, the child hears of it too: only any-event tracking
    /// (1003) reports it. Moves during a drag go to [`Self::on_drag`].
    pub fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_moved(Some((event.position, event.modifiers)), cx);
        if self.grab.is_some() || !self.reports_mouse(event.modifiers, cx) {
            return;
        }
        if let Some(pos) = self.pointer_at(event.position, cx) {
            self.report(MouseAction::Motion, None, event.modifiers, pos, cx);
        }
    }

    /// A move while a button pressed on the grid is held, wherever the
    /// pointer is: the drag goes on outside the pane, from its nearest edge.
    ///
    /// The panel's own handlers only hear moves over it, so while a gesture
    /// lasts the render registers a window-wide listener that calls this.
    pub fn on_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(pos) = self.pointer_at(event.position, cx) else {
            return;
        };
        match self.grab {
            Some(MouseGrab::Selecting) => {
                if self.hold_hyperlink(event.position, cx) {
                    return;
                }
                self.drag_at = Some(event.position);
                self.select_to(event.position, cx);
            }
            // Whether the mode reports a drag is the encoder's call.
            Some(MouseGrab::Reporting(button)) => {
                self.report(MouseAction::Motion, Some(button), event.modifiers, pos, cx);
            }
            Some(MouseGrab::Bar(held)) => self.drag_bar(held, event.position, cx),
            Some(MouseGrab::Edge(held)) => self.drag_edge(held, event.position, cx),
            None => {}
        }
    }

    /// How many rows the pointer is past the pane's top (negative) or bottom
    /// (positive) edge, counting a part row as one; zero within it, the
    /// padding around the grid included.
    fn rows_outside(&self, position: gpui::Point<Pixels>) -> isize {
        let Some(area) = self.area.get() else {
            return 0;
        };
        let area = area.extend(self.padding);
        let line = f32::from(self.metrics.line_height).max(1.0);
        let above = f32::from(area.top() - position.y);
        let below = f32::from(position.y - area.bottom());
        if above > 0.0 {
            -((above / line).ceil() as isize)
        } else if below > 0.0 {
            (below / line).ceil() as isize
        } else {
            0
        }
    }

    /// Extend the selection to the pointer at `position`, or no farther than
    /// the edge of the output it began in, while that has more to scroll there.
    fn select_to(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let edge = self.past_output(position, cx).map(|past| past.edge);
        let Some(mut pos) = self.pointer_at(position, cx) else {
            return;
        };
        if let Some(row) = edge {
            pos.row = row;
            pos.y = (f32::from(row) + 0.5) * f32::from(self.pty_size.cell_height);
        }
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::SelectDrag(pos), cx)
        });
        cx.notify();
    }

    /// Keep a selection going while the pointer is held past the top or
    /// bottom: the view scrolls toward it, or first the output it began in,
    /// faster the farther out it is, and the selection follows to the edge
    /// row. Runs for as long as a selecting drag lasts, so holding the pointer
    /// still keeps scrolling.
    pub fn start_edge_scroll(&mut self, cx: &mut Context<Self>) {
        self.edge_scroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EDGE_SCROLL_INTERVAL).await;
                if this.update(cx, |panel, cx| panel.edge_scroll(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn edge_scroll(&mut self, cx: &mut Context<Self>) {
        let Some(position) = self.drag_at else {
            return;
        };
        if let Some(past) = self.past_output(position, cx) {
            // Drawn a part of a row off, it would show other rows than those
            // selected.
            self.output_scroll = None;
            self.scroll_output(past.output, past.scroll, cx);
            self.select_to(position, cx);
            return;
        }
        let rows = self.rows_outside(position);
        if rows == 0 {
            return;
        }
        let limit = self.pty_size.rows.max(1) as isize;
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::Scroll(rows.clamp(-limit, limit)), cx);
        });
        self.select_to(position, cx);
    }

    /// Let go of the selecting gesture at `at`.
    pub fn end_selecting(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.grab = None;
        self.drag_at = None;
        self.drag_output = None;
        self.edge_scroll = None;
        if let Some(pos) = self.pointer_at(at, cx) {
            self.pane.update(cx, |terminal, cx| {
                terminal.send(Command::SelectRelease(pos), cx)
            });
        }
    }

    /// End the gesture, wherever the button came up — only for the button
    /// that started it. A finished selection also goes to the primary
    /// selection, as an X11 or Wayland desktop expects, so a middle click
    /// elsewhere pastes it.
    pub fn on_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = terminal_button(event.button);
        let pos = self.pointer_at(event.position, cx);
        match self.grab {
            Some(MouseGrab::Selecting) if button == Some(TermMouseButton::Left) => {
                self.end_selecting(event.position, cx);
                if let Some(text) = self.pane.read(cx).selected_text() {
                    cx.write_to_primary(ClipboardItem::new_string(text));
                }
                self.release_hyperlink(event, cx);
                cx.notify();
            }
            Some(MouseGrab::Reporting(held)) if button == Some(held) => {
                self.grab = None;
                if let Some(pos) = pos {
                    self.report(MouseAction::Release, Some(held), event.modifiers, pos, cx);
                }
            }
            Some(MouseGrab::Bar(_)) if button == Some(TermMouseButton::Left) => {
                self.grab = None;
                cx.notify();
            }
            Some(MouseGrab::Edge(_)) if button == Some(TermMouseButton::Left) => {
                self.release_edge(cx);
            }
            // The end of a link's drag: what was pressed on is done with.
            None if button == Some(TermMouseButton::Left) => self.hyperlinks.pressed = None,
            _ => {}
        }
    }

    /// The wheel: sent as notches to a program that tracks the mouse;
    /// otherwise it scrolls the scrollback, smoothly or one row at a time
    /// depending on `[terminal] scroll`.
    pub fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reporting = self.reports_mouse(event.modifiers, cx);
        if !reporting && self.scroll_output_under(event, cx) {
            return;
        }
        let line_height = self.metrics.line_height;
        if !reporting
            && crate::settings::get(cx).terminal.scroll == crate::settings::Scrolling::Smooth
        {
            match event.delta {
                // A notch is a step of its own, which glides there.
                ScrollDelta::Lines(point) => {
                    self.glide_by(line_height * (point.y * ROWS_PER_NOTCH), cx)
                }
                // A touchpad already moves bit by bit.
                ScrollDelta::Pixels(_) => self.glide(event.delta, cx),
            }
            return;
        }
        let lines = self
            .wheel
            .take(event.delta, event.touch_phase, line_height, reporting);
        if lines == 0 {
            return;
        }
        if reporting && let Some(pos) = self.pointer_at(event.position, cx) {
            let notch = if lines > 0 {
                TermMouseButton::WheelUp
            } else {
                TermMouseButton::WheelDown
            };
            for _ in 0..lines.unsigned_abs() {
                self.report(MouseAction::Press, Some(notch), event.modifiers, pos, cx);
            }
            return;
        }
        // Wheel-down moves toward the live end, which is the sign the pane's
        // own scroll expects.
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::Scroll(-lines), cx)
        });
        self.find_hyperlink(cx);
        cx.notify();
    }

    /// Move the view `distance` (positive is up, back into the scrollback)
    /// over the next few frames, slowing to a stop. Added to what is left
    /// of a glide under way. Beyond a screenful, the rest is jumped at
    /// once, so a long way takes no longer to show than a short one.
    pub fn glide_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        let line_height = self.metrics.line_height;
        let screenful = line_height * f32::from(self.pty_size.rows.max(1));
        let was_gliding = self.wheel.gliding();
        let jump = self.wheel.aim(distance, screenful, line_height);
        if jump != 0 {
            self.pane
                .update(cx, |terminal, cx| terminal.send(Command::Scroll(jump), cx));
            cx.notify();
        }
        if was_gliding || !self.wheel.gliding() {
            return;
        }
        self.glider = Some(each_glide_frame(cx, Self::glide_frame));
    }

    /// Finish a glide under way at once, to start the next step from where
    /// it was going.
    pub fn finish_glide(&mut self, cx: &mut Context<Self>) {
        let rest = self.wheel.finish();
        if rest != px(0.0) {
            self.glide(ScrollDelta::Pixels(gpui::point(px(0.0), rest)), cx);
        }
    }

    /// A frame of a glide, `elapsed` after the last; whether it goes on.
    fn glide_frame(&mut self, elapsed: std::time::Duration, cx: &mut Context<Self>) -> bool {
        if !self.wheel.gliding() {
            return false;
        }
        let step = self.wheel.ease(elapsed);
        self.glide(ScrollDelta::Pixels(gpui::point(px(0.0), step)), cx);
        self.wheel.gliding()
    }

    /// Smooth scrolling: the emulator scrolls by whole rows, and the
    /// remaining fraction of a row is drawn as a pixel offset. If the
    /// emulator could not scroll as far as asked (the top or bottom of the
    /// scrollback), the offset, and any glide, is dropped.
    pub(super) fn glide(&mut self, delta: ScrollDelta, cx: &mut Context<Self>) {
        let screen = self.pane.read(cx).screen();
        let extent = |screen: &std::sync::Mutex<termfiles_terminal_protocol::Screen>| {
            let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
            (screen.scroll_above, screen.scroll_below)
        };
        let (before, _) = extent(&screen);
        let rows = self.wheel.glide(delta, self.metrics.line_height);
        if rows != 0 {
            self.pane
                .update(cx, |terminal, cx| terminal.send(Command::Scroll(rows), cx));
        }
        let (after, below) = extent(&screen);
        let moved = after as isize - before as isize;
        if moved != rows || below == 0 {
            self.wheel.stop();
        }
        self.find_hyperlink(cx);
        cx.notify();
    }
}

/// Call `frame` for each frame of a glide, with the time since the last,
/// until it says the glide is over.
pub(super) fn each_glide_frame(
    cx: &mut Context<TerminalPanel>,
    frame: fn(&mut TerminalPanel, std::time::Duration, &mut Context<TerminalPanel>) -> bool,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut last = cx.background_executor().now();
        loop {
            cx.background_executor().timer(GLIDE_FRAME).await;
            let now = cx.background_executor().now();
            let elapsed = now - last;
            last = now;
            let going = this.update(cx, |panel, cx| frame(panel, elapsed, cx));
            if !matches!(going, Ok(true)) {
                break;
            }
        }
    })
}

/// Rows of scrollback per mouse wheel notch.
pub(super) const ROWS_PER_NOTCH: f32 = 3.0;

/// How quickly a glide slows: in this time it covers all but a third
/// (1/e) of what it had left, so nearly all of its way in three times it.
const GLIDE_PACE: std::time::Duration = std::time::Duration::from_millis(35);

/// How often a glide moves the view.
const GLIDE_FRAME: std::time::Duration = std::time::Duration::from_millis(8);

/// Turns wheel and touchpad deltas into whole steps: rows of scrollback,
/// or notches sent to a program. A touchpad sends a few pixels per event,
/// less than a row, so the remainder is carried over to the next event
/// instead of being rounded away; a slow swipe then scrolls as far as a
/// fast one.
///
/// With smooth scrolling, the remainder is drawn instead, as a pixel offset.
#[derive(Debug, Default)]
pub struct Wheel {
    /// The remainder of a step, not yet scrolled. Positive is up.
    carried: f32,
    /// The pixel offset the view is drawn at, less than a row.
    offset: Pixels,
    /// How far a glide has still to move the view (a wheel notch, a jump
    /// to a prompt), over the frames to come. Positive is up.
    pending: Pixels,
}

impl Wheel {
    /// The pixel offset the view is drawn at.
    pub fn offset(&self) -> Pixels {
        self.offset
    }

    /// Smooth scrolling: moves the view by `delta` and returns the whole
    /// rows to scroll the emulator by, with the sign [`Command::Scroll`]
    /// uses (negative is back into the scrollback). The rest becomes the
    /// pixel offset. A mouse wheel notch is [`ROWS_PER_NOTCH`] rows.
    pub fn glide(&mut self, delta: ScrollDelta, line_height: Pixels) -> isize {
        let line_height = line_height.max(px(1.0));
        // Positive is up, which scrolls back into the scrollback.
        let turned = match delta {
            ScrollDelta::Lines(point) => line_height * (point.y * ROWS_PER_NOTCH),
            ScrollDelta::Pixels(point) => point.y,
        };
        let at = self.offset - turned;
        let mut rows = (at / line_height).floor();
        self.offset = at - line_height * rows;
        // Steps that add up to whole rows can land a hair short of one, in
        // rounding; that is the row itself, drawn in place.
        if self.offset > line_height - px(0.01) {
            rows += 1.0;
        }
        if self.offset < px(0.01) || self.offset > line_height - px(0.01) {
            self.offset = px(0.0);
        }
        rows as isize
    }

    /// Drop the pixel offset, and any glide: the view reached the top or
    /// the bottom of the scrollback and cannot move further.
    pub fn stop(&mut self) {
        self.offset = px(0.0);
        self.pending = px(0.0);
    }

    /// Whether a glide is under way.
    pub fn gliding(&self) -> bool {
        self.pending != px(0.0)
    }

    /// Whether a glide is under way back into the scrollback, which leaves
    /// the bottom before its first frame has moved the view.
    pub fn gliding_up(&self) -> bool {
        self.pending > px(0.0)
    }

    /// Add `distance` to the glide. What would leave more than `screenful`
    /// to glide is jumped at once instead: the whole rows returned, to
    /// scroll the emulator by now, with the sign [`Command::Scroll`] uses.
    pub fn aim(&mut self, distance: Pixels, screenful: Pixels, line_height: Pixels) -> isize {
        let line_height = line_height.max(px(1.0));
        self.pending += distance;
        let over = self.pending.abs() - screenful;
        if over <= px(0.0) {
            return 0;
        }
        let rows = (over / line_height).ceil();
        if self.pending > px(0.0) {
            self.pending -= line_height * rows;
            -(rows as isize)
        } else {
            self.pending += line_height * rows;
            rows as isize
        }
    }

    /// The part of the glide to move now, `elapsed` after the last frame:
    /// most of what is left early on, less and less after, so the view
    /// slows to a stop. The last half pixel goes at once.
    pub fn ease(&mut self, elapsed: std::time::Duration) -> Pixels {
        let part = 1.0 - (-elapsed.as_secs_f32() / GLIDE_PACE.as_secs_f32()).exp();
        let step = self.pending * part;
        if (self.pending - step).abs() < px(0.5) {
            return self.finish();
        }
        self.pending -= step;
        step
    }

    /// End the glide: all that was left of it, to move now.
    pub fn finish(&mut self) -> Pixels {
        std::mem::replace(&mut self.pending, px(0.0))
    }
    /// Scrolling one row at a time, or sending notches to a program: the
    /// whole steps `delta` adds up to with the carried remainder. Positive
    /// is up. A mouse wheel notch is [`ROWS_PER_NOTCH`] rows, or one notch
    /// sent; a touchpad scrolls one row, or one notch, per `line_height`
    /// swiped, so the text keeps up with the fingers.
    pub fn take(
        &mut self,
        delta: ScrollDelta,
        phase: gpui::TouchPhase,
        line_height: Pixels,
        reporting: bool,
    ) -> isize {
        let turned = match delta {
            ScrollDelta::Lines(point) if reporting => point.y,
            ScrollDelta::Lines(point) => point.y * ROWS_PER_NOTCH,
            ScrollDelta::Pixels(point) => point.y / line_height.max(px(1.0)),
        };
        // A new swipe, or a change of direction, starts from zero: the old
        // remainder would scroll a row the user did not ask for.
        if phase == gpui::TouchPhase::Started || turned * self.carried < 0.0 {
            self.carried = 0.0;
        }
        self.carried += turned;
        let whole = self.carried.trunc();
        self.carried -= whole;
        whole as isize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TouchPhase, point};

    const LINE: Pixels = px(20.0);

    fn pixels(y: f32) -> ScrollDelta {
        ScrollDelta::Pixels(point(px(0.0), px(y)))
    }

    #[test]
    fn a_touchpad_moves_a_row_a_line_height_however_slowly() {
        let mut wheel = Wheel::default();
        let rows: Vec<isize> = (0..8)
            .map(|_| wheel.take(pixels(5.0), TouchPhase::Moved, LINE, false))
            .collect();
        assert_eq!(rows, [0, 0, 0, 1, 0, 0, 0, 1], "four turns of 5 px, a row");
        assert_eq!(
            wheel.take(pixels(-45.0), TouchPhase::Moved, LINE, false),
            -2
        );
    }

    #[test]
    fn turning_back_or_a_new_swipe_drops_what_was_carried() {
        let mut wheel = Wheel::default();
        wheel.take(pixels(15.0), TouchPhase::Moved, LINE, false);
        assert_eq!(wheel.take(pixels(-15.0), TouchPhase::Moved, LINE, false), 0);
        assert_eq!(wheel.take(pixels(-5.0), TouchPhase::Moved, LINE, false), -1);
        wheel.take(pixels(15.0), TouchPhase::Moved, LINE, false);
        assert_eq!(
            wheel.take(pixels(15.0), TouchPhase::Started, LINE, false),
            0
        );
    }

    #[test]
    fn a_wheel_notch_is_three_rows_or_one_report() {
        let notch = ScrollDelta::Lines(point(0.0, -1.0));
        let mut wheel = Wheel::default();
        assert_eq!(wheel.take(notch, TouchPhase::Moved, LINE, false), -3);
        assert_eq!(wheel.take(notch, TouchPhase::Moved, LINE, true), -1);
        // A wheel that sends thirds of a notch adds up too.
        let third = ScrollDelta::Lines(point(0.0, 1.0 / 3.0));
        let rows: Vec<isize> = (0..3)
            .map(|_| wheel.take(third, TouchPhase::Moved, LINE, true))
            .collect();
        assert_eq!(rows.iter().sum::<isize>(), 1);
    }

    /// Smooth scrolling: a swipe up scrolls the emulator back a row as soon
    /// as it starts, and the offset covers the part of that row not yet
    /// swiped; a swipe down scrolls a row only once a whole row is passed.
    #[test]
    fn gliding_keeps_what_is_left_of_a_row_as_the_offset() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.glide(pixels(5.0), LINE), -1, "into the row above");
        assert_eq!(wheel.offset(), px(15.0));
        assert_eq!(wheel.glide(pixels(5.0), LINE), 0);
        assert_eq!(wheel.offset(), px(10.0));
        assert_eq!(wheel.glide(pixels(-25.0), LINE), 1, "back past it");
        assert_eq!(wheel.offset(), px(15.0));
        assert_eq!(wheel.glide(pixels(15.0), LINE), 0);
        assert_eq!(wheel.offset(), px(0.0), "a whole row, drawn in place");

        let notch = ScrollDelta::Lines(point(0.0, 1.0));
        assert_eq!(wheel.glide(notch, LINE), -3, "a notch is three rows");
        assert_eq!(wheel.offset(), px(0.0));
        wheel.glide(pixels(5.0), LINE);
        wheel.stop();
        assert_eq!(wheel.offset(), px(0.0));
    }

    /// A glide moves most of its way early and slows to a stop, covering
    /// all of it in about a tenth of a second.
    #[test]
    fn a_glide_slows_to_a_stop() {
        let frame = std::time::Duration::from_millis(8);
        let mut wheel = Wheel::default();
        assert_eq!(wheel.aim(px(60.0), px(200.0), LINE), 0);
        let steps: Vec<f32> =
            std::iter::from_fn(|| wheel.gliding().then(|| f32::from(wheel.ease(frame)))).collect();
        assert!((steps.iter().sum::<f32>() - 60.0).abs() < 0.001);
        // Each step shorter than the one before, but for the last, which
        // takes what is left at once.
        let slowing = &steps[..steps.len() - 1];
        assert!(slowing.windows(2).all(|pair| pair[0] >= pair[1]));
        assert!(steps.len() * 8 < 200, "{} frames", steps.len());
    }

    /// More than a screenful to go is jumped, in whole rows, but for the
    /// last screenful; down as up.
    #[test]
    fn a_long_glide_jumps_all_but_a_screenful() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.aim(px(-500.0), px(200.0), LINE), 15);
        assert_eq!(wheel.finish(), px(-200.0));
        assert_eq!(wheel.aim(px(150.0), px(200.0), LINE), 0);
        assert_eq!(wheel.aim(px(65.0), px(200.0), LINE), -1, "added up");
        assert_eq!(wheel.finish(), px(195.0));
        assert!(!wheel.gliding());
    }
}
