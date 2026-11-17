//! The dockable panes, and the workspace that arranges them.
//!
//! Two panes are dockable, each thin on purpose — the pane crate draws the
//! pixels and gpui-kit's dock decides where they go, so what lives here is only
//! the seam between them:
//!
//! - [`TerminalPanel`] — a whole terminal: the shell, its screen, and the loop
//!   that reads the shell's output. Several can be open at once, each with its
//!   own child process.
//! - [`FilesPanel`] — a directory listing.
//!
//! Both implement gpui-kit's [`Panel`], which is what lets the dock move them
//! between docks, stack them into tabs, and split them. Each one handles its
//! own keys on its own element, so the workspace does not track which panes
//! exist: the dock owns the docked ones, and the workspace only the floating.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Action, Anchor, AnyElement, AnyView, App, AppContext, Axis, Bounds, ClipboardItem, Context,
    Div, DragMoveEvent, Empty, Entity, EntityId, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Render, ScrollDelta, ScrollWheelEvent, SharedString, Stateful, Task, WeakEntity, Window, div,
    px, rgb,
};
use gpui_kit::base::Placement;
use gpui_kit::base::ResizeHandleContext;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    AnyDrag, BasePanel, BasePanelView, DockArea, DockAreaRenderer, DockContext, DockEvent,
    DockLayout, DockPlacement, DockSkin, DropIndicator, InsertTarget, NodeId, PaneNode, PaneRef,
    Panel as ComponentPanel, PanelEvent, PanelId, PanelInfo, PanelState, TabGroupContext,
    TabGroupRenderer, panel_handle,
};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{IconName, Sizable as _};

use termfiles_files::{FilesPane, FilesPaneElement, FilesStyle, home_dir, read_listing};
use termfiles_terminal::metrics::CellMetrics;
use termfiles_terminal::pane::TerminalPane;
use termfiles_terminal::view::TerminalElement;
use termfiles_terminal::{
    KeyAction, MouseAction, MouseButton as TermMouseButton, MouseInput, PointerPos, Rgb8, Size,
    TerminalStyle,
};

// The title-bar buttons are actions rather than click handlers because a
// panel has no handle on the workspace: only the workspace holds both the
// dock and the floating list.
use crate::actions::context;
use crate::actions::files::{GoHome, GoToParent, Open, SelectNext, SelectPrevious};
use crate::actions::terminal::{Copy, Paste, SelectAll};
use crate::actions::workspace::{
    ClosePanel, FloatPanel, NewFiles, NewFilesTab, NewTerminal, NewTerminalTab, OpenCommandPalette,
    SaveLayout, SaveLayoutAs,
};
use crate::layout;
use crate::palette::{Chosen, Palette};
use crate::settings::{Settings, TerminalSettings, Theme};

/// How much output one frame may consume from a busy shell.
///
/// Bounded because the painter, not the parser, is what costs: draining the
/// whole channel before each paint lets a fast producer make the amount to draw
/// grow with the backlog, so the screen falls further behind with every frame.
const MAX_CHUNKS_PER_FRAME: usize = 64;

/// A pane lifted out of the dock, drawn over the layout instead.
///
/// `handle` is the very handle the dock held, so the pane goes back in exactly
/// as it came out — no downcast to its concrete type, and an open terminal does
/// not restart. While afloat this list is the only owner that keeps it alive.
struct FloatingPane {
    handle: Arc<dyn BasePanelView>,
    /// Where the top-left corner sits, in window coordinates.
    origin: gpui::Point<Pixels>,
    /// How far the pointer was from that corner when the drag started; `None`
    /// between drags. Only the pane whose title bar was grabbed has one, which
    /// is what tells its drag moves apart from any other pane's.
    grab: Option<gpui::Point<Pixels>>,
}

impl FloatingPane {
    fn id(&self) -> EntityId {
        self.handle.view().entity_id()
    }
}

/// Where a pane should go in the dock: a tab group, plus the edge of it to
/// split off, or no edge to merge in as another tab.
///
/// The workspace's own copy of the dock's `DropTarget`, whose constructor is
/// the dock's to call — this way placement can be tested without a drag.
#[derive(Clone, Copy)]
struct DropLanding {
    node: NodeId,
    placement: Option<Placement>,
}

/// What a floating pane's title bar drags, so the dock will take it back.
///
/// It travels through the dock's host-owned drag channel (wrapped in
/// [`AnyDrag`]), and the dock answers with `DockEvent::DragDrop` on release.
#[derive(Clone)]
struct FloatingDrag {
    panel: EntityId,
}

/// The drag session a dock reports for a drag it does not own — what a
/// floating pane's title bar drags. The dock numbers its own tab drags from 1.
const HOST_DRAG_SESSION: u64 = 0;

/// Whether a group should paint its drop area at all.
///
/// Docking a floating pane asks for Shift, so its landing zone is only drawn
/// while Shift is held. A dock tab's own drag keeps its area either way.
fn drop_indicator_visible(drag_session: u64, shift: bool) -> bool {
    drag_session != HOST_DRAG_SESSION || shift
}

/// The component skin with its drop area gated on Shift.
///
/// The drop area is painted inside the dock, so wrapping the renderer is the
/// only place the rule can go. Every other hook is passed straight through.
struct ShiftGatedSkin {
    inner: Rc<DockSkin>,
}

impl DockAreaRenderer for ShiftGatedSkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.inner.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.inner.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.inner.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.inner.render_split_handle(handle, window, cx)
    }

    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_dock(dock, content, window, cx)
    }

    fn build_placeholder(
        &self,
        state: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        self.inner.build_placeholder(state, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(ShiftGatedTabs {
            inner: self.inner.tab_group_renderer(),
        })
    }
}

/// One group's appearance, with the drop area the one hook that differs.
struct ShiftGatedTabs {
    inner: Rc<dyn TabGroupRenderer>,
}

impl TabGroupRenderer for ShiftGatedTabs {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.inner.frame(group, window, cx)
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.inner.content_frame(group, window, cx)
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_tab_bar(group, window, cx)
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_active_panel(panel, group, window, cx)
    }

    /// Read when the group paints, and a drag repaints on every move, so
    /// pressing or releasing Shift mid-drag shows on the next frame.
    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !drop_indicator_visible(indicator.drag_session_id(), window.modifiers().shift) {
            return None;
        }
        self.inner.render_drop_indicator(indicator, window, cx)
    }

    fn render_empty(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.inner.render_empty(group, window, cx)
    }
}

/// Build the app's dock: the component skin, with its drop area gated on Shift.
///
/// `DockSkin::dock_area` builds the area around its own renderer, leaving no
/// seam to wrap, so the area is built here instead.
fn dock_area(id: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> Entity<DockArea> {
    cx.new(|cx| {
        let inner = DockSkin::new(cx);
        DockArea::new(id, Some(1), window, cx).with_renderer(Rc::new(ShiftGatedSkin { inner }))
    })
}

/// The program a new terminal runs: `[terminal] shell`, then `$SHELL`, then
/// a bare `/bin/sh`.
fn default_shell(cx: &App) -> String {
    Settings::get(cx)
        .terminal
        .shell
        .clone()
        .or_else(|| std::env::var("SHELL").ok())
        .unwrap_or_else(|| "/bin/sh".into())
}

/// A theme color for the terminal crate, which keeps its own color type.
fn rgb8(color: u32) -> Rgb8 {
    let [_, r, g, b] = color.to_be_bytes();
    Rgb8::new(r, g, b)
}

/// The file pane's colors, from the theme.
fn files_style(theme: &Theme) -> FilesStyle {
    FilesStyle {
        directory: theme.files_directory,
        executable: theme.files_executable,
        selection: theme.files_selection,
        border: theme.files_border,
        text: theme.files_text,
        text_muted: theme.files_text_muted,
        error: theme.files_error,
    }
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
fn grid_for(metrics: &CellMetrics, area: Bounds<Pixels>) -> Size {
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
fn shell_label(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

/// A small control at the end of a pane's title bar: a × to close, a ⇱ to pop
/// the pane out.
///
/// Hand-rolled rather than the dock's own ×, which refuses to appear in a
/// dock's last tab group. The action is dispatched through `window`, not `cx`:
/// `App::dispatch_action` re-enters the window from inside this click and is
/// refused (it logs `window not found`), while the window form defers it.
fn title_button(
    panel: EntityId,
    glyph: &'static str,
    action: impl Action + Clone + 'static,
    theme: &Theme,
) -> impl IntoElement {
    let (hover_bg, hover_text) = (theme.button_hover_background, theme.button_hover_text);
    div()
        .id(format!("title-button-{glyph}-{panel:?}"))
        .debug_selector(move || format!("title-button-{glyph}"))
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(theme.button_text))
        .hover(move |style| style.bg(rgb(hover_bg)).text_color(rgb(hover_text)))
        .cursor_pointer()
        .child(glyph)
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(action.clone()), cx);
        })
}

fn title_controls() -> Div {
    div().flex().flex_row().items_center().gap(px(2.0))
}

/// A docked pane's title-bar controls: add a tab beside it, pop it out, close.
fn docked_title_suffix(panel: EntityId, theme: &Theme) -> impl IntoElement {
    title_controls()
        .child(new_tab_button(panel))
        .child(title_button(panel, "⇱", FloatPanel(panel), theme))
        .child(title_button(panel, "×", ClosePanel(panel), theme))
}

/// A floating pane's title-bar controls: only a ×. It goes back into the dock
/// by Shift-dragging its title bar, which also says *where* it lands.
fn floating_title_suffix(panel: EntityId, theme: &Theme) -> impl IntoElement {
    title_controls().child(title_button(panel, "×", ClosePanel(panel), theme))
}

/// The `+` that opens another pane as a tab in this pane's group.
fn new_tab_button(panel: EntityId) -> impl IntoElement {
    Button::new(format!("new-tab-{panel:?}"))
        .icon(IconName::Plus)
        .tooltip("New tab")
        .xsmall()
        .ghost()
        .debug_selector(|| "new-tab-button".to_string())
        // Under the button, like the dock's own ellipsis menu.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _window, _cx| {
            menu.item(PopupMenuItem::new("Terminal").action(Box::new(NewTerminalTab(panel))))
                .item(PopupMenuItem::new("Files").action(Box::new(NewFilesTab(panel))))
        })
}

/// The action a key-down carries: gpui marks a key that is already down with
/// `is_held`, the platform's own repeat detection.
fn action_of(event: &KeyDownEvent) -> KeyAction {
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
    terminal: Entity<TerminalPane>,
    focus: FocusHandle,
    style: TerminalStyle,
    metrics: CellMetrics,
    /// The grid the emulator last agreed to, so a resize that does not move a
    /// whole cell does not ask the child to redraw.
    pty_size: Size,
    /// Where the grid was last laid out, captured during prepaint (whose hook
    /// gets the app context, not this view's — hence the shared cell).
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Holds the read loop alive; dropped with the panel.
    pump: Option<Task<()>>,
    /// The program this pane runs, for the tab label.
    shell: String,
    /// The shell a layout asked for, which saving the layout keeps; `None`
    /// for the configured one, so a saved layout follows the config.
    asked_shell: Option<String>,
    /// Where the shell started, for when its directory now cannot be read.
    start_dir: Option<PathBuf>,
    /// Who a button press on the grid went to, until it is released.
    ///
    /// Decided once, at the press, so a gesture cannot start as a report to
    /// the child and end as a selection (or the other way round) because the
    /// child switched modes or Shift was let go halfway.
    grab: Option<MouseGrab>,
}

/// Where the mouse button that is down was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseGrab {
    /// The terminal itself took it: the left button selects.
    Selecting,
    /// The child asked for the mouse, and this button is being reported.
    Reporting(TermMouseButton),
}

/// The terminal's name for a gpui button, if the terminal has one.
fn term_button(button: MouseButton) -> Option<TermMouseButton> {
    match button {
        MouseButton::Left => Some(TermMouseButton::Left),
        MouseButton::Middle => Some(TermMouseButton::Middle),
        MouseButton::Right => Some(TermMouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

/// Raised once when a terminal's child process has ended, so the workspace
/// closes the pane.
pub struct TerminalExited;

impl EventEmitter<TerminalExited> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalPanel {
    /// Build a panel around a freshly started shell.
    pub fn new(
        program: &str,
        args: &[String],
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
        let mut pane = TerminalPane::new(program, args, cwd, pty_size)?;
        pane.set_default_colors(
            rgb8(theme.foreground),
            rgb8(theme.background),
            rgb8(theme.cursor),
        );
        Ok(Self {
            terminal: cx.new(|_| pane),
            focus: cx.focus_handle(),
            style,
            metrics,
            pty_size,
            area: Rc::new(Cell::new(None)),
            pump: None,
            shell: program.to_string(),
            asked_shell: None,
            start_dir: cwd.map(Path::to_path_buf),
            grab: None,
        })
    }

    /// Whether the mouse goes to the child: it asked for it, and Shift is not
    /// held. Shift is the usual way to select text in spite of a program
    /// that tracks the mouse, so it is never reported.
    fn reports_mouse(&self, modifiers: gpui::Modifiers, cx: &App) -> bool {
        !modifiers.shift && self.terminal.read(cx).is_mouse_tracking()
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
        self.terminal
            .update(cx, |terminal, _| terminal.mouse(input));
    }

    /// The grid position under a window-space point.
    ///
    /// The cell comes from the painted metrics, which may be fractional; the
    /// pixel position is restated in the pane's whole-pixel cells, which is
    /// the grid the selection gesture is told about, so the two agree on
    /// which side of a cell the pointer is on. A point off the grid is
    /// clamped onto its nearest edge.
    fn pointer_at(&self, position: gpui::Point<Pixels>) -> Option<PointerPos> {
        let area = self.area.get()?;
        let local = position - area.origin;
        let col = (local.x / self.metrics.advance).max(0.0);
        let row = (local.y / self.metrics.line_height).max(0.0);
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
        let (Some(pos), Some(button)) =
            (self.pointer_at(event.position), term_button(event.button))
        else {
            return;
        };
        if self.reports_mouse(event.modifiers, cx) {
            self.grab = Some(MouseGrab::Reporting(button));
            self.report(MouseAction::Press, Some(button), event.modifiers, pos, cx);
            return;
        }
        match button {
            TermMouseButton::Left => {
                self.grab = Some(MouseGrab::Selecting);
                self.terminal
                    .update(cx, |terminal, _| terminal.select_press(pos));
                cx.notify();
            }
            // The X11 and Wayland convention: a middle click pastes what was
            // last selected anywhere on the desktop.
            TermMouseButton::Middle => {
                if let Some(text) = cx.read_from_primary().and_then(|item| item.text())
                    && !text.is_empty()
                    && self.terminal.read(cx).is_running()
                {
                    self.terminal
                        .update(cx, |terminal, _| terminal.paste(&text));
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.pointer_at(event.position) else {
            return;
        };
        match self.grab {
            Some(MouseGrab::Selecting) => {
                self.terminal
                    .update(cx, |terminal, _| terminal.select_drag(pos));
                cx.notify();
            }
            // A drag; whether the mode reports it is the encoder's call.
            Some(MouseGrab::Reporting(button)) => {
                self.report(MouseAction::Motion, Some(button), event.modifiers, pos, cx);
            }
            // A plain move, which only any-event tracking (1003) reports.
            None if self.reports_mouse(event.modifiers, cx) => {
                self.report(MouseAction::Motion, None, event.modifiers, pos, cx);
            }
            None => {}
        }
    }

    /// End the gesture, wherever the button came up — only for the button
    /// that started it. A finished selection also goes to the primary
    /// selection, as an X11 or Wayland desktop expects, so a middle click
    /// elsewhere pastes it.
    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let button = term_button(event.button);
        let pos = self.pointer_at(event.position);
        match self.grab {
            Some(MouseGrab::Selecting) if button == Some(TermMouseButton::Left) => {
                self.grab = None;
                if let Some(pos) = pos {
                    self.terminal
                        .update(cx, |terminal, _| terminal.select_release(pos));
                }
                if let Some(text) = self.terminal.read(cx).selected_text() {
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
        self.terminal
            .update(cx, |terminal, _| terminal.scroll(-lines * 3));
        cx.notify();
    }

    /// Put the selected text on the clipboard. Nothing selected, nothing
    /// copied: the clipboard keeps what it had.
    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.terminal.read(cx).selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Select the scrollback and the screen. Like a selection made with the
    /// mouse, it also becomes the primary selection.
    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |terminal, _| terminal.select_all());
        if let Some(text) = self.terminal.read(cx).selected_text() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    /// The label for this pane's tab: the shell's own title, or the program's
    /// name when it has set none (or an empty one — a mangled `PS1` can).
    fn label(&self, cx: &App) -> String {
        self.terminal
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
        let Some(output) = self.terminal.read(cx).output() else {
            return;
        };
        self.pump = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(chunk) = output.recv_async().await {
                let alive = this.update(cx, |panel, cx| {
                    panel.terminal.update(cx, |terminal, _| {
                        terminal.feed(&chunk);
                        terminal.pump_bounded(MAX_CHUNKS_PER_FRAME);
                    });
                    cx.notify();
                    panel.terminal.read(cx).is_running()
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
            // Draw what the child left, then close the pane, the way a shell
            // exits on `Ctrl-D`.
            let _ = this.update_in(cx, |panel, window, cx| {
                panel.terminal.update(cx, |terminal, _| terminal.pump());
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
            self.terminal
                .update(cx, |terminal, _| terminal.resize(size));
        }
    }

    /// Send a key to the child. The terminal owns every key while it is
    /// focused and running — the arrows included — and stops the event so the
    /// input handler does not type it a second time (`ls` → `llss`).
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal.read(cx).is_running() {
            return;
        }
        self.terminal.update(cx, |terminal, _| {
            terminal.key(&event.keystroke, action_of(event))
        });
        cx.stop_propagation();
    }

    /// A release is a keystroke of its own under the Kitty keyboard protocol.
    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |terminal, _| terminal.key_released(&event.keystroke));
    }

    /// Paste the clipboard's text into the child; see [`TerminalPane::paste`].
    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.is_empty() || !self.terminal.read(cx).is_running() {
            return;
        }
        self.terminal
            .update(cx, |terminal, _| terminal.paste(&text));
        cx.notify();
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        // Every terminal shares this name, so a persisted layout could not tell
        // two apart. Give each a distinct name before layouts are persisted.
        "terminal"
    }
}

impl ComponentPanel for TerminalPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().child(self.label(cx))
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

        let screen = self.terminal.read(cx).screen();
        let background = screen
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .background
            .to_hex();
        let element = TerminalElement::new(screen, self.style.clone(), self.metrics)
            .with_input(self.terminal.clone(), self.focus.clone());

        let pane = div()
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            // Moves only arrive while the pointer is over the pane, so a drag
            // that leaves it stops at the edge; the release is caught either
            // way, so the gesture always ends.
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
            );

        // The menu opens on the right button's press, ahead of the pane's own
        // handler, so it cannot be cancelled from there. While the child
        // tracks the mouse the pane is simply not wrapped, and the right
        // button goes to the child instead. Decided per frame, and every
        // chunk of output repaints, so a mode change takes effect at once.
        if self.terminal.read(cx).is_mouse_tracking() {
            return pane.into_any_element();
        }
        let has_selection = self.terminal.read(cx).has_selection();
        let focus = self.focus.clone();
        pane.context_menu(move |menu, _window, _cx| {
            // The actions go to the terminal the menu was opened on, and its
            // key bindings show beside them.
            menu.action_context(focus.clone())
                .menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                .menu("Paste", Box::new(Paste))
                .separator()
                .menu("Select All", Box::new(SelectAll))
        })
        .into_any_element()
    }
}

/// One directory listing, as a dock panel.
pub struct FilesPanel {
    files: Entity<FilesPane>,
    focus: FocusHandle,
}

impl EventEmitter<PanelEvent> for FilesPanel {}

impl Focusable for FilesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesPanel {
    pub fn new(cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            files: cx.new(|_| FilesPane::new(cwd)),
            focus: cx.focus_handle(),
        }
    }

    /// The directory now in view.
    fn cwd(&self, cx: &App) -> PathBuf {
        self.files.read(cx).cwd.clone()
    }

    /// Read the directory now in view, off the UI thread — a listing touches
    /// the filesystem, and on a network mount that stalls.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let dir = self.cwd(cx);
        cx.spawn(async move |this, cx| {
            let listing = cx
                .background_executor()
                .spawn({
                    let dir = dir.clone();
                    async move { read_listing(&dir) }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                let applied = panel
                    .files
                    .update(cx, |files, _| files.set_listing(&dir, listing));
                if applied {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Move to a directory and repopulate the list.
    fn navigate_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.files.update(cx, |files, _| files.cwd = dir);
        self.reload(cx);
    }

    /// Act on the selected row, the way Enter does.
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        let Some((path, kind)) = self
            .files
            .read(cx)
            .selected_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        if kind.is_dir() {
            self.navigate_to(path, cx);
        } else {
            // TODO: hand non-directory selections to an external opener
            // (`xdg-open`) or a built-in viewer, once there is one to hand to.
            log::info!("opening {} is not implemented yet", path.display());
        }
    }

    // The file pane's actions. Which keys reach them is the keymap's
    // business; see `crate::keymap`.

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.files.update(cx, |files, _| files.move_selection(-1));
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.files.update(cx, |files, _| files.move_selection(1));
        cx.notify();
    }

    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(cx);
        cx.notify();
    }

    fn go_to_parent(&mut self, _: &GoToParent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.files.read(cx).cwd.parent() {
            self.navigate_to(parent.to_path_buf(), cx);
        }
        cx.notify();
    }

    fn go_home(&mut self, _: &GoHome, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(home) = home_dir() {
            self.navigate_to(home, cx);
        }
        cx.notify();
    }
}

impl BasePanel for FilesPanel {
    fn panel_name(&self) -> &'static str {
        "files"
    }
}

impl ComponentPanel for FilesPanel {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("files")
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

impl Render for FilesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(context::FILES)
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::go_to_parent))
            .on_action(cx.listener(Self::go_home))
            .child(FilesPaneElement::new(
                self.files.clone(),
                files_style(&Settings::get(cx).theme),
            ))
    }
}

/// The panes a layout built that the workspace keeps hold of.
#[derive(Default)]
struct Built {
    first_files: Option<Entity<FilesPanel>>,
    first_terminal: Option<Entity<TerminalPanel>>,
}

/// The window's contents: a dock with the file pane and one or more terminals,
/// and any panes that have been popped out to float over it.
pub struct Workspace {
    dock: Entity<DockArea>,
    /// The listing the workspace was built with; new panes start in its
    /// directory. Weak, so closing it really drops it — new panes then start
    /// in the home directory.
    files: WeakEntity<FilesPanel>,
    /// Panes lifted out of the dock, drawn over it. This list owns them.
    floating: Vec<FloatingPane>,
    /// The command palette, while it is open.
    palette: Option<Palette>,
    saving: Saving,
}

/// What saving the layout needs, and what it last said.
#[derive(Default)]
struct Saving {
    /// The layout this window started from; "Save Layout" writes over it.
    /// `None` when the workspace was not built from a file (the tests).
    source: Option<layout::Source>,
    /// Where "Save Layout As" puts a named layout.
    dir: Option<PathBuf>,
    /// The last save's outcome, shown for a few seconds.
    notice: Option<Notice>,
}

struct Notice {
    text: SharedString,
    error: bool,
    /// Takes the notice down; dropped with it, so a newer one is not taken
    /// down early by an older one's timer.
    _dismiss: Task<()>,
}

/// How long a save's outcome stays on screen.
const NOTICE_SECONDS: u64 = 4;

/// A layout tab for a docked pane, if it is one of this app's panes.
fn tab_of(view: AnyView, cx: &App) -> Option<layout::Tab> {
    match view.downcast::<TerminalPanel>() {
        Ok(terminal) => {
            let terminal = terminal.read(cx);
            let dir = terminal
                .terminal
                .read(cx)
                .cwd()
                .or_else(|| terminal.start_dir.clone())
                .or_else(home_dir)?;
            Some(layout::Tab::Terminal {
                dir,
                shell: terminal.asked_shell.clone(),
            })
        }
        Err(view) => {
            let files = view.downcast::<FilesPanel>().ok()?;
            Some(layout::Tab::Files {
                dir: files.read(cx).cwd(cx),
            })
        }
    }
}

/// The dock's center as a layout node: `node` from its tree and `state`, the
/// same node from its dump, which is where the sizes on screen are. Panes the
/// layout cannot describe are left out, and a split left with one child is
/// that child.
///
/// A split's sizes are saved as percentages, so the layout fits a window of
/// another size; the last child takes what is left, so rounding can never
/// make them add up to more than the split.
fn layout_node(
    dock: &DockArea,
    node: &PaneNode,
    state: &PanelState,
    cx: &App,
) -> Option<layout::Node> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => {
            let tabs: Vec<_> = panels
                .iter()
                .filter_map(|panel| tab_of(dock.panel(*panel)?.view(), cx))
                .collect();
            (!tabs.is_empty()).then_some(layout::Node::Tabs(tabs))
        }
        PaneRef::Split { axis, children, .. } => {
            let measured: Vec<f32> = match &state.info {
                PanelInfo::Stack { sizes, .. } => {
                    sizes.iter().map(|size| f32::from(*size)).collect()
                }
                _ => Vec::new(),
            };
            let mut kept: Vec<(Option<f32>, layout::Node)> = Vec::new();
            for (ix, child) in children.iter().enumerate() {
                let Some(child) = state
                    .children
                    .get(ix)
                    .and_then(|state| layout_node(dock, child, state, cx))
                else {
                    continue;
                };
                kept.push((measured.get(ix).copied().filter(|size| *size > 0.0), child));
            }
            if kept.len() <= 1 {
                return kept.pop().map(|(_, child)| child);
            }
            let total: f32 = kept.iter().filter_map(|(size, _)| *size).sum();
            let measured_all = kept.iter().all(|(size, _)| size.is_some());
            let last = kept.len() - 1;
            let children = kept
                .into_iter()
                .enumerate()
                .map(|(ix, (size, child))| {
                    let share = size.filter(|_| measured_all && ix < last).map(|size| {
                        let percent = (size / total * 1000.0).round() / 10.0;
                        layout::Length::Percent(percent.max(0.1))
                    });
                    (share, child)
                })
                .collect();
            Some(layout::Node::Split {
                axis: match axis {
                    Axis::Horizontal => layout::Axis::Horizontal,
                    Axis::Vertical => layout::Axis::Vertical,
                },
                children,
            })
        }
    }
}

impl Workspace {
    /// A workspace arranged as `layout` says.
    pub fn new(layout: &layout::Node, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut built = Built::default();
        let viewport = window.viewport_size();
        let extent = (f32::from(viewport.width), f32::from(viewport.height));
        let tree = Self::build(layout, extent, &mut built, window, cx);

        let dock = dock_area("termfiles", window, cx);
        dock.update(cx, |dock, cx| dock.set_center(tree, window, cx));

        // The keyboard starts on the first terminal, or else the first file
        // pane, in reading order.
        let focus = built
            .first_terminal
            .as_ref()
            .map(|terminal| terminal.read(cx).focus.clone())
            .or_else(|| {
                built
                    .first_files
                    .as_ref()
                    .map(|files| files.read(cx).focus.clone())
            });
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }

        let workspace = Self {
            palette: None,
            saving: Saving::default(),
            dock,
            files: built
                .first_files
                .map(|files| files.downgrade())
                .unwrap_or_else(WeakEntity::new_invalid),
            floating: Vec::new(),
        };
        workspace.watch_dock(window, cx);
        workspace
    }

    /// Build one layout node, and every pane in it, as the dock's own tree.
    ///
    /// `extent` is the node's width and height in pixels, which a split's
    /// percentages are shares of. Children without a size share what the
    /// sized ones leave, so a nested split's percentages are of its own
    /// share, not the window's.
    fn build(
        node: &layout::Node,
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockLayout {
        match node {
            layout::Node::Tabs(tabs) => {
                let mut group = DockLayout::tabs();
                for tab in tabs {
                    // `panel_view` + `panel_handle`, not `panel`: the dock
                    // needs the skin's own presentation handle to draw a
                    // panel's title.
                    let handle = match tab {
                        layout::Tab::Files { dir } => {
                            let files = cx.new(|cx| FilesPanel::new(dir.clone(), cx));
                            files.update(cx, |files, cx| files.reload(cx));
                            built.first_files.get_or_insert_with(|| files.clone());
                            panel_handle(files)
                        }
                        layout::Tab::Terminal { dir, shell } => {
                            let terminal = Self::spawn_terminal(dir, shell.as_deref(), window, cx);
                            built.first_terminal.get_or_insert_with(|| terminal.clone());
                            panel_handle(terminal)
                        }
                    };
                    group = group.panel_view(handle, cx);
                }
                group
            }
            layout::Node::Split { axis, children } => {
                let (along, across) = match axis {
                    layout::Axis::Horizontal => (extent.0, extent.1),
                    layout::Axis::Vertical => (extent.1, extent.0),
                };
                let sizes: Vec<Option<f32>> = children
                    .iter()
                    .map(|(size, _)| size.map(|size| size.resolve(along)))
                    .collect();
                let taken: f32 = sizes.iter().flatten().sum();
                let free = sizes.iter().filter(|size| size.is_none()).count();
                let share = if free == 0 {
                    0.0
                } else {
                    (along - taken).max(0.0) / free as f32
                };

                let mut split = match axis {
                    layout::Axis::Horizontal => DockLayout::h_split(),
                    layout::Axis::Vertical => DockLayout::v_split(),
                };
                for ((_, child), size) in children.iter().zip(sizes) {
                    let length = size.unwrap_or(share);
                    let child_extent = match axis {
                        layout::Axis::Horizontal => (length, across),
                        layout::Axis::Vertical => (across, length),
                    };
                    let child = Self::build(child, child_extent, built, window, cx);
                    split = split.child(child, size.map(px));
                }
                split
            }
        }
    }

    /// Subscribe to the dock's one event type: layout changes and host-owned
    /// drops. Split out so a test that assembles a workspace by hand wires the
    /// same path a real drag travels.
    fn watch_dock(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(&self.dock, window, Workspace::on_dock_event)
            .detach();
    }

    /// The directory new panes start in.
    fn cwd(&self, cx: &App) -> PathBuf {
        self.files
            .upgrade()
            .map(|files| files.read(cx).cwd(cx))
            .or_else(home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Build a terminal panel running the user's shell, and start its read
    /// loop. A shell that will not start must not take the window with it, so
    /// `/bin/sh` is tried next.
    ///
    /// Every terminal is subscribed here, so a pane whose child process ends is
    /// closed wherever it sits, docked or floating.
    fn spawn_terminal(
        cwd: &Path,
        shell: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPanel> {
        let asked_shell = shell.map(str::to_owned);
        let shell = asked_shell.clone().unwrap_or_else(|| default_shell(cx));
        let panel = cx.new(|cx| {
            let mut panel =
                TerminalPanel::new(&shell, &[], Some(cwd), window, cx).unwrap_or_else(|err| {
                    log::error!("failed to start {shell}: {err:#}; falling back to /bin/sh");
                    TerminalPanel::new("/bin/sh", &[], Some(cwd), window, cx)
                        .expect("a shell must exist")
                });
            panel.asked_shell = asked_shell;
            panel
        });
        panel.update(cx, |panel, cx| panel.start_pump(window, cx));
        cx.subscribe_in(
            &panel,
            window,
            |workspace, terminal, _: &TerminalExited, window, cx| {
                workspace.remove_panel(terminal.entity_id(), window, cx);
            },
        )
        .detach();
        panel
    }

    /// Open a terminal, as a tab in `beside`'s group or in a group of its own.
    fn open_terminal(
        &mut self,
        beside: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let terminal = Self::spawn_terminal(&self.cwd(cx), None, window, cx);
        self.open_in_dock(panel_handle(terminal), beside, window, cx);
    }

    /// Open a file pane, as a tab in `beside`'s group or in a group of its own.
    fn open_files(
        &mut self,
        beside: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = self.cwd(cx);
        let files = cx.new(|cx| FilesPanel::new(cwd, cx));
        files.update(cx, |files, cx| files.reload(cx));
        self.open_in_dock(panel_handle(files), beside, window, cx);
    }

    /// Put a new pane in the dock. A `beside` the dock no longer holds (it was
    /// closed between the click and the action) falls back to a group of its
    /// own rather than losing the pane.
    fn open_in_dock(
        &mut self,
        handle: Arc<dyn BasePanelView>,
        beside: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let landing = beside
            .and_then(|panel| {
                self.dock
                    .read(cx)
                    .layout(DockPlacement::Center)?
                    .find_panel_node(PanelId::from(panel))
            })
            .map(|node| DropLanding {
                node,
                placement: None,
            });
        self.dock.update(cx, |dock, cx| {
            insert_panel(dock, handle, landing, window, cx);
        });
    }

    fn floating_ix(&self, panel: EntityId) -> Option<usize> {
        self.floating.iter().position(|pane| pane.id() == panel)
    }

    fn floating_mut(&mut self, panel: EntityId) -> Option<&mut FloatingPane> {
        self.floating.iter_mut().find(|pane| pane.id() == panel)
    }

    /// Close one pane, docked or floating.
    ///
    /// A floating pane is not in the dock at all; dropping it from the list is
    /// what closes it. A docked one is closed by the dock, whose layout event
    /// then decides whether the window goes too.
    fn remove_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.floating_ix(panel) {
            self.floating.remove(ix);
            self.close_window_if_empty(window, cx);
            cx.notify();
            return;
        }
        self.dock.update(cx, |dock, cx| {
            remove_from_dock(dock, panel, window, cx);
        });
    }

    /// Lift a pane out of the dock so it floats over the rest.
    ///
    /// The dock's layout event this fires is only queued, so the pane is in
    /// `floating` by the time [`Self::on_dock_event`] decides whether the
    /// window is empty. The origin is staggered so a second pane does not land
    /// exactly on the first.
    fn float_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.floating_ix(panel).is_some() {
            return;
        }
        let Some(handle) = self
            .dock
            .update(cx, |dock, cx| remove_from_dock(dock, panel, window, cx))
        else {
            return;
        };
        let step = px(24.0) * self.floating.len() as f32;
        self.floating.push(FloatingPane {
            handle,
            origin: gpui::Point::new(px(64.0) + step, px(64.0) + step),
            grab: None,
        });
        cx.notify();
    }

    /// Put a floating pane back into the dock, where the drop landed.
    fn dock_panel(
        &mut self,
        panel: EntityId,
        landing: DropLanding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.floating_ix(panel) else {
            return;
        };
        let handle = self.floating.remove(ix).handle;
        self.dock.update(cx, |dock, cx| {
            insert_panel(dock, handle, Some(landing), window, cx);
        });
        cx.notify();
    }

    /// Close the window if neither a docked nor a floating pane is left.
    fn close_window_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_empty() && self.dock.read(cx).is_empty(DockPlacement::Center, cx) {
            window.remove_window();
        }
    }

    /// Something the dock reported: its layout changed, or a floating pane's
    /// drag was released over one of its groups.
    ///
    /// `DragDrop` arrives only for a release over a group, so it is both where
    /// the pane landed and the signal that it landed at all. Docking needs
    /// Shift held at the release — a plain release over the dock is a pane
    /// being moved — and the mouse-up has already set the window's modifiers by
    /// the time this runs. Every event also re-decides the window, since a pane
    /// can leave the dock many ways and only the dock sees all of them.
    fn on_dock_event(
        &mut self,
        _dock: &Entity<DockArea>,
        event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let DockEvent::DragDrop { item, target } = event
            && let Some(drag) = item.value().downcast_ref::<FloatingDrag>()
            && window.modifiers().shift
        {
            let landing = DropLanding {
                node: target.node(),
                placement: target.placement(),
            };
            self.dock_panel(drag.panel, landing, window, cx);
        }
        self.close_window_if_empty(window, cx);
    }
}

/// Take a pane out of the dock, handing back the handle the dock held.
///
/// The dock removes by concrete entity type, so the view is cast to the two
/// kinds this app docks. The dock tells the panel it was removed; whoever
/// keeps the returned handle decides whether the pane lives on.
fn remove_from_dock(
    dock: &mut DockArea,
    panel: EntityId,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> Option<Arc<dyn BasePanelView>> {
    let handle = dock.panel(PanelId::from(panel))?.clone();
    let view = handle.view();
    if let Ok(terminal) = view.clone().downcast::<TerminalPanel>() {
        dock.remove_panel(terminal, window, cx);
    } else if let Ok(files) = view.downcast::<FilesPanel>() {
        dock.remove_panel(files, window, cx);
    } else {
        return None;
    }
    Some(handle)
}

/// Put a pane into the dock: at `landing` (merged into that group, or split
/// off one of its edges), or with no landing in a group of its own right of
/// the last one.
///
/// Two dock calls, because neither does the whole job: `add_panel_view`
/// registers the panel but always merges into the *first* tab group, and
/// `move_panel` places it anywhere but only once the dock holds it.
///
/// `add_panel_view` also activates the panel in the first group, and the move
/// leaves that group's displayed index where the insert put it — so a group
/// the user never touched would switch tabs. What it was displaying is
/// captured first and restored at the end, unless the pane was meant for that
/// very group as a tab.
fn insert_panel(
    dock: &mut DockArea,
    handle: Arc<dyn BasePanelView>,
    landing: Option<DropLanding>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let id = handle.panel_id(cx);
    let target = match landing {
        Some(DropLanding {
            node,
            placement: None,
        }) => Some(InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        }),
        Some(DropLanding {
            node,
            placement: Some(placement),
        }) => Some(InsertTarget::Split {
            node,
            placement,
            size: None,
        }),
        None => tab_groups(dock).last().map(|&node| InsertTarget::Split {
            node,
            placement: Placement::Right,
            size: None,
        }),
    };

    let first = tab_groups(dock).first().copied();
    let displaced = match (target, first) {
        (Some(InsertTarget::Tabs { node, .. }), Some(first)) if node == first => None,
        (_, Some(first)) => active_panel_of(dock, first),
        (_, None) => None,
    };

    dock.add_panel_view(handle, DockPlacement::Center, None, window, cx);
    if let Some(target) = target {
        dock.move_panel(id, target, window, cx);
    }

    if let (Some(first), Some(displaced)) = (first, displaced)
        && active_panel_of(dock, first) != Some(displaced)
    {
        dock.select_panel(displaced, window, cx);
    }
}

/// Every tab group in the center tree, in pre-order — left-to-right,
/// top-to-bottom, which is also the order `add_panel_view` picks its first from.
fn tab_groups(dock: &DockArea) -> Vec<NodeId> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    tree.root().walk(&mut |node| {
        if matches!(node.kind(), PaneRef::Tabs { .. }) {
            groups.push(node.id());
        }
    });
    groups
}

/// The panel a tab group is displaying.
fn active_panel_of(dock: &DockArea, node: NodeId) -> Option<PanelId> {
    let tree = dock.layout(DockPlacement::Center)?;
    match tree.find_node(node)?.kind() {
        PaneRef::Tabs { panels, active_ix } => panels.get(active_ix).copied(),
        PaneRef::Split { .. } => None,
    }
}

impl Workspace {
    /// Open the command palette over whatever has the keyboard; the same key
    /// again closes it.
    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
        } else {
            self.palette = Some(Palette::open(window, cx));
            cx.notify();
        }
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take() {
            palette.restore_focus(window, cx);
        }
        cx.notify();
    }

    fn run_palette(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take()
            && let Some(Chosen::LayoutName(name)) = palette.confirm(row, window, cx)
        {
            let _ = self.save_layout_as(&name, cx);
        }
        cx.notify();
    }

    /// Where this window's layout came from, and where named layouts go, so
    /// it can be saved.
    pub fn saving_to(mut self, source: layout::Source, dir: Option<PathBuf>) -> Self {
        self.saving.source = Some(source);
        self.saving.dir = dir;
        self
    }

    /// The arrangement in the dock now, as a layout's root. Floating panes are
    /// not part of it: a layout has no place for them.
    fn current_root(&self, cx: &App) -> Option<layout::Node> {
        let dock = self.dock.read(cx);
        let tree = dock.layout(DockPlacement::Center)?;
        layout_node(dock, tree.root(), &dock.dump(cx).center, cx)
    }

    /// "Save Layout": over the layout this window started from.
    ///
    /// Every save shows how it went, and hands that back too, for a
    /// `termfiles msg` that asked for it.
    fn save_layout(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let path = self
            .saving
            .source
            .as_ref()
            .and_then(|source| source.path.clone());
        match path {
            Some(path) => self.save_to(path, cx),
            None => self.notify(Err("nowhere to save: no config directory".into()), cx),
        }
    }

    /// "Save Layout As": ask for a name, offering the layouts there are.
    fn ask_layout_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .saving
            .dir
            .as_deref()
            .and_then(|dir| layout::list(dir).ok())
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.palette = Some(Palette::ask_layout_name(existing, redraw, window, cx));
        cx.notify();
    }

    fn save_layout_as(&mut self, name: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let path = self
            .saving
            .dir
            .as_deref()
            .ok_or_else(|| "nowhere to save: no config directory".to_string())
            .and_then(|dir| layout::named_path(dir, name));
        match path {
            Ok(path) => self.save_to(path, cx),
            Err(err) => self.notify(Err(err), cx),
        }
    }

    /// Write the arrangement on screen to `path`, keeping everything else
    /// the layout file says. The file there now is what is kept, if it
    /// reads, so edits made to it since the window opened are not lost;
    /// otherwise the layout the window started from.
    ///
    /// After a save, "Save Layout" writes to the same file.
    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Result<String, String> {
        let result = (|| {
            let root = self
                .current_root(cx)
                .ok_or("there is nothing in the window to save")?;
            let started = self
                .saving
                .source
                .as_ref()
                .map(|source| source.text.as_str());
            let on_disk = std::fs::read_to_string(&path).ok();
            let text = on_disk
                .as_deref()
                .and_then(|base| layout::with_root(base, &root).ok())
                .map(Ok)
                .unwrap_or_else(|| layout::with_root(started.unwrap_or(layout::BUILTIN), &root))?;
            layout::write(&path, &text)?;
            Ok::<_, String>(text)
        })();
        match result {
            Ok(text) => {
                let saved = format!("Saved the layout to {}", path.display());
                self.saving.source = Some(layout::Source {
                    path: Some(path),
                    text,
                });
                self.notify(Ok(saved), cx)
            }
            Err(err) => self.notify(Err(format!("Could not save the layout: {err}")), cx),
        }
    }

    /// Show how a save went, for a few seconds, and hand it back.
    fn notify(
        &mut self,
        outcome: Result<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let (text, error) = match outcome.clone() {
            Ok(text) => (text, false),
            Err(text) => {
                log::warn!("{text}");
                (text, true)
            }
        };
        let dismiss = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(NOTICE_SECONDS))
                .await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.saving.notice = None;
                cx.notify();
            });
        });
        self.saving.notice = Some(Notice {
            text: text.into(),
            error,
            _dismiss: dismiss,
        });
        cx.notify();
        outcome
    }

    /// Answer a `termfiles msg` message (see [`crate::ipc`]).
    ///
    /// `action` runs an action as a key bound to it would: from wherever the
    /// keyboard is, so a pane's action acts on the pane that has it. It is
    /// refused, rather than sent off to do nothing, when nothing there
    /// handles it.
    pub fn handle_message(
        &mut self,
        message: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let words: Vec<&str> = message.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["action", name] => {
                let action = cx
                    .build_action(name, None)
                    .map_err(|_| format!("there is no action {name:?} that a message can run"))?;
                let available = match window.focused(cx) {
                    Some(focused) => window.is_action_available_in(action.as_ref(), &focused),
                    None => name.starts_with("workspace::"),
                };
                if !available {
                    return Err(format!("nothing where the keyboard is handles {name} now"));
                }
                window.dispatch_action(action, cx);
                Ok(String::new())
            }
            ["save-layout"] => self.save_layout(cx),
            ["save-layout", name] => self.save_layout_as(name, cx),
            ["close"] => {
                window.remove_window();
                Ok(String::new())
            }
            _ => Err(format!(
                "unknown message {:?}; the messages are `action <name>`, \
                 `save-layout [name]`, `close` and `info`",
                message.join(" ")
            )),
        }
    }

    fn render_notice(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let notice = self.saving.notice.as_ref()?;
        let theme = &Settings::get(cx).theme;
        Some(
            div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .max_w(px(560.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(if notice.error {
                    theme.files_error
                } else {
                    theme.pane_border
                }))
                .bg(rgb(theme.pane_background))
                .text_color(rgb(theme.foreground))
                .child(notice.text.clone()),
        )
    }

    /// The open palette, over everything else, and a backdrop whose click
    /// closes it.
    fn render_palette(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let palette = self.palette.as_ref()?;
        let this = cx.entity().downgrade();
        let confirm = {
            let this = this.clone();
            move |row, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |workspace, cx| workspace.run_palette(row, window, cx));
            }
        };
        let cancel = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |workspace, cx| workspace.close_palette(window, cx));
        };
        let palette = palette.render(&Settings::get(cx).theme, confirm, cancel, cx);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(64.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|workspace, _: &MouseDownEvent, window, cx| {
                        workspace.close_palette(window, cx);
                    }),
                )
                // A click inside the palette is the palette's, not the
                // backdrop's.
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(palette),
                ),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Built eagerly: the panes borrow `cx` while they are made.
        let floating: Vec<_> = self
            .floating
            .iter()
            .map(|pane| floating_pane(pane, cx))
            .collect();
        let palette = self.render_palette(cx);
        let notice = self.render_notice(cx);
        div()
            .key_context(context::WORKSPACE)
            .size_full()
            .on_action(
                cx.listener(|workspace, _: &OpenCommandPalette, window, cx| {
                    workspace.toggle_palette(window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, _: &NewTerminal, window, cx| {
                workspace.open_terminal(None, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &SaveLayout, _window, cx| {
                let _ = workspace.save_layout(cx);
            }))
            .on_action(cx.listener(|workspace, _: &SaveLayoutAs, window, cx| {
                workspace.ask_layout_name(window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &NewFiles, window, cx| {
                workspace.open_files(None, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                    workspace.open_terminal(Some(action.0), window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
                workspace.open_files(Some(action.0), window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &ClosePanel, window, cx| {
                workspace.remove_panel(action.0, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &FloatPanel, window, cx| {
                workspace.float_panel(action.0, window, cx);
            }))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(self.dock.clone())
                    .children(floating)
                    .children(palette)
                    .children(notice),
            )
    }
}

/// One floating pane: a frame at the stored origin, layered over the dock so
/// the panes underneath keep their sizes.
///
/// Its title bar is the drag handle. The pane follows the pointer while it
/// moves; a Shift-release over one of the dock's groups docks it there (see
/// [`Workspace::on_dock_event`]), and any other release leaves it where it was
/// put. The listeners find the pane by id, not by its place in the list, so a
/// pane closed or docked in between can never steer another one.
///
/// `use<>` because the element borrows nothing from `cx`; without it the
/// result would capture `cx`'s lifetime and could not be collected.
fn floating_pane(pane: &FloatingPane, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let id = pane.id();
    let view = pane.handle.view();
    let title = match view.clone().downcast::<TerminalPanel>() {
        Ok(terminal) => terminal.read(cx).label(cx),
        Err(_) => "files".to_string(),
    };
    let theme = Settings::get(cx).theme.clone();
    div()
        .id(("floating-pane", id))
        .absolute()
        .left(pane.origin.x)
        .top(pane.origin.y)
        .w(px(720.0))
        .h(px(480.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme.pane_border))
        .bg(rgb(theme.pane_background))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::rgba(0x00000080).into(),
            offset: gpui::point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(
            div()
                .id(("floating-title", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(px(28.0))
                .px_2()
                .bg(rgb(theme.title_background))
                .cursor_move()
                .debug_selector(|| "floating-title".to_string())
                // It has to be an `AnyDrag`, not the bare struct: the dock's
                // drag handlers gate on the dragged value's type and skip any
                // other without a word.
                .on_drag(AnyDrag::new(FloatingDrag { panel: id }), |_, _, _, cx| {
                    cx.new(|_| Empty)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |workspace, event: &MouseDownEvent, _window, _cx| {
                        // Subtracted from every move so the pane tracks the
                        // pointer instead of snapping its corner to it.
                        if let Some(pane) = workspace.floating_mut(id) {
                            pane.grab = Some(event.position - pane.origin);
                        }
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme.title_text))
                        .child(title),
                )
                .child(floating_title_suffix(id, &theme)),
        )
        .on_drag_move(cx.listener(
            move |workspace, event: &DragMoveEvent<AnyDrag>, _window, cx| {
                if let Some(pane) = workspace.floating_mut(id)
                    && let Some(grab) = pane.grab
                {
                    pane.origin = event.event.position - grab;
                    cx.notify();
                }
            },
        ))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |workspace, _event: &MouseUpEvent, _window, cx| {
                if let Some(pane) = workspace.floating_mut(id) {
                    pane.grab = None;
                    cx.notify();
                }
            }),
        )
        .child(div().flex_1().min_h_0().child(view))
}

#[cfg(test)]
mod tests {
    use super::{
        ClosePanel, DropLanding, FilesPanel, FloatPanel, FloatingPane, HOST_DRAG_SESSION, Saving,
        TerminalPanel, Workspace, active_panel_of, dock_area, docked_title_suffix,
        drop_indicator_visible, floating_title_suffix, grid_for, insert_panel, shell_label,
        tab_groups,
    };
    use crate::actions::terminal::{Copy, SelectAll};
    use crate::settings::Theme;
    use gpui::{
        App, AppContext, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
        InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Render, Styled,
        TestAppContext, VisualTestContext, Window, div, px, size,
    };
    use gpui_kit::base::Placement;
    use gpui_kit::component::dock::{
        BasePanel, DockArea, DockLayout, DockPlacement, NodeId, PaneRef, Panel as ComponentPanel,
        PanelEvent, PanelId, panel_handle,
    };
    use std::path::PathBuf;
    use termfiles_terminal::metrics::CellMetrics;

    /// Set the app up the way it starts: gpui-kit's globals (its chrome reads
    /// them while it lays itself out, and the draw panics without them) and
    /// the built-in keymap, so a simulated keystroke resolves as a real one.
    fn init_kit(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            crate::keymap::install(cx);
        });
    }

    /// A tab shows the program's own name, not the path it was found at.
    #[test]
    fn a_shell_is_labelled_by_its_program_name() {
        assert_eq!(shell_label("/bin/bash"), "bash");
        assert_eq!(shell_label("/run/current-system/sw/bin/fish"), "fish");
        // A bare name has no directory to strip, and no name to fall back to.
        assert_eq!(shell_label("bash"), "bash");
        assert_eq!(shell_label("/"), "/");
    }

    /// A cell grid derived from an area is the floor of the area over the cell
    /// size, and never zero: the child is asked for at least one cell even in a
    /// pane narrower than one.
    #[test]
    fn the_grid_is_the_area_over_the_cell() {
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(16.0),
        };
        let grid = grid_for(
            &metrics,
            gpui::Bounds {
                origin: gpui::Point::default(),
                size: size(px(800.0), px(400.0)),
            },
        );
        assert_eq!((grid.cols, grid.rows), (100, 25));
    }

    /// A partial cell is not a cell: the emulator would draw past the pane if the
    /// remainder were kept.
    #[test]
    fn a_partial_cell_is_dropped() {
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(16.0),
        };
        let grid = grid_for(
            &metrics,
            gpui::Bounds {
                origin: gpui::Point::default(),
                size: size(px(805.0), px(407.0)),
            },
        );
        assert_eq!((grid.cols, grid.rows), (100, 25));
    }

    /// The pixel cell the PTY is told is whole pixels, so the child's own idea
    /// of the pane matches the one it is painted into.
    #[test]
    fn the_cell_size_is_whole_pixels() {
        let metrics = CellMetrics {
            advance: px(8.4),
            line_height: px(15.6),
        };
        let grid = grid_for(&metrics, gpui::Bounds::default());
        assert_eq!((grid.cell_width, grid.cell_height), (8, 16));
    }

    /// The drop area appears for a floating drag only while Shift is held, and
    /// for a tab being rearranged regardless.
    ///
    /// The area is painted by the dock, so the rule is stated here on the two
    /// facts a renderer is handed — the drag session and the modifiers — rather
    /// than on the indicator the dock builds.
    #[test]
    fn the_drop_area_is_gated_on_shift_for_a_host_drag() {
        assert!(!drop_indicator_visible(HOST_DRAG_SESSION, false));
        assert!(drop_indicator_visible(HOST_DRAG_SESSION, true));
        // A tab's own drag is numbered from 1, and its area is never gated: the
        // gesture never asked for a modifier.
        assert!(drop_indicator_visible(1, false));
        assert!(drop_indicator_visible(7, false));
    }

    /// The actions a title-bar button can carry, as the label a probe records.
    const CLOSE: &str = "close";
    const FLOAT: &str = "float";

    /// A view that stands in for the workspace: it draws one pane's title
    /// buttons and records which action arrived, and for which pane.
    ///
    /// `label` is the id the buttons carry; it is the probe's own entity id, so
    /// a correct dispatch comes back with exactly that.
    struct Probe {
        seen: std::rc::Rc<std::cell::Cell<Option<(&'static str, EntityId)>>>,
        focus: FocusHandle,
        docked: bool,
        label: EntityId,
    }

    impl Render for Probe {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let _ = cx;
            let suffix: gpui::AnyElement = if self.docked {
                docked_title_suffix(self.label, &Theme::default()).into_any_element()
            } else {
                floating_title_suffix(self.label, &Theme::default()).into_any_element()
            };
            let seen_close = self.seen.clone();
            let seen_float = self.seen.clone();
            div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(
                    cx.listener(move |_probe, action: &ClosePanel, _window, _cx| {
                        seen_close.set(Some((CLOSE, action.0)));
                    }),
                )
                .on_action(
                    cx.listener(move |_probe, action: &FloatPanel, _window, _cx| {
                        seen_float.set(Some((FLOAT, action.0)));
                    }),
                )
                .child(suffix)
        }
    }

    /// Click the named button on a docked or floating title bar, and assert the
    /// action that reaches the workspace.
    ///
    /// The buttons dispatch through the *window*, not the context: `cx` reaches
    /// the active window with `WindowHandle::update`, which is refused while the
    /// click that would make the call is still being dispatched — the failure
    /// logs a bare `window not found` and nothing happens. A simulated click on
    /// the real button is what covers that, and the assertion on the id covers
    /// the action arriving for the right pane.
    fn clicking_a_title_button_dispatches(
        cx: &mut TestAppContext,
        selector: &'static str,
        docked: bool,
        expected: &'static str,
    ) {
        let seen = std::rc::Rc::new(std::cell::Cell::new(None));
        // The `+` button is gpui-component chrome and reads that crate's
        // globals while it lays itself out, so a test app has to install them
        // the way the app does at startup or the draw panics.
        init_kit(cx);
        let (view, cx) = cx.add_window_view({
            let seen = seen.clone();
            move |window, cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let label = cx.entity_id();
                Probe {
                    seen,
                    focus,
                    docked,
                    label,
                }
            }
        });
        cx.run_until_parked();

        let button = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the pane drew its {selector} button"));
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        assert_eq!(
            seen.get(),
            Some((expected, view.entity_id())),
            "{selector} must ask the workspace to {expected} the pane it was drawn on"
        );
    }

    /// A docked pane's ⇱ asks to float it.
    #[gpui::test]
    fn clicking_float_asks_to_float_the_pane(cx: &mut TestAppContext) {
        clicking_a_title_button_dispatches(cx, "title-button-⇱", true, FLOAT);
    }

    /// A docked pane's × asks to close it.
    #[gpui::test]
    fn clicking_close_asks_to_close_the_pane(cx: &mut TestAppContext) {
        clicking_a_title_button_dispatches(cx, "title-button-×", true, CLOSE);
    }

    /// A floating pane has no dock button: it goes back by being dragged, so
    /// its title bar carries only the ×.
    #[gpui::test]
    fn a_floating_pane_offers_only_close(cx: &mut TestAppContext) {
        init_kit(cx);
        let (_view, cx) = cx.add_window_view(|window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let label = cx.entity_id();
            Probe {
                seen: std::rc::Rc::new(std::cell::Cell::new(None)),
                focus,
                docked: false,
                label,
            }
        });
        cx.run_until_parked();

        assert!(
            cx.debug_bounds("title-button-×").is_some(),
            "a floating pane can still be closed"
        );
        assert!(
            cx.debug_bounds("title-button-⇲").is_none(),
            "and has no button to dock it back — that is the drag's job"
        );
    }

    // ---- opening a tab must not switch a group the user did not touch ----

    /// A stand-in pane: enough of a panel for the dock to register, name and
    /// focus, with a display name so a test can tell them apart.
    struct Stub {
        name: &'static str,
        focus: FocusHandle,
    }

    impl Stub {
        fn new(name: &'static str, cx: &mut Context<Self>) -> Self {
            Self {
                name,
                focus: cx.focus_handle(),
            }
        }
    }

    impl EventEmitter<PanelEvent> for Stub {}

    impl Focusable for Stub {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for Stub {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl ComponentPanel for Stub {}

    impl Render for Stub {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().child(self.name)
        }
    }

    /// A window root that just shows a dock — the smallest `Render` view that
    /// can host one, so a test can drive the real `DockArea` in a real window.
    struct DockHost {
        dock: Entity<DockArea>,
    }

    impl Render for DockHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.dock.clone()
        }
    }

    /// Which tab each group in the center tree is displaying, left to right.
    ///
    /// Read straight out of the layout, because that is what the bug moved and
    /// it is invisible in the group that was used — only the untouched group
    /// shows it.
    fn displayed_tabs(dock: &DockArea, cx: &App) -> Vec<Option<&'static str>> {
        let Some(tree) = dock.layout(DockPlacement::Center) else {
            return Vec::new();
        };
        let mut groups = Vec::new();
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, active_ix } = node.kind() {
                let active = panels
                    .get(active_ix)
                    .and_then(|panel| dock.panel(*panel))
                    .and_then(|view| view.view().downcast::<Stub>().ok())
                    .map(|stub| stub.read(cx).name);
                groups.push(active);
            }
        });
        groups
    }

    /// How many tabs each group holds, in tree order.
    ///
    /// The measure a drop is judged by: a merge grows one group's count, and a
    /// split adds a group. Counting is insensitive to the pane kinds the tests
    /// use, unlike naming a group's panel.
    fn group_sizes(dock: &DockArea) -> Vec<usize> {
        let Some(tree) = dock.layout(DockPlacement::Center) else {
            return Vec::new();
        };
        let mut counts = Vec::new();
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind() {
                counts.push(panels.len());
            }
        });
        counts
    }

    /// The tab group whose first panel is the stub named `name`.
    ///
    /// A drop's destination is a node, and a test has to name the one it means
    /// to check — the group holding the pane that was dropped on.
    fn group_of_named(dock: &DockArea, name: &'static str, cx: &App) -> Option<NodeId> {
        let tree = dock.layout(DockPlacement::Center)?;
        let mut found = None;
        tree.root().walk(&mut |node| {
            if found.is_none()
                && let PaneRef::Tabs { panels, .. } = node.kind()
                && let Some(stub) = panels
                    .first()
                    .and_then(|panel| dock.panel(*panel))
                    .and_then(|view| view.view().downcast::<Stub>().ok())
                && stub.read(cx).name == name
            {
                found = Some(node.id());
            }
        });
        found
    }

    /// Adding a tab to one group leaves every other group on the tab it showed.
    ///
    /// The regression this guards is invisible in the group that was used, and
    /// it needs that group to be showing something other than its *last* tab.
    /// `add_panel_view` inserts into the first group with `activate: true`
    /// before the panel is moved to where it was asked for; the move takes the
    /// panel back out but leaves the index where the insert put it, and only
    /// then does normalization clamp it. With one tab the clamp lands on the
    /// same tab and nothing shows; with two, the group the user was not touching
    /// flips to its second tab.
    #[gpui::test]
    fn opening_a_tab_elsewhere_leaves_the_other_group_displayed(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("tab-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
        cx.run_until_parked();

        // Left group: two tabs, showing the first. Right group: one tab.
        let (_first, _second, right) = cx.update(|window, cx| {
            let first = cx.new(|cx| Stub::new("first", cx));
            let second = cx.new(|cx| Stub::new("second", cx));
            let right = cx.new(|cx| Stub::new("right", cx));
            let layout = DockLayout::h_split()
                .child(
                    DockLayout::tabs()
                        .panel_view(panel_handle(first.clone()), cx)
                        .panel_view(panel_handle(second.clone()), cx),
                    None,
                )
                .child(
                    DockLayout::tabs().panel_view(panel_handle(right.clone()), cx),
                    None,
                );
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            (first, second, right)
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
            vec![Some("first"), Some("right")],
            "each group starts on its own first tab"
        );

        // Add a tab to the *right* group, then look at the left one again.
        cx.update(|window, cx| {
            let right_group = dock
                .read(cx)
                .layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(PanelId::from(right.entity_id())))
                .expect("the right pane's group");
            let third = cx.new(|cx| Stub::new("third", cx));
            dock.update(cx, |dock, cx| {
                insert_panel(
                    dock,
                    panel_handle(third),
                    Some(DropLanding {
                        node: right_group,
                        placement: None,
                    }),
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
            vec![Some("first"), Some("third")],
            "the group the tab was added to shows it, and the other keeps its own"
        );
    }

    // ---- dropping a floating pane back into the dock ----

    /// A landing with no edge merges the pane into that group as a tab.
    ///
    /// This is the plain case of dropping onto a pane that is already docked,
    /// and it must land in *that* group: the dock reports the node, and a merge
    /// that ignored it would fall back to the last group instead.
    #[gpui::test]
    fn a_drop_onto_a_group_lands_in_it(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("drop-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
        cx.run_until_parked();

        // Two groups, so "the group the drop named" is distinguishable from
        // "the last one".
        cx.update(|window, cx| {
            let left = cx.new(|cx| Stub::new("left", cx));
            let right = cx.new(|cx| Stub::new("right", cx));
            let layout = DockLayout::h_split()
                .child(
                    DockLayout::tabs().panel_view(panel_handle(left.clone()), cx),
                    None,
                )
                .child(
                    DockLayout::tabs().panel_view(panel_handle(right.clone()), cx),
                    None,
                );
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        });
        cx.run_until_parked();

        cx.update(|window, cx| {
            let left_group =
                group_of_named(dock.read(cx), "left", cx).expect("the left pane's group");

            let dropped = cx.new(|cx| Stub::new("dropped", cx));
            dock.update(cx, |dock, cx| {
                insert_panel(
                    dock,
                    panel_handle(dropped),
                    Some(DropLanding {
                        node: left_group,
                        placement: None,
                    }),
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        // The left group now holds two tabs and shows the pane that was dropped
        // into it; the right group is untouched and no third group appeared.
        assert_eq!(
            cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
            vec![Some("dropped"), Some("right")],
            "the drop is displayed in the group it landed on, and the other keeps its own"
        );
        let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
        assert_eq!(
            tab_counts,
            vec![2, 1],
            "the pane joined the named group rather than opening a new one"
        );
    }

    /// A landing on an edge splits a *new* group off in that direction.
    #[gpui::test]
    fn a_drop_on_an_edge_splits_a_new_group(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("drop-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
        cx.run_until_parked();

        cx.update(|window, cx| {
            let only = cx.new(|cx| Stub::new("only", cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(only.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        });
        cx.run_until_parked();

        cx.update(|window, cx| {
            let node = tab_groups(dock.read(cx))
                .first()
                .copied()
                .expect("the only group");

            let dropped = cx.new(|cx| Stub::new("dropped", cx));
            dock.update(cx, |dock, cx| {
                insert_panel(
                    dock,
                    panel_handle(dropped),
                    Some(DropLanding {
                        node,
                        placement: Some(Placement::Right),
                    }),
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
        assert_eq!(
            tab_counts,
            vec![1, 1],
            "an edge drop makes a second group rather than another tab"
        );
    }

    /// An edge drop elsewhere leaves the first group on the tab it showed.
    ///
    /// The same stray activation `add_panel_view` makes for a new tab applies
    /// to a split too, so a drop onto the right group's edge must not flip the
    /// left group to its second tab.
    #[gpui::test]
    fn an_edge_drop_elsewhere_leaves_the_first_group_displayed(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("edge-drop-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
        cx.run_until_parked();

        cx.update(|window, cx| {
            let first = cx.new(|cx| Stub::new("first", cx));
            let second = cx.new(|cx| Stub::new("second", cx));
            let right = cx.new(|cx| Stub::new("right", cx));
            let layout = DockLayout::h_split()
                .child(
                    DockLayout::tabs()
                        .panel_view(panel_handle(first), cx)
                        .panel_view(panel_handle(second), cx),
                    None,
                )
                .child(DockLayout::tabs().panel_view(panel_handle(right), cx), None);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        });
        cx.run_until_parked();

        cx.update(|window, cx| {
            let node = group_of_named(dock.read(cx), "right", cx).expect("the right group");
            let dropped = cx.new(|cx| Stub::new("dropped", cx));
            dock.update(cx, |dock, cx| {
                insert_panel(
                    dock,
                    panel_handle(dropped),
                    Some(DropLanding {
                        node,
                        placement: Some(Placement::Bottom),
                    }),
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
            vec![Some("first"), Some("right"), Some("dropped")],
            "the untouched group keeps its tab, and the drop gets a group of its own"
        );
    }

    // ---- a floating pane is closed by dropping it from the floating list ----

    /// Closing a floating pane drops it, and does not go looking for it in the dock.
    ///
    /// The pane was removed from the dock when it floated, so a close that only
    /// consults `dock.panel(id)` finds nothing and silently does nothing — the ×
    /// on a floating pane did not work at all. A docked pane is kept alongside so
    /// that the window survives the close and there is something left to assert.
    #[gpui::test]
    fn closing_a_floating_pane_removes_it(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("float-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

        let (workspace, floating) = cx.update(|window, cx| {
            let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            let workspace = cx.new(|_cx| Workspace {
                palette: None,
                saving: Saving::default(),
                dock: dock.clone(),
                files: docked.downgrade(),
                floating: vec![FloatingPane {
                    handle: panel_handle(floating.clone()),
                    origin: gpui::Point::new(px(0.0), px(0.0)),
                    grab: None,
                }],
            });
            window.refresh();
            (workspace, floating.entity_id())
        });
        cx.run_until_parked();

        // Precondition: one pane afloat over a dock that still holds the other.
        cx.update(|_window, cx| {
            assert_eq!(workspace.read(cx).floating.len(), 1);
            assert!(
                !workspace
                    .read(cx)
                    .dock
                    .read(cx)
                    .is_empty(DockPlacement::Center, cx),
                "the docked pane must still be there for the window to live on"
            );
        });

        // Close it the way the × button does.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.remove_panel(floating, window, cx)
            });
        });
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| workspace.read(cx).floating.len()),
            0,
            "the × on a floating pane drops it from the floating list"
        );
        assert!(
            !cx.update(|_window, cx| workspace
                .read(cx)
                .dock
                .read(cx)
                .is_empty(DockPlacement::Center, cx)),
            "and the docked pane it floated over is untouched"
        );
    }

    /// Floating the last docked pane leaves the window up.
    ///
    /// The dock's own layout event fires with the dock empty, and a lifecycle
    /// rule that looks at the dock alone closes the window right there — before
    /// the panel was even pushed onto the floating list, so it took a pane the
    /// user had just popped out down with it.
    #[gpui::test]
    fn floating_the_last_docked_pane_keeps_the_window(cx: &mut TestAppContext) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("float-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

        let workspace = cx.update(|window, cx| {
            let only = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(only.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            cx.new(|_cx| Workspace {
                palette: None,
                saving: Saving::default(),
                dock: dock.clone(),
                files: only.downgrade(),
                floating: Vec::new(),
            })
        });
        cx.run_until_parked();

        // Float the only pane that is docked: the dock empties.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                let only = workspace.files.entity_id();
                workspace.float_panel(only, window, cx)
            });
        });
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| workspace.read(cx).floating.len()),
            1,
            "the pane floated, so the window must still be alive to draw it"
        );
        assert!(
            cx.update(|_window, cx| workspace
                .read(cx)
                .dock
                .read(cx)
                .is_empty(DockPlacement::Center, cx)),
            "and the dock is now empty, which is the state that used to close the window"
        );
    }

    // ---- docking a floating pane where the drop named ----

    /// The whole gesture, driven through the real pointer.
    ///
    /// Every other drop test hands `dock_panel` a landing that was decided for
    /// it, which is exactly the part a real drag has to get right: the title
    /// bar's payload has to reach the dock, the dock has to resolve a drop
    /// target under the pointer, and the release has to carry it back. So this
    /// one simulates the pointer — down on the floating title bar, moves across
    /// the dock, up over a group — and asserts the pane ends up in the dock.
    /// If the wiring is wrong the pane is still floating at the end.
    ///
    /// Shift is held from the press on, because docking asks for it; the
    /// sibling test below covers the release that does not.
    #[gpui::test]
    fn dragging_a_floating_title_bar_docks_the_pane(cx: &mut TestAppContext) {
        let (workspace, cx) = floating_over_dock(cx);

        let viewport = cx.update(|window, _| window.viewport_size());
        let title = cx
            .debug_bounds("floating-title")
            .expect("the floating pane drew its title bar");
        assert!(
            title.size.width > px(100.0),
            "the title bar spans the floating pane, not a collapsed strip: {title:?}"
        );

        // Drop into the left group — the one the docked pane fills — at a point
        // well away from its edges so the landing is a merge, not a split.
        let target = gpui::Point::new(px(180.0), viewport.height * 0.5);
        let grab = gpui::Point::new(title.origin.x + px(60.0), title.origin.y + px(14.0));

        drag_and_release(cx, grab, target, Modifiers::shift());

        assert!(
            cx.update(|_window, cx| workspace.read(cx).floating.is_empty()),
            "releasing the drag over the dock put the pane back into it"
        );
        let tab_counts = cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx)));
        assert_eq!(
            tab_counts,
            vec![2, 1],
            "and it merged into the group it was dropped on"
        );
    }

    /// The same gesture with no Shift: the pane moves and stays afloat.
    ///
    /// Docking is the deliberate act, so a plain release over the dock must
    /// leave the pane where it was put. The dock still reports the drop — the
    /// modifier decides what the workspace does with that report — and since
    /// the drop area is only shown for a Shift-held drag, nothing promised the
    /// pane would land at all.
    #[gpui::test]
    fn releasing_a_floating_drag_without_shift_leaves_it_floating(cx: &mut TestAppContext) {
        let (workspace, cx) = floating_over_dock(cx);

        let viewport = cx.update(|window, _| window.viewport_size());
        let title = cx
            .debug_bounds("floating-title")
            .expect("the floating pane drew its title bar");
        let target = gpui::Point::new(px(180.0), viewport.height * 0.5);
        let grab = gpui::Point::new(title.origin.x + px(60.0), title.origin.y + px(14.0));

        drag_and_release(cx, grab, target, Modifiers::none());

        assert_eq!(
            cx.update(|_window, cx| workspace.read(cx).floating.len()),
            1,
            "a release with no Shift is a move, not a dock"
        );
        let tab_counts = cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx)));
        assert_eq!(
            tab_counts,
            vec![1, 1],
            "and the dock is untouched: neither group gained a tab"
        );
    }

    /// A workspace with two docked groups and a floating pane over them.
    ///
    /// Both drop tests want the same screen — a group to aim at, and a pane
    /// that a drag can carry — so the fixture is shared and each test supplies
    /// only the gesture and its assertion.
    fn floating_over_dock(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
        init_kit(cx);

        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("drag-dock-test", window, cx);
            let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let other = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            dock.update(cx, |dock, cx| {
                let layout = DockLayout::h_split()
                    .child(
                        DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx),
                        Some(px(360.0)),
                    )
                    .child(
                        DockLayout::tabs().panel_view(panel_handle(other.clone()), cx),
                        None,
                    );
                dock.set_center(layout, window, cx);
            });
            Workspace {
                palette: None,
                saving: Saving::default(),
                dock,
                files: docked.downgrade(),
                floating: vec![FloatingPane {
                    handle: panel_handle(floating.clone()),
                    origin: gpui::Point::new(px(64.0), px(64.0)),
                    grab: None,
                }],
            }
        });
        // The subscription is the app's, so the drag has to travel the app's
        // wiring; without this the test would report a failure the app lacks.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.watch_dock(window, cx));
        });
        cx.run_until_parked();
        (workspace, cx)
    }

    /// Press on `from`, drag across to `to`, release there, all with the same
    /// modifiers.
    ///
    /// The moves are stepped because the drag starts on the second one: the
    /// first only records that the pointer left the press. The modifiers ride
    /// on every event, including the release — that is the one the drop reads.
    fn drag_and_release(
        cx: &mut VisualTestContext,
        from: gpui::Point<gpui::Pixels>,
        to: gpui::Point<gpui::Pixels>,
        modifiers: Modifiers,
    ) {
        cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
        cx.run_until_parked();
        for step in 1..=6 {
            let t = step as f32 / 6.0;
            let at = gpui::Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            cx.simulate_mouse_move(at, Some(MouseButton::Left), modifiers);
            cx.run_until_parked();
        }
        cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        cx.run_until_parked();
    }

    /// A drop docks the pane it named, and leaves the floating list.
    ///
    /// This is the last hop of the gesture: the dock's `DragDrop` has already
    /// been turned into a [`DropLanding`] by the time it gets here, and what is
    /// left to get wrong is which pane leaves the floating list and where it
    /// lands. A simulated pointer cannot reach this — the dock's drop event
    /// comes from hovering hitboxes a synthetic drag never crosses — so the
    /// landing is handed to `dock_panel` directly, which is the call the event
    /// handler makes.
    #[gpui::test]
    fn a_docked_pane_leaves_the_floating_list_and_lands_in_the_named_group(
        cx: &mut TestAppContext,
    ) {
        init_kit(cx);
        let (host, cx) = cx.add_window_view(|window, cx| {
            let dock = dock_area("dock-panel-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

        let (docked, floating) = cx.update(|window, cx| {
            let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            (docked, floating)
        });
        cx.run_until_parked();

        let node = cx.update(|_window, cx| {
            tab_groups(dock.read(cx))
                .first()
                .copied()
                .expect("the docked pane's group")
        });

        let workspace = cx.update(|window, cx| {
            let workspace = cx.new(|_cx| Workspace {
                palette: None,
                saving: Saving::default(),
                dock: dock.clone(),
                files: docked.downgrade(),
                floating: vec![FloatingPane {
                    handle: panel_handle(floating.clone()),
                    origin: gpui::Point::new(px(0.0), px(0.0)),
                    grab: None,
                }],
            });
            window.refresh();
            workspace
        });
        cx.run_until_parked();

        // A landing that names a pane which is not afloat is ignored: it must
        // not quietly dock whichever pane happens to be there.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.dock_panel(
                    gpui::EntityId::default(),
                    DropLanding {
                        node,
                        placement: None,
                    },
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_window, cx| workspace.read(cx).floating.len()),
            1,
            "a drop naming a pane that is not floating leaves it floating"
        );

        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.dock_panel(
                    floating.entity_id(),
                    DropLanding {
                        node,
                        placement: None,
                    },
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        assert!(
            cx.update(|_window, cx| workspace.read(cx).floating.is_empty()),
            "the docked pane left the floating list"
        );
        assert_eq!(
            cx.update(|_window, cx| {
                let dock = dock.read(cx);
                tab_groups(dock)
                    .into_iter()
                    .filter_map(|node| active_panel_of(dock, node))
                    .collect::<Vec<_>>()
            }),
            vec![PanelId::from(floating.entity_id())],
            "and it is now the group's displayed tab, merged in beside the docked pane"
        );
        let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
        assert_eq!(
            tab_counts,
            vec![2],
            "it merged into the named group rather than opening a new one"
        );
    }

    // ---- selecting a terminal's text and copying it ----

    /// A terminal panel in its own window, showing `text`.
    ///
    /// The child is `cat`, which waits quietly; the text is fed straight into
    /// the emulator, since the read loop that would carry real output is not
    /// started under the test scheduler.
    fn terminal_showing<'a>(
        cx: &'a mut TestAppContext,
        text: &'static [u8],
    ) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
        init_kit(cx);
        let (panel, cx) = cx.add_window_view(|window, cx| {
            TerminalPanel::new("/bin/sh", &["-c".into(), "cat".into()], None, window, cx)
                .expect("spawn cat")
        });
        cx.update(|_window, cx| {
            panel.update(cx, |panel, cx| {
                panel.terminal.update(cx, |terminal, _| terminal.feed(text));
                cx.notify();
            });
        });
        cx.run_until_parked();
        (panel, cx)
    }

    /// The window point a fraction of the way into a cell of the first row.
    fn cell_point(
        panel: &Entity<TerminalPanel>,
        col: f32,
        cx: &mut VisualTestContext,
    ) -> gpui::Point<gpui::Pixels> {
        cx.update(|_window, cx| {
            let panel = panel.read(cx);
            let area = panel.area.get().expect("the grid was laid out");
            gpui::Point::new(
                area.origin.x + panel.metrics.advance * col,
                area.origin.y + panel.metrics.line_height * 0.5,
            )
        })
    }

    /// The whole gesture through the real pointer: a drag across a word, then
    /// Ctrl+Shift+C's action, puts exactly that word on the clipboard.
    ///
    /// This is what covers the seam the emulator's own tests cannot: turning a
    /// window position into the right cell, the handlers being on the panel,
    /// and the copy action reaching the focused terminal.
    #[gpui::test]
    fn dragging_over_a_terminal_and_copying_puts_the_text_on_the_clipboard(
        cx: &mut TestAppContext,
    ) {
        let (panel, cx) = terminal_showing(cx, b"hello world");
        let from = cell_point(&panel, 6.1, cx);
        let to = cell_point(&panel, 10.9, cx);

        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.dispatch_action(Copy);
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("world".to_string()),
        );
    }

    /// With nothing selected, a copy leaves the clipboard as it was rather than
    /// emptying it.
    #[gpui::test]
    fn copying_with_nothing_selected_keeps_the_clipboard(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"hello world");
        cx.update(|_window, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".into()));
        });

        // A plain click: focuses the terminal, selects nothing.
        let at = cell_point(&panel, 2.5, cx);
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.dispatch_action(Copy);
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("kept".to_string()),
        );
    }

    // ---- reporting the mouse to a child that asked for it ----

    /// Normal mouse tracking with SGR reports, the way vim or htop asks.
    const TRACK_MOUSE: &[u8] = b"\x1b[?1000h\x1b[?1006h";

    /// Wait for `needle` on the panel's screen, pumping the child's output by
    /// hand: the read loop is not running under the test scheduler.
    ///
    /// The child is `cat` in a canonical-mode tty, so whatever reached it is
    /// echoed back — an escape shows as `^[` — which is the evidence that a
    /// report was really written to the child.
    fn wait_for_screen(
        panel: &Entity<TerminalPanel>,
        needle: &str,
        cx: &mut VisualTestContext,
    ) -> Result<String, String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let text = cx.update(|_window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.terminal.update(cx, |terminal, _| {
                        terminal.pump();
                        let screen = terminal.screen();
                        let screen = screen.lock().expect("screen lock");
                        (0..screen.rows)
                            .map(|row| {
                                screen
                                    .row(row)
                                    .iter()
                                    .map(|cell| cell.text_or_space())
                                    .collect::<String>()
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                })
            });
            if text.contains(needle) {
                return Ok(text);
            }
            if std::time::Instant::now() >= deadline {
                return Err(text);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn selected_text(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_window, cx| panel.read(cx).terminal.read(cx).selected_text())
    }

    /// With the child tracking the mouse, a click goes to it as a press and a
    /// release, and selects nothing.
    #[gpui::test]
    fn a_click_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
        let at = cell_point(&panel, 2.5, cx);

        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        // Column 3, row 1, as 1-based cells; `M` is the press, `m` the release.
        let screen = wait_for_screen(&panel, "^[[<0;3;1M^[[<0;3;1m", cx)
            .unwrap_or_else(|screen| panic!("the click never reached the child:\n{screen}"));
        assert!(!screen.is_empty());
        assert_eq!(
            selected_text(&panel, cx),
            None,
            "a reported click selects nothing"
        );
    }

    /// The wheel goes to a tracking child as button 4/5 presses, instead of
    /// scrolling the scrollback.
    #[gpui::test]
    fn the_wheel_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
        let at = cell_point(&panel, 0.5, cx);

        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, 1.0)),
            ..Default::default()
        });
        cx.run_until_parked();

        wait_for_screen(&panel, "^[[<64;1;1M", cx)
            .unwrap_or_else(|screen| panic!("the wheel never reached the child:\n{screen}"));
    }

    /// Shift keeps the mouse for the terminal: a Shift-drag selects text even
    /// while the child tracks the mouse, and nothing is reported.
    #[gpui::test]
    fn shift_selects_in_spite_of_a_tracking_child(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"\x1b[?1000h\x1b[?1006hhello world");
        let from = cell_point(&panel, 6.1, cx);
        let to = cell_point(&panel, 10.9, cx);

        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::shift());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::shift());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::shift());
        cx.run_until_parked();

        assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));
        assert!(
            wait_for_screen(&panel, "^[[<", cx).is_err(),
            "a Shift gesture is not reported to the child"
        );
    }

    // ---- the terminal's context menu ----

    fn terminal_has_focus(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
    }

    /// A right click opens the menu, and its items act on this terminal.
    ///
    /// The menu's items have no selector to click, so it is driven the way a
    /// keyboard user would: it takes the focus when it opens, Up wraps to its
    /// last item, Select All, and Enter runs it — which can only select the
    /// terminal's text if the menu dispatched to the terminal it was opened on.
    #[gpui::test]
    fn a_right_click_opens_a_menu_that_acts_on_the_terminal(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"hello world");
        let at = cell_point(&panel, 2.5, cx);

        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert!(
            !terminal_has_focus(&panel, cx),
            "the menu opened and took the keyboard"
        );

        cx.simulate_keystrokes("up enter");
        cx.run_until_parked();

        assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello world"));
        assert!(
            terminal_has_focus(&panel, cx),
            "the keyboard goes back to the terminal once the menu is done"
        );
    }

    /// While the child tracks the mouse the right button is its, so a right
    /// click is reported and no menu opens.
    #[gpui::test]
    fn a_right_click_goes_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
        let at = cell_point(&panel, 2.5, cx);

        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();

        // Button 2 is the right one.
        wait_for_screen(&panel, "^[[<2;3;1M^[[<2;3;1m", cx)
            .unwrap_or_else(|screen| panic!("the right click never reached the child:\n{screen}"));
        assert!(terminal_has_focus(&panel, cx), "and no menu took the focus");
    }

    /// Select All's binding selects the whole terminal, and the selection is
    /// what a copy then takes.
    #[gpui::test]
    fn select_all_then_copy_copies_everything(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"first\r\nsecond");
        // Focus the terminal, as a click on it does.
        let at = cell_point(&panel, 0.5, cx);
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Copy);
        cx.run_until_parked();

        assert_eq!(
            cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("first\nsecond".to_string()),
        );
    }

    mod keymap {
        //! The keymap's contexts, through real keystrokes: a binding fires in
        //! the pane whose context it names, and nowhere else.

        use super::*;
        use termfiles_files::{Entry, Kind};

        fn entry(name: &str) -> Entry {
            Entry {
                name: name.to_string(),
                path: PathBuf::from("/").join(name),
                kind: Kind::File,
                len: 0,
                ok: true,
            }
        }

        /// A file pane, focused, listing `names` under `/`.
        fn files_showing<'a>(
            cx: &'a mut TestAppContext,
            names: &[&str],
        ) -> (Entity<FilesPanel>, &'a mut VisualTestContext) {
            init_kit(cx);
            let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
            let (panel, cx) = cx.add_window_view(|window, cx| {
                let panel = FilesPanel::new(PathBuf::from("/"), cx);
                panel.files.update(cx, |files, _| {
                    files.set_listing(&PathBuf::from("/"), Ok(entries))
                });
                panel.focus.focus(window, cx);
                panel
            });
            cx.run_until_parked();
            (panel, cx)
        }

        fn selected_name(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<String> {
            cx.update(|_window, cx| {
                panel
                    .read(cx)
                    .files
                    .read(cx)
                    .selected_entry()
                    .map(|entry| entry.name.clone())
            })
        }

        /// The file pane's keys are bindings now, in its own context.
        #[gpui::test]
        fn the_arrow_keys_move_the_file_selection(cx: &mut TestAppContext) {
            let (panel, cx) = files_showing(cx, &["a", "b", "c"]);
            assert_eq!(selected_name(&panel, cx).as_deref(), Some("a"));

            cx.simulate_keystrokes("down down");
            assert_eq!(selected_name(&panel, cx).as_deref(), Some("c"));
            cx.simulate_keystrokes("up");
            assert_eq!(selected_name(&panel, cx).as_deref(), Some("b"));
        }

        /// Ctrl+Shift+C is bound in the terminal's context, and copies there.
        #[gpui::test]
        fn the_copy_chord_copies_in_a_terminal(cx: &mut TestAppContext) {
            let (panel, cx) = terminal_showing(cx, b"hello world");
            let from = cell_point(&panel, 6.1, cx);
            let to = cell_point(&panel, 10.9, cx);
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();

            cx.simulate_keystrokes("ctrl-shift-c");
            assert_eq!(
                cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
                Some("world".to_string()),
            );
        }

        /// A key the file pane binds still reaches the program in a terminal:
        /// the binding lives in the `Files` context, which a terminal is not in.
        /// Home in a terminal is the program's own key, `ESC [ H`.
        #[gpui::test]
        fn a_file_pane_binding_does_not_take_a_terminal_key(cx: &mut TestAppContext) {
            let (panel, cx) = terminal_showing(cx, b"");
            let at = cell_point(&panel, 0.5, cx);
            // Focus the terminal, as a click on it does.
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();

            cx.simulate_keystrokes("home");
            cx.run_until_parked();
            wait_for_screen(&panel, "^[[H", cx)
                .unwrap_or_else(|screen| panic!("Home never reached the program:\n{screen}"));
        }
    }

    mod settings {
        //! The settings reach the panes they describe.

        use super::*;
        use crate::keymap::Binding;
        use crate::settings::{Settings, TerminalSettings};
        use std::borrow::Cow;

        /// Install `settings` the way startup does, before anything reads
        /// them: the keymap is built from them too.
        fn install(cx: &mut TestAppContext, settings: Settings) {
            cx.update(|cx| cx.set_global(settings));
        }

        #[gpui::test]
        fn a_terminal_starts_with_the_theme_and_the_font(cx: &mut TestAppContext) {
            install(
                cx,
                Settings {
                    terminal: TerminalSettings {
                        font_family: "Configured Mono".into(),
                        ..TerminalSettings::default()
                    },
                    theme: Theme {
                        background: 0x112233,
                        foreground: 0x445566,
                        ..Theme::default()
                    },
                    ..Settings::default()
                },
            );
            let (panel, cx) = terminal_showing(cx, b"");
            let (background, foreground, font) = cx.update(|_window, cx| {
                let panel = panel.read(cx);
                let screen = panel.terminal.read(cx).screen();
                let screen = screen.lock().expect("screen lock");
                (
                    screen.background.to_hex(),
                    screen.foreground.to_hex(),
                    panel.style.font_family.to_string(),
                )
            });
            assert_eq!((background, foreground), (0x112233, 0x445566));
            assert_eq!(font, "Configured Mono");
        }

        #[gpui::test]
        fn the_configured_shell_wins_over_shell(cx: &mut TestAppContext) {
            install(
                cx,
                Settings {
                    terminal: TerminalSettings {
                        shell: Some("/configured/shell".into()),
                        ..TerminalSettings::default()
                    },
                    ..Settings::default()
                },
            );
            assert_eq!(
                cx.update(|cx| super::super::default_shell(cx)),
                "/configured/shell"
            );
        }

        /// A `[[keymap]]` row is bound like a built-in one.
        #[gpui::test]
        fn a_user_keymap_row_is_bound(cx: &mut TestAppContext) {
            install(
                cx,
                Settings {
                    keymap: vec![Binding {
                        keys: Cow::Borrowed("ctrl-shift-x"),
                        action: Cow::Borrowed("terminal::SelectAll"),
                        context: Cow::Borrowed("Terminal"),
                    }],
                    ..Settings::default()
                },
            );
            let (panel, cx) = terminal_showing(cx, b"hello");
            let at = cell_point(&panel, 0.5, cx);
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();

            cx.simulate_keystrokes("ctrl-shift-x");
            assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello"));
        }
    }

    mod layouts {
        //! A workspace built from a layout: the panes it names, where they go,
        //! and how big.

        use super::*;
        use crate::layout::Layout;
        use gpui_kit::component::dock::PaneRef;

        /// A workspace built from `text`, and the viewport it was built in.
        fn workspace_from<'a>(
            cx: &'a mut TestAppContext,
            text: &str,
        ) -> (Entity<Workspace>, (f32, f32), &'a mut VisualTestContext) {
            init_kit(cx);
            let layout = Layout::parse(text).unwrap_or_else(|err| panic!("{err}"));
            let viewport = std::rc::Rc::new(std::cell::Cell::new((0.0, 0.0)));
            let (workspace, cx) = cx.add_window_view({
                let viewport = viewport.clone();
                move |window, cx| {
                    let size = window.viewport_size();
                    viewport.set((f32::from(size.width), f32::from(size.height)));
                    Workspace::new(&layout.root, window, cx)
                }
            });
            cx.run_until_parked();
            (workspace, viewport.get(), cx)
        }

        /// Every split's child sizes in the tree, in pre-order.
        fn split_sizes(
            workspace: &Entity<Workspace>,
            cx: &mut VisualTestContext,
        ) -> Vec<Vec<Option<f32>>> {
            cx.update(|_window, cx| {
                let dock = workspace.read(cx).dock.read(cx);
                let mut found = Vec::new();
                if let Some(tree) = dock.layout(DockPlacement::Center) {
                    tree.root().walk(&mut |node| {
                        if let PaneRef::Split { sizes, .. } = node.kind() {
                            found.push(sizes.iter().map(|size| size.map(f32::from)).collect());
                        }
                    });
                }
                found
            })
        }

        /// A nested split's percentage is a share of its own part, not of
        /// the window: 50% of the 75% the root left it.
        ///
        /// The dock folds a split nested in the same direction into its
        /// parent, so the tree ends up as one split of three — which is why
        /// the percentages are resolved into pixels before the dock sees
        /// them: by then the nesting they were relative to is gone.
        #[gpui::test]
        fn a_nested_percentage_is_a_share_of_its_parent(cx: &mut TestAppContext) {
            let (workspace, (width, _), cx) = workspace_from(
                cx,
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  { size = "25%", tabs = [{ files = { dir = "/" } }] },
                  { split = "horizontal", children = [
                      { size = "50%", tabs = [{ files = { dir = "/" } }] },
                      { tabs = [{ files = { dir = "/" } }] },
                  ] },
                ]
                "#,
            );
            let sizes = split_sizes(&workspace, cx);
            assert_eq!(sizes.len(), 1, "the nested split folded into the root");
            let close =
                |got: Option<f32>, want: f32| got.is_some_and(|got| (got - want).abs() < 0.5);
            let [first, second, third] = sizes[0][..] else {
                panic!("three children: {sizes:?}");
            };
            assert!(close(first, width * 0.25), "{sizes:?} in {width}px");
            assert!(close(second, width * 0.75 * 0.5), "{sizes:?} in {width}px");
            assert_eq!(third, None, "an unsized child takes what is left");
            assert_eq!(
                cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx))),
                vec![1, 1, 1],
                "three tab groups, one pane each"
            );
        }

        /// A tab group holds every tab it lists, in order, and a file pane
        /// opens in the directory the layout gave it.
        #[gpui::test]
        fn a_tab_group_holds_its_tabs_in_the_given_directories(cx: &mut TestAppContext) {
            let (workspace, _, cx) = workspace_from(
                cx,
                r#"
                version = 1
                [root]
                tabs = [{ files = { dir = "/tmp" } }, { files = { dir = "/" } }]
                "#,
            );
            assert_eq!(
                cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx))),
                vec![2]
            );
            let dir = cx.update(|_window, cx| {
                workspace
                    .read(cx)
                    .files
                    .upgrade()
                    .map(|files| files.read(cx).cwd(cx))
            });
            assert_eq!(dir, Some(PathBuf::from("/tmp")), "the first file pane");
        }

        /// With a terminal in the layout, the keyboard starts on it.
        #[gpui::test]
        fn the_keyboard_starts_on_the_first_terminal(cx: &mut TestAppContext) {
            let (workspace, _, cx) = workspace_from(
                cx,
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  { tabs = [{ files = { dir = "/" } }] },
                  { tabs = [{ terminal = { dir = "/", shell = "/bin/sh" } }] },
                ]
                "#,
            );
            let focused_on_terminal = cx.update(|window, cx| {
                let dock = workspace.read(cx).dock.read(cx);
                let tree = dock.layout(DockPlacement::Center).expect("a center tree");
                let mut terminal_focused = false;
                tree.root().walk(&mut |node| {
                    if let PaneRef::Tabs { panels, .. } = node.kind() {
                        for panel in panels {
                            if let Some(view) = dock.panel(*panel)
                                && let Ok(terminal) = view.view().downcast::<TerminalPanel>()
                            {
                                terminal_focused |= terminal.read(cx).focus.is_focused(window);
                            }
                        }
                    }
                });
                terminal_focused
            });
            assert!(focused_on_terminal);
        }
    }

    mod palette {
        //! The command palette, driven by its keys: what it offers where, and
        //! that a command runs on the pane it was asked for from.

        use super::*;
        use crate::layout::{self, Layout};
        use gpui_kit::component::dock::PaneRef;
        use std::path::Path;

        /// A workspace of a file pane beside a terminal showing `text`, and
        /// the two panes.
        ///
        /// The terminal runs `cat`, which prints nothing unless given input: a
        /// shell's prompt would arrive from the pty's reader thread at any
        /// moment, which the test scheduler refuses as nondeterminism.
        fn workspace_with_text<'a>(
            cx: &'a mut TestAppContext,
            text: &'static [u8],
        ) -> (
            Entity<Workspace>,
            Entity<FilesPanel>,
            Entity<TerminalPanel>,
            &'a mut VisualTestContext,
        ) {
            init_kit(cx);
            let layout = Layout::parse(
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  { tabs = [{ files = { dir = "/" } }] },
                  { tabs = [{ terminal = { dir = "/", shell = "/bin/cat" } }] },
                ]
                "#,
            )
            .unwrap();
            let (workspace, cx) =
                cx.add_window_view(move |window, cx| Workspace::new(&layout.root, window, cx));
            cx.run_until_parked();
            let (files, terminal) = cx.update(|_window, cx| {
                let dock = workspace.read(cx).dock.read(cx);
                let tree = dock.layout(DockPlacement::Center).expect("a center tree");
                let (mut files, mut terminal) = (None, None);
                tree.root().walk(&mut |node| {
                    if let PaneRef::Tabs { panels, .. } = node.kind() {
                        for panel in panels {
                            let view = dock.panel(*panel).expect("a docked panel").view();
                            if let Ok(found) = view.clone().downcast::<FilesPanel>() {
                                files = Some(found);
                            } else if let Ok(found) = view.downcast::<TerminalPanel>() {
                                terminal = Some(found);
                            }
                        }
                    }
                });
                (files.expect("a file pane"), terminal.expect("a terminal"))
            });
            cx.update(|_window, cx| {
                terminal.update(cx, |terminal, cx| {
                    terminal.terminal.update(cx, |pane, _| pane.feed(text));
                    cx.notify();
                })
            });
            cx.run_until_parked();
            (workspace, files, terminal, cx)
        }

        fn offered(
            workspace: &Entity<Workspace>,
            cx: &mut VisualTestContext,
        ) -> Option<Vec<String>> {
            cx.update(|_window, cx| {
                workspace
                    .read(cx)
                    .palette
                    .as_ref()
                    .map(|palette| palette.titles(cx))
            })
        }

        /// From a terminal, the palette offers the terminal's commands and
        /// the window's, and not a file pane's.
        #[gpui::test]
        fn the_palette_offers_what_works_where_the_keyboard_is(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            cx.simulate_keystrokes("ctrl-shift-p");
            let titles = offered(&workspace, cx).expect("the palette opened");
            assert!(
                titles.iter().any(|title| title == "Terminal: Copy"),
                "{titles:?}"
            );
            assert!(
                titles
                    .iter()
                    .any(|title| title == "Workspace: New Terminal"),
                "{titles:?}"
            );
            assert!(
                !titles.iter().any(|title| title.starts_with("Files:")),
                "a file pane's commands mean nothing in a terminal: {titles:?}"
            );
            assert!(
                !titles.iter().any(|title| title.contains("Command Palette")),
                "the palette does not list itself: {titles:?}"
            );
        }

        /// From a file pane, it is the file pane's commands instead.
        #[gpui::test]
        fn from_a_file_pane_it_offers_the_file_panes_commands(cx: &mut TestAppContext) {
            let (workspace, files, _terminal, cx) = workspace_with_text(cx, b"");
            cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
            cx.run_until_parked();
            cx.simulate_keystrokes("ctrl-shift-p");
            let titles = offered(&workspace, cx).expect("the palette opened");
            assert!(
                titles.iter().any(|title| title == "Files: Open"),
                "{titles:?}"
            );
            assert!(
                !titles.iter().any(|title| title.starts_with("Terminal:")),
                "{titles:?}"
            );
        }

        /// A command chosen by typing and Enter runs on the terminal the
        /// palette was opened from — not on the palette, which is where the
        /// keyboard was when Enter was pressed.
        #[gpui::test]
        fn a_chosen_command_runs_on_the_pane_it_was_asked_from(cx: &mut TestAppContext) {
            let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
            cx.simulate_keystrokes("ctrl-shift-p");
            cx.simulate_input("Select All");
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();

            assert_eq!(
                offered(&workspace, cx),
                None,
                "running a command closes the palette"
            );
            // Everything is selected, the text fed in among it.
            let selected =
                cx.update(|_window, cx| terminal.read(cx).terminal.read(cx).selected_text());
            assert!(
                selected
                    .as_deref()
                    .is_some_and(|text| text.contains("hello")),
                "Select All ran on the terminal: {selected:?}"
            );
            assert!(
                cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)),
                "and the keyboard is back on the terminal"
            );
        }

        /// Escape closes it and gives the keyboard back.
        #[gpui::test]
        fn escape_closes_the_palette(cx: &mut TestAppContext) {
            let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"");
            cx.simulate_keystrokes("ctrl-shift-p");
            assert!(offered(&workspace, cx).is_some());
            assert!(!cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));

            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            assert_eq!(offered(&workspace, cx), None);
            assert!(cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));
        }

        // ---- saving the layout ----

        fn scratch_dir(name: &str) -> PathBuf {
            let dir = std::env::temp_dir()
                .join(format!("termfiles-save-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir.canonicalize().unwrap()
        }

        /// Point the workspace's saving at `dir`, as though it started from
        /// `source`.
        fn save_into(
            workspace: &Entity<Workspace>,
            source: layout::Source,
            dir: &Path,
            cx: &mut VisualTestContext,
        ) {
            let dir = dir.to_owned();
            cx.update(|_window, cx| {
                workspace.update(cx, |workspace, _| {
                    workspace.saving.source = Some(source);
                    workspace.saving.dir = Some(dir);
                })
            });
        }

        fn run_command(title: &str, cx: &mut VisualTestContext) {
            cx.simulate_keystrokes("ctrl-shift-p");
            cx.simulate_input(title);
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
        }

        fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
            cx.update(|_window, cx| {
                workspace
                    .read(cx)
                    .saving
                    .notice
                    .as_ref()
                    .map(|notice| notice.text.to_string())
            })
        }

        /// "Save Layout As" asks for a name in the palette, and saves what is
        /// on screen under it: the split, its share, each pane and where it is.
        #[gpui::test]
        fn save_layout_as_writes_what_is_on_screen(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            let dir = scratch_dir("save-as");
            let source = layout::Source {
                path: None,
                text: "version = 1\napp-id = \"kept\"\n[root]\ntabs = [{ files = {} }]\n".into(),
            };
            save_into(&workspace, source, &dir, cx);

            run_command("Save Layout As", cx);
            assert!(
                offered(&workspace, cx).is_some_and(|rows| rows.is_empty()),
                "the palette now asks for a name, and nothing is typed yet"
            );
            cx.simulate_input("mine");
            cx.run_until_parked();
            assert_eq!(
                offered(&workspace, cx),
                Some(vec!["Save as “mine”".to_string()])
            );
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();

            assert_eq!(offered(&workspace, cx), None, "saving closes the palette");
            let text =
                std::fs::read_to_string(dir.join("mine.toml")).expect("the layout was saved");
            let saved = Layout::parse(&text).unwrap();
            assert_eq!(
                saved.app_id, "kept",
                "the rest of the layout it started from is kept"
            );
            let layout::Node::Split { axis, children } = saved.root else {
                panic!("a split, as on screen:\n{text}");
            };
            assert_eq!(axis, layout::Axis::Horizontal);
            assert!(
                matches!(children[0].0, Some(layout::Length::Percent(_))),
                "the first pane's share is saved:\n{text}"
            );
            assert_eq!(children[1].0, None, "the last takes the rest");
            assert_eq!(
                children[0].1,
                layout::Node::Tabs(vec![layout::Tab::Files { dir: "/".into() }])
            );
            assert_eq!(
                children[1].1,
                layout::Node::Tabs(vec![layout::Tab::Terminal {
                    dir: "/".into(),
                    shell: Some("/bin/cat".into()),
                }])
            );
            assert!(
                notice(&workspace, cx).is_some_and(|text| text.starts_with("Saved")),
                "the save says so"
            );
        }

        /// An existing layout is offered to replace, and the name typed
        /// exactly comes first.
        #[gpui::test]
        fn save_layout_as_offers_the_layouts_there_are(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            let dir = scratch_dir("offers");
            for name in ["terminal", "files", "term"] {
                std::fs::write(dir.join(format!("{name}.toml")), "").unwrap();
            }
            let source = layout::Source {
                path: None,
                text: layout::BUILTIN.into(),
            };
            save_into(&workspace, source, &dir, cx);

            run_command("Save Layout As", cx);
            cx.simulate_input("term");
            cx.run_until_parked();
            assert_eq!(
                offered(&workspace, cx),
                Some(vec![
                    "Replace “term”".to_string(),
                    "Replace “terminal”".to_string()
                ])
            );
        }

        /// "Save Layout" writes over the file the window started from, and
        /// keeps the rest of that file. (That a terminal is saved where its
        /// shell has `cd`-ed to is the pty's `cwd`, tested in the terminal
        /// crate: the shell here is a silent `cat`, which cannot move.)
        #[gpui::test]
        fn save_layout_writes_over_the_file_it_started_from(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            let dir = scratch_dir("save");
            let path = dir.join("mine.toml");
            let text = "# mine\nversion = 1\n[root]\ntabs = [{ files = {} }]\n";
            std::fs::write(&path, text).unwrap();
            let source = layout::Source {
                path: Some(path.clone()),
                text: text.into(),
            };
            save_into(&workspace, source, &dir, cx);

            run_command("Save Layout", cx);
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                text.starts_with("# mine\n"),
                "the file's own text is kept:\n{text}"
            );
            let saved = Layout::parse(&text).unwrap();
            let layout::Node::Split { children, .. } = saved.root else {
                panic!("a split:\n{text}");
            };
            assert_eq!(
                children[1].1,
                layout::Node::Tabs(vec![layout::Tab::Terminal {
                    dir: "/".into(),
                    shell: Some("/bin/cat".into()),
                }]),
                "the terminal is saved where it is"
            );
        }

        // ---- termfiles msg ----

        fn message(
            workspace: &Entity<Workspace>,
            words: &[&str],
            cx: &mut VisualTestContext,
        ) -> Result<String, String> {
            let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
            let reply = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.handle_message(&words, window, cx)
                })
            });
            cx.run_until_parked();
            reply
        }

        fn files_count(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
            cx.update(|_window, cx| {
                let dock = workspace.read(cx).dock.read(cx);
                let mut count = 0;
                dock.layout(DockPlacement::Center)
                    .expect("a center tree")
                    .root()
                    .walk(&mut |node| {
                        if let PaneRef::Tabs { panels, .. } = node.kind() {
                            count += panels
                                .iter()
                                .filter(|panel| {
                                    dock.panel(**panel).is_some_and(|view| {
                                        view.view().downcast::<FilesPanel>().is_ok()
                                    })
                                })
                                .count();
                        }
                    });
                count
            })
        }

        /// `action` runs an action as its key would, from where the keyboard is.
        #[gpui::test]
        fn a_message_runs_an_action(cx: &mut TestAppContext) {
            let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
            assert_eq!(files_count(&workspace, cx), 1);
            assert_eq!(
                message(&workspace, &["action", "workspace::NewFiles"], cx),
                Ok(String::new())
            );
            assert_eq!(files_count(&workspace, cx), 2, "a file pane was opened");

            // Back on the first terminal, a terminal's action acts on it.
            cx.update(|window, cx| terminal.read(cx).focus.clone().focus(window, cx));
            cx.run_until_parked();
            assert_eq!(
                message(&workspace, &["action", "terminal::SelectAll"], cx),
                Ok(String::new())
            );
            assert!(
                cx.update(|_window, cx| terminal.read(cx).terminal.read(cx).has_selection()),
                "Select All ran on the terminal with the keyboard"
            );
        }

        #[gpui::test]
        fn a_message_that_cannot_run_is_refused(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            let error = |words: &[&str], cx: &mut VisualTestContext| {
                message(&workspace, words, cx).expect_err("refused")
            };
            assert!(error(&["action", "workspace::Nope"], cx).contains("no action"));
            assert!(
                error(&["action", "files::Open"], cx).contains("nothing where the keyboard is"),
                "a file pane's action, while a terminal has the keyboard"
            );
            assert!(
                error(&["action", "workspace::ClosePanel"], cx).contains("no action"),
                "an action that needs a pane named cannot be sent"
            );
            assert!(error(&["dance"], cx).contains("unknown message"));
        }

        /// `save-layout` saves, and says where.
        #[gpui::test]
        fn a_message_saves_the_layout(cx: &mut TestAppContext) {
            let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
            let dir = scratch_dir("msg-save");
            let source = layout::Source {
                path: None,
                text: layout::BUILTIN.into(),
            };
            save_into(&workspace, source, &dir, cx);
            let reply = message(&workspace, &["save-layout", "from-msg"], cx).unwrap();
            assert!(reply.contains("from-msg.toml"), "{reply}");
            assert!(dir.join("from-msg.toml").is_file());
            assert!(message(&workspace, &["save-layout", "../out"], cx).is_err());
        }
    }
}
