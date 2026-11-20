//! A terminal as a dock panel: the shell, its screen, and the loop that reads
//! the shell's output.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, DispatchPhase, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollDelta, ScrollWheelEvent,
    Task, WeakEntity, Window, canvas, div, px, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::ContextMenuExt as _;

use termfiles_files::DraggedFiles;
use termfiles_terminal::metrics::CellMetrics;
use termfiles_terminal::pane::TerminalPane;
use termfiles_terminal::view::TerminalElement;
use termfiles_terminal::{
    KeyAction, MouseAction, MouseButton as TermMouseButton, MouseInput, PointerPos, Rgb8, Size,
    TerminalStyle,
};

use crate::actions::context;
use crate::actions::terminal::{Copy, Paste, SelectAll};
use crate::actions::workspace::{
    AttachTo, OpenLinkedFiles, OpenLinkedTerminal, SendMovesTo, SplitPane,
};
use crate::settings::{Settings, TerminalSettings};
use crate::shells::{Start, typed_paths};

use super::chrome::docked_title_suffix;
use super::link::{Link, ShellCd};
use super::workspace::Workspace;

/// How much output one frame may consume from a busy shell.
///
/// Bounded because the painter, not the parser, is what costs: draining the
/// whole channel before each paint lets a fast producer make the amount to draw
/// grow with the backlog, so the screen falls further behind with every frame.
const MAX_CHUNKS_PER_FRAME: usize = 64;

/// How often a selection held past the top or bottom scrolls the view.
const EDGE_SCROLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// How often a waiting directory change checks whether the shell is back at
/// its prompt.
const PROMPT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// The program a new terminal runs: `[terminal] shell`, else nushell, whatever
/// `$SHELL` says — nushell runs a script that lets its linked panes move it (see
/// [`crate::shells`]). A terminal whose shell will not start falls back to
/// `/bin/sh`.
pub(super) fn default_shell(cx: &App) -> String {
    Settings::get(cx)
        .terminal
        .shell
        .clone()
        .unwrap_or_else(|| "nu".into())
}

/// A theme color for the terminal crate, which keeps its own color type.
fn rgb8(color: u32) -> Rgb8 {
    let [_, r, g, b] = color.to_be_bytes();
    Rgb8::new(r, g, b)
}

/// The terminal's font, from `[terminal]`.
fn terminal_style(settings: &TerminalSettings) -> TerminalStyle {
    TerminalStyle {
        font_family: settings.font_family.clone().into(),
        font_size: px(settings.font_size),
        line_height_factor: settings.line_height,
        ..TerminalStyle::default()
    }
}

/// The grid a laid-out area implies.
pub(super) fn grid_for(metrics: &CellMetrics, area: Bounds<Pixels>) -> Size {
    let (cols, rows) = metrics.grid_size(area.size);
    let (cell_width, cell_height) = metrics.cell_size_px();
    Size {
        cols,
        rows,
        cell_width,
        cell_height,
    }
}

/// A short name for the program a terminal runs, for its tab: `/bin/bash`
/// reads as `bash`.
pub(super) fn shell_label(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

/// The action a key-down carries: gpui marks a key that is already down with
/// `is_held`, the platform's own repeat detection.
fn key_action(event: &KeyDownEvent) -> KeyAction {
    if event.is_held {
        KeyAction::Repeat
    } else {
        KeyAction::Press
    }
}

/// One terminal, as a dock panel.
///
/// The pane owns the child process and the screen; this owns the read loop, so
/// a panel that is dropped stops reading and ends its child with it.
pub struct TerminalPanel {
    pub(super) pane: Entity<TerminalPane>,
    pub(super) focus: FocusHandle,
    pub(super) style: TerminalStyle,
    pub(super) metrics: CellMetrics,
    /// The grid the emulator last agreed to, so a resize that does not move a
    /// whole cell does not ask the child to redraw.
    pty_size: Size,
    /// Where the grid was last laid out, captured during prepaint (whose hook
    /// gets the app context, not this view's — hence the shared cell).
    pub(super) area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Holds the read loop alive; dropped with the panel.
    pump: Option<Task<()>>,
    /// The program this panel runs, for the tab label.
    shell: String,
    /// The shell a layout asked for, which saving the layout keeps; `None`
    /// for the configured one, so a saved layout follows the config.
    pub(super) layout_shell: Option<String>,
    /// Where the shell started, for when its directory now cannot be read.
    pub(super) start_dir: Option<PathBuf>,
    /// Who a button press on the grid went to, until it is released.
    ///
    /// Decided once, at the press, so a gesture cannot start as a report to
    /// the child and end as a selection (or the other way round) because the
    /// child switched modes or Shift was let go halfway.
    grab: Option<MouseGrab>,
    /// Where a selecting drag last had the pointer, which may be outside
    /// the pane; `None` until it first moves.
    drag_at: Option<gpui::Point<Pixels>>,
    /// Scrolls a selecting drag held past the top or bottom; dropped, which
    /// stops it, when the drag ends. See [`Self::start_edge_scroll`].
    edge_scroll: Option<Task<()>>,
    /// Asking the shell to change directory, for a linked pane.
    shell_cd: ShellCd,
    /// The panes this one is linked with, if any.
    pub(super) link: Option<Link>,
    /// The workspace holding the pane, which knows what is sent to it.
    /// Set once the workspace has made the pane; a pane made on its own (in
    /// a test) has none, and offers no split.
    pub(super) workspace: WeakEntity<Workspace>,
    /// In a hidden group, and so not drawn.
    pub(super) hidden: bool,
    /// The shell's directory when it was last looked at, so a move is
    /// reported once. It starts where the shell does, so starting is not one.
    last_cwd: Option<PathBuf>,
}

/// Where the mouse button that is down was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseGrab {
    /// The terminal itself took it: the left button selects.
    Selecting,
    /// The child asked for the mouse, and this button is being reported.
    Reporting(TermMouseButton),
}

/// An element that paints nothing and, for the frame it is in, hears every
/// mouse move in the window and hands it to the panel's
/// [`TerminalPanel::on_drag`] — so a drag goes on when the pointer leaves the
/// pane. The render includes it only while a drag lasts.
fn drag_listener(panel: WeakEntity<TerminalPanel>) -> impl IntoElement {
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

impl EventEmitter<PanelEvent> for TerminalPanel {}

/// Raised once when a terminal's child process has ended, so the workspace
/// closes the panel.
pub struct TerminalExited;

impl EventEmitter<TerminalExited> for TerminalPanel {}

/// Raised when a linked terminal's shell has changed directory, with where
/// it is now.
pub struct TerminalMoved(pub PathBuf);

impl EventEmitter<TerminalMoved> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalPanel {
    /// Build a panel around a freshly started shell.
    pub fn new(
        program: &str,
        start: &Start,
        cwd: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Self, anyhow::Error> {
        let settings = Settings::get(cx);
        let style = terminal_style(&settings.terminal);
        let theme = settings.theme.clone();
        let metrics = CellMetrics::measure_in(&style, cx);
        let pty_size = grid_for(&metrics, window.bounds());
        // The child is started first: it is the fallible step, and `cx.new`
        // cannot hand a `Result` back.
        let link_env = ShellCd::env(cx.entity_id());
        let env: Vec<_> = link_env
            .iter()
            .chain(&start.env)
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let mut pane = TerminalPane::with_env(program, &start.args, cwd, &env, pty_size)?;
        pane.set_default_colors(
            rgb8(theme.foreground),
            rgb8(theme.background),
            rgb8(theme.cursor),
        );
        Ok(Self {
            pane: cx.new(|_| pane),
            focus: cx.focus_handle(),
            style,
            metrics,
            pty_size,
            area: Rc::new(Cell::new(None)),
            pump: None,
            shell: program.to_string(),
            layout_shell: None,
            start_dir: cwd.map(Path::to_path_buf),
            grab: None,
            drag_at: None,
            edge_scroll: None,
            shell_cd: ShellCd::default(),
            link: None,
            workspace: WeakEntity::new_invalid(),
            hidden: false,
            last_cwd: cwd.map(Path::to_path_buf),
        })
    }

    /// Whether the mouse goes to the child: it asked for it, and Shift is not
    /// held. Shift is the usual way to select text in spite of a program
    /// that tracks the mouse, so it is never reported.
    fn reports_mouse(&self, modifiers: gpui::Modifiers, cx: &App) -> bool {
        !modifiers.shift && self.pane.read(cx).is_mouse_tracking()
    }

    /// Send one mouse event to the child.
    fn report(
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
            modifiers,
            pos,
        };
        self.pane.update(cx, |terminal, _| terminal.mouse(input));
    }

    /// The grid position under a window-space point.
    ///
    /// The cell comes from the painted metrics, which may be fractional; the
    /// pixel position is restated in the pane's whole-pixel cells, which is
    /// the grid the selection gesture is told about, so the two agree on
    /// which side of a cell the pointer is on. A point off the grid is
    /// clamped onto its nearest edge, which is where a drag that has left
    /// the pane goes on selecting (or is reported) from.
    fn pointer_at(&self, position: gpui::Point<Pixels>) -> Option<PointerPos> {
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

    fn on_mouse_down(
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
                self.pane
                    .update(cx, |terminal, _| terminal.select_press(pos));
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
                    self.pane.update(cx, |terminal, _| terminal.paste(&text));
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// A move with no button held, over the panel: only any-event tracking
    /// (1003) reports it. Moves during a drag go to [`Self::on_drag`].
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    fn on_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(pos) = self.pointer_at(event.position) else {
            return;
        };
        match self.grab {
            Some(MouseGrab::Selecting) => {
                self.drag_at = Some(event.position);
                self.pane
                    .update(cx, |terminal, _| terminal.select_drag(pos));
                cx.notify();
            }
            // Whether the mode reports a drag is the encoder's call.
            Some(MouseGrab::Reporting(button)) => {
                self.report(MouseAction::Motion, Some(button), event.modifiers, pos, cx);
            }
            None => {}
        }
    }

    /// How many rows the pointer is past the grid's top (negative) or bottom
    /// (positive) edge, counting a part row as one; zero within it.
    fn rows_outside(&self, position: gpui::Point<Pixels>) -> isize {
        let Some(area) = self.area.get() else {
            return 0;
        };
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
    fn start_edge_scroll(&mut self, cx: &mut Context<Self>) {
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
        self.pane.update(cx, |terminal, _| {
            terminal.scroll(rows.clamp(-limit, limit));
            terminal.select_drag(pos);
        });
        cx.notify();
    }

    /// End the gesture, wherever the button came up — only for the button
    /// that started it. A finished selection also goes to the primary
    /// selection, as an X11 or Wayland desktop expects, so a middle click
    /// elsewhere pastes it.
    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let button = terminal_button(event.button);
        let pos = self.pointer_at(event.position);
        match self.grab {
            Some(MouseGrab::Selecting) if button == Some(TermMouseButton::Left) => {
                self.grab = None;
                self.drag_at = None;
                self.edge_scroll = None;
                if let Some(pos) = pos {
                    self.pane
                        .update(cx, |terminal, _| terminal.select_release(pos));
                }
                if let Some(text) = self.pane.read(cx).selected_text() {
                    cx.write_to_primary(ClipboardItem::new_string(text));
                }
                cx.notify();
            }
            Some(MouseGrab::Reporting(held)) if button == Some(held) => {
                self.grab = None;
                if let Some(pos) = pos {
                    self.report(MouseAction::Release, Some(held), event.modifiers, pos, cx);
                }
            }
            _ => {}
        }
    }

    /// The wheel: notches for a child that tracks the mouse, the scrollback
    /// otherwise.
    fn on_scroll_wheel(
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
        self.pane
            .update(cx, |terminal, _| terminal.scroll(-lines * 3));
        cx.notify();
    }

    /// Put the selected text on the clipboard. Nothing selected, nothing
    /// copied: the clipboard keeps what it had.
    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.pane.read(cx).selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Select the scrollback and the screen. Like a selection made with the
    /// mouse, it also becomes the primary selection.
    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |terminal, _| terminal.select_all());
        if let Some(text) = self.pane.read(cx).selected_text() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    /// Report the shell's move to a new directory, if it has moved since this
    /// last looked; the workspace decides who hears it (a link, the panes it
    /// sends to). Runs after each chunk of output: a `cd` is followed by a
    /// prompt, which is output. A move another pane asked for is not
    /// reported: whoever sent it is there already.
    fn notice_move(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.pane.read(cx).cwd() else {
            return;
        };
        if self.last_cwd.as_ref() == Some(&cwd) {
            return;
        }
        self.last_cwd = Some(cwd.clone());
        if self.shell_cd.taken.as_ref() == Some(&cwd) {
            self.shell_cd.taken = None;
            return;
        }
        cx.emit(TerminalMoved(cwd));
    }

    /// Ask the shell to change to `dir`, unless it is there already or does
    /// not run the script: as soon as it is at its prompt, which is at once
    /// unless a program is running. See [`ShellCd`].
    pub(super) fn request_cd(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let here = self.pane.read(cx).cwd();
        if here.as_deref() == Some(dir) {
            return;
        }
        if !self.shell_cd.takes_part {
            return;
        }
        self.shell_cd.pending = Some(dir.to_path_buf());
        self.shell_cd.waiter = Some(cx.spawn(async move |this, cx| {
            loop {
                let done = this.update(cx, |panel, cx| panel.offer_cd(cx));
                if !matches!(done, Ok(false)) {
                    break;
                }
                cx.background_executor().timer(PROMPT_POLL_INTERVAL).await;
            }
        }));
    }

    /// Send the shell the key that has it ask for its directory, once its
    /// line editor is reading keys; whether there is nothing left to wait
    /// for. Polled, since nothing says when a program has ended.
    fn offer_cd(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shell_cd.pending.is_none() {
            return true;
        }
        if !self.pane.read(cx).at_prompt() {
            return false;
        }
        self.pane
            .update(cx, |pane, _| pane.type_text(crate::shells::CD_KEY));
        true
    }

    /// The shell has said it runs the script, so moves can be asked of it.
    pub(super) fn shell_ready(&mut self) {
        self.shell_cd.takes_part = true;
    }

    /// The shell asks where to go: the waiting move, if there is one.
    pub(super) fn take_cd(&mut self) -> Option<PathBuf> {
        self.shell_cd.waiter = None;
        let dir = self.shell_cd.pending.take();
        self.shell_cd.taken.clone_from(&dir);
        dir
    }

    /// The tab's title: [`Self::label`], with the link's marker when linked.
    fn title_text(&self, cx: &Context<Self>) -> String {
        let me = cx.entity_id();
        match self.link.as_ref().and_then(|link| link.marker(me)) {
            Some(marker) => format!("{} {marker}", self.label(cx)),
            None => self.label(cx),
        }
    }

    /// The label for this panel's tab: the shell's own title, or the program's
    /// name when it has set none (or an empty one — a mangled `PS1` can).
    pub(super) fn label(&self, cx: &App) -> String {
        self.pane
            .read(cx)
            .title()
            .filter(|title| !title.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| shell_label(&self.shell).to_string())
    }

    /// Start reading the shell's output into the screen.
    ///
    /// Separate from [`Self::new`] because a background read loop started at
    /// construction is a side thread, which a test scheduler refuses.
    ///
    /// The loop ends when the child exits or the reader goes away. The child's
    /// end is reported by `is_running`, not by the channel: the reader thread's
    /// sender lives inside the `Pty`, so the channel stays connected after the
    /// child exits.
    pub fn start_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(output) = self.pane.read(cx).output() else {
            return;
        };
        self.pump = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(chunk) = output.recv_async().await {
                let alive = this.update(cx, |panel, cx| {
                    panel.pane.update(cx, |terminal, _| {
                        terminal.feed(&chunk);
                        terminal.pump_bounded(MAX_CHUNKS_PER_FRAME);
                    });
                    panel.notice_move(cx);
                    cx.notify();
                    panel.pane.read(cx).is_running()
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
            // Draw what the child left, then close the panel, the way a shell
            // exits on `Ctrl-D`.
            let _ = this.update_in(cx, |panel, window, cx| {
                panel.pane.update(cx, |terminal, _| terminal.pump());
                cx.notify();
                window.refresh();
                cx.emit(TerminalExited);
            });
        }));
    }

    /// Match the child's grid to the area the dock gave the panel.
    ///
    /// Run from `render`, against the area the previous frame prepainted: one
    /// frame of lag and no tearing.
    fn sync_size(&mut self, cx: &mut Context<Self>) {
        let Some(area) = self.area.get() else {
            return;
        };
        let size = grid_for(&self.metrics, area);
        if size != self.pty_size {
            self.pty_size = size;
            self.pane.update(cx, |terminal, _| terminal.resize(size));
        }
    }

    /// Send a key to the child. The terminal owns every key while it is
    /// focused and running — the arrows included — and stops the event so the
    /// input handler does not type it a second time (`ls` → `llss`).
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.pane.read(cx).is_running() {
            return;
        }
        self.pane.update(cx, |terminal, _| {
            terminal.key(&event.keystroke, key_action(event))
        });
        cx.stop_propagation();
    }

    /// A release is a keystroke of its own under the Kitty keyboard protocol.
    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.pane
            .update(cx, |terminal, _| terminal.key_released(&event.keystroke));
    }

    /// Files dropped on the terminal: type their paths at the prompt, each
    /// quoted and followed by a space. Typed as a paste, so nothing runs
    /// until Enter; and the terminal takes the keyboard, for the rest of the
    /// command.
    ///
    /// Quoted for the program in the foreground, not the shell this pane
    /// started: bash run from nushell gets bash's quoting, and a program
    /// that is no shell termfiles knows (vim, ssh) gets POSIX quoting. Only
    /// when the foreground cannot be read is it the started shell's.
    pub(super) fn type_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane.read(cx);
        if paths.is_empty() || !pane.is_running() {
            return;
        }
        let program = pane
            .foreground_program()
            .map_or_else(|| self.shell.clone(), |p| p.display().to_string());
        let text = typed_paths(&program, paths);
        self.pane.update(cx, |terminal, _| terminal.paste(&text));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Paste the clipboard's text into the child; see [`TerminalPane::paste`].
    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.is_empty() || !self.pane.read(cx).is_running() {
            return;
        }
        self.pane.update(cx, |terminal, _| terminal.paste(&text));
        cx.notify();
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        // Every terminal shares this name, so a persisted layout could not tell
        // two apart. Give each a distinct name before layouts are persisted.
        "terminal"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }

    /// The dock's own close (its tab's ×, its group menu) would close the
    /// panel behind the workspace's back, past what a close has to do: keep
    /// the window's proportions, and keep a kept group from going with it.
    /// So it is not offered, and the title bar's × is the way to close.
    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl ComponentPanel for TerminalPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().child(self.title_text(cx))
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        Some(docked_title_suffix(
            cx.entity_id(),
            &Settings::get(cx).theme,
        ))
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_size(cx);

        let screen = self.pane.read(cx).screen();
        let background = screen
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .background
            .to_hex();
        let element = TerminalElement::new(screen, self.style.clone(), self.metrics)
            .with_input(self.pane.clone(), self.focus.clone());

        let panel = div()
            .id(("terminal-pane", cx.entity_id()))
            .key_context(context::TERMINAL)
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(rgb(background))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_drop(cx.listener(|panel, files: &DraggedFiles, window, cx| {
                panel.type_paths(&files.paths(), window, cx);
            }))
            .on_drop(cx.listener(|panel, outside: &ExternalPaths, window, cx| {
                panel.type_paths(outside.paths(), window, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            // These moves only arrive while the pointer is over the panel; a
            // drag's are heard window-wide instead (below). The release is
            // caught either way, so the gesture always ends.
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_children_prepainted({
                        let area = self.area.clone();
                        move |bounds: Vec<Bounds<Pixels>>, _window, _cx| {
                            area.set(bounds.first().copied());
                        }
                    })
                    .child(element),
            )
            .when(self.grab.is_some(), |panel| {
                panel.child(drag_listener(cx.weak_entity()))
            });

        // The menu opens on the right button's press, ahead of the panel's own
        // handler, so it cannot be cancelled from there. While the child
        // tracks the mouse the panel is simply not wrapped, and the right
        // button goes to the child instead. Decided per frame, and every
        // chunk of output repaints, so a mode change takes effect at once.
        if self.pane.read(cx).is_mouse_tracking() {
            return panel.into_any_element();
        }
        let has_selection = self.pane.read(cx).has_selection();
        let this = cx.entity_id();
        let workspace = self.workspace.clone();
        let focus = self.focus.clone();
        panel
            .context_menu(move |menu, _window, cx| {
                // Asked when the menu opens: whether a split is allowed
                // depends on what sends to this pane, which the workspace
                // keeps.
                let can_split = workspace
                    .upgrade()
                    .is_some_and(|workspace| workspace.read(cx).can_split(this));
                // The actions go to the terminal the menu was opened on, and its
                // key bindings show beside them.
                menu.action_context(focus.clone())
                    .menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                    .menu("Paste", Box::new(Paste))
                    .separator()
                    .menu("Select All", Box::new(SelectAll))
                    .separator()
                    .menu("Open Linked Terminal", Box::new(OpenLinkedTerminal(this)))
                    .menu("Open Linked File Pane", Box::new(OpenLinkedFiles(this)))
                    .menu_with_disabled("Split", Box::new(SplitPane(this)), !can_split)
                    .separator()
                    .menu("Send Moves To…", Box::new(SendMovesTo(this)))
                    .menu("Attach To…", Box::new(AttachTo(this)))
            })
            .into_any_element()
    }
}
