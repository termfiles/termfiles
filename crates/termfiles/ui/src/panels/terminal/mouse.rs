//! The mouse on a terminal: deciding at a press who the button goes to,
//! reporting it to a child that asked for the mouse, selecting by dragging
//! (on past the pane's edge, scrolling back), and the wheel.

use super::*;

/// How often a selection held past the top or bottom scrolls the view.
const EDGE_SCROLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// Where the mouse button that is down was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseGrab {
    /// The terminal itself took it: the left button selects.
    Selecting,
    /// The child asked for the mouse, and this button is being reported.
    Reporting(TermMouseButton),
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
    pub fn pointer_at(&self, position: gpui::Point<Pixels>) -> Option<PointerPos> {
        // Just short of the far edge, so it still falls in the last cell.
        let within = |value: f32, cells: u16| value.clamp(0.0, (f32::from(cells) - 0.01).max(0.0));
        let area = self.area.get()?;
        let local = position - area.origin;
        let col = within(local.x / self.metrics.advance, self.pty_size.cols);
        let row = within(local.y / self.metrics.line_height, self.pty_size.rows);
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
            self.pointer_at(event.position),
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
            TermMouseButton::Left => {
                self.grab = Some(MouseGrab::Selecting);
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
        if let Some(pos) = self.pointer_at(event.position) {
            self.report(MouseAction::Motion, None, event.modifiers, pos, cx);
        }
    }

    /// A move while a button pressed on the grid is held, wherever the
    /// pointer is: the drag goes on outside the pane, from its nearest edge.
    ///
    /// The panel's own handlers only hear moves over it, so while a gesture
    /// lasts the render registers a window-wide listener that calls this.
    pub fn on_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(pos) = self.pointer_at(event.position) else {
            return;
        };
        match self.grab {
            Some(MouseGrab::Selecting) => {
                if self.hold_hyperlink(event.position, cx) {
                    return;
                }
                self.drag_at = Some(event.position);
                self.pane.update(cx, |terminal, cx| {
                    terminal.send(Command::SelectDrag(pos), cx)
                });
                cx.notify();
            }
            // Whether the mode reports a drag is the encoder's call.
            Some(MouseGrab::Reporting(button)) => {
                self.report(MouseAction::Motion, Some(button), event.modifiers, pos, cx);
            }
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

    /// Keep a selection going while the pointer is held past the top or
    /// bottom: the view scrolls toward it, faster the farther out it is, and
    /// the selection follows to the edge row. Runs for as long as a
    /// selecting drag lasts, so holding the pointer still keeps scrolling.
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
        let rows = self.rows_outside(position);
        let Some(pos) = self.pointer_at(position) else {
            return;
        };
        if rows == 0 {
            return;
        }
        let limit = self.pty_size.rows.max(1) as isize;
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::Scroll(rows.clamp(-limit, limit)), cx);
            terminal.send(Command::SelectDrag(pos), cx);
        });
        cx.notify();
    }

    /// Let go of the selecting gesture at `at`.
    pub fn end_selecting(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.grab = None;
        self.drag_at = None;
        self.edge_scroll = None;
        if let Some(pos) = self.pointer_at(at) {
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = terminal_button(event.button);
        let pos = self.pointer_at(event.position);
        match self.grab {
            Some(MouseGrab::Selecting) if button == Some(TermMouseButton::Left) => {
                self.end_selecting(event.position, cx);
                if let Some(text) = self.pane.read(cx).selected_text() {
                    cx.write_to_primary(ClipboardItem::new_string(text));
                }
                self.release_hyperlink(event, window, cx);
                cx.notify();
            }
            Some(MouseGrab::Reporting(held)) if button == Some(held) => {
                self.grab = None;
                if let Some(pos) = pos {
                    self.report(MouseAction::Release, Some(held), event.modifiers, pos, cx);
                }
            }
            // The end of a link's drag: what was pressed on is done with.
            None if button == Some(TermMouseButton::Left) => self.hyperlinks.pressed = None,
            _ => {}
        }
    }

    /// The wheel: notches for a child that tracks the mouse, the scrollback
    /// otherwise.
    pub fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Positive is the wheel turned up, away from the user.
        let lines = match event.delta {
            ScrollDelta::Lines(point) => point.y.round() as isize,
            ScrollDelta::Pixels(point) => (point.y / px(16.0)).round() as isize,
        };
        if lines == 0 {
            return;
        }
        if self.reports_mouse(event.modifiers, cx)
            && let Some(pos) = self.pointer_at(event.position)
        {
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
            terminal.send(Command::Scroll(-lines * 3), cx)
        });
        self.find_hyperlink(cx);
        cx.notify();
    }
}
