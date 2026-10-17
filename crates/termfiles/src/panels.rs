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
//! between docks, stack them into tabs, and split them.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Action, Anchor, AnyElement, AnyView, App, AppContext, AsyncWindowContext, Axis, Bounds,
    Context, Div, DragMoveEvent, Empty, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    Render, ScrollDelta, ScrollWheelEvent, SharedString, Stateful, Task, WeakEntity, Window, div,
    px, rgb,
};
use gpui_kit::base::Placement;
use gpui_kit::base::ResizeHandleContext;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    AnyDrag, BasePanel, BasePanelView, DockArea, DockAreaRenderer, DockContext, DockEvent,
    DockLayout, DockPlacement, DockSkin, DropIndicator, InsertTarget, NodeId, PaneRef,
    Panel as ComponentPanel, PanelEvent, PanelId, PanelState, TabGroupContext, TabGroupRenderer,
    panel_handle,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{IconName, Sizable as _};

use termfiles_files::{FilesPane, FilesPaneElement, home_dir, read_listing};
use termfiles_terminal::metrics::CellMetrics;
use termfiles_terminal::pane::TerminalPane;
use termfiles_terminal::view::TerminalElement;
use termfiles_terminal::{Size, TerminalStyle};

use crate::app::{NewFiles, NewTerminal};

/// How much output one frame may consume from a busy shell.
///
/// Bounded because the painter, not the parser, is what costs: draining the
/// whole channel before each paint lets a fast producer make the amount to draw
/// grow with the backlog, so the screen falls further behind with every frame.
const MAX_CHUNKS_PER_FRAME: usize = 64;

/// Ask the workspace to close one pane, by its tab's close button.
///
/// An action rather than a click handler because the panel has no handle on the
/// workspace: only the dock may tell a panel it is on its way out, and only the
/// workspace knows what is still open. The click dispatches from the title bar,
/// which is inside the workspace element, so the action reaches its handler.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = termfiles, no_json)]
pub struct ClosePanel(pub EntityId);

/// Pop one pane out of the dock so it floats over the others.
///
/// Like [`ClosePanel`], an action rather than a click handler: only the
/// workspace holds both the dock and the floating list, and the click is
/// dispatched from a title bar it draws.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = termfiles, no_json)]
pub struct FloatPanel(pub EntityId);

/// Open another terminal as a tab beside the pane whose title bar asked.
///
/// The two "new pane" actions are what the `+` in a pane's title bar carries.
/// They name the pane the button belongs to, so the workspace can find that
/// pane's tab group and add the new pane to it instead of beside it — which is
/// what makes a group hold a terminal and a file pane together.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = termfiles, no_json)]
pub struct NewTerminalTab(pub EntityId);

/// Open another file pane as a tab beside the pane whose title bar asked.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = termfiles, no_json)]
pub struct NewFilesTab(pub EntityId);

/// A pane lifted out of the dock, drawn over the layout instead.
///
/// The entity is held here, not in the dock: popping a pane out removes it
/// from the dock's tree and this list is what keeps it alive. `view` is the
/// same entity the dock was given, so an open terminal does not restart when
/// it floats.
struct FloatingPane {
    view: AnyView,
    /// Where the top-left corner sits, in window coordinates. Absolute, so it
    /// stays put when the window resizes.
    origin: gpui::Point<Pixels>,
    /// How far the pointer was from that corner when the drag started.
    ///
    /// `None` between drags, and the gate that tells a drag move apart from any
    /// other pointer move: only the pane whose title bar is being dragged has
    /// one, and subtracting it keeps the pane from jumping to the pointer.
    grab: Option<gpui::Point<Pixels>>,
}

/// Where the dock said a dragged pane would land.
///
/// The workspace's own copy of the dock's `DropTarget` answer — a tab group,
/// plus the edge of it that was hovered, or no edge for its middle, which merges
/// the pane in as a tab. Kept as plain data rather than the dock's type because
/// that type's constructor is the dock's to call: this way the placement rule is
/// a decision this module owns, and can be tested without a drag.
#[derive(Clone, Copy)]
struct DropLanding {
    node: NodeId,
    /// `None` merges into that group; `Some` splits a new group off that edge.
    placement: Option<Placement>,
}

/// What a floating pane's title bar drags, so the dock will take it back.
///
/// The payload travels through the dock's *host-owned* drag channel rather than
/// its own tab-dragging one: that channel is for items the dock does not hold,
/// which is exactly a pane that has been floated out of the tree. In exchange
/// the dock answers with a `DropTarget` — the group under the pointer, and
/// which edge of it — and the workspace applies that on release. It is a value,
/// not an action, because a drag has no destination until it is dropped.
#[derive(Clone)]
struct FloatingDrag {
    /// Which floating pane is being moved.
    panel: EntityId,
}

/// The drag session a dock reports for a drag it does not own.
///
/// The dock numbers its own tab drags from 1 up; a host-owned item — which is
/// what a floating pane's title bar drags — shares 0. `DropIndicator` is the
/// only thing a renderer is handed while a drag hovers a group, so this is how
/// a renderer tells a floating pane apart from a tab being rearranged.
const HOST_DRAG_SESSION: u64 = 0;

/// Whether a group should paint its drop area at all.
///
/// Docking asks for Shift, so the area that shows *where* a pane would land is
/// only worth drawing while it is held: an unmodified drag over the dock is a
/// pane being moved, and lighting up a landing zone for a release that will
/// ignore it promises something the release does not do. A dock tab's own drag
/// keeps its area either way — rearranging tabs never asked for a modifier, and
/// the session id is the only thing that tells the two drags apart once the
/// dock has already resolved the hover into an indicator.
///
/// The session id rather than the indicator itself, so the rule can be tested:
/// `DropIndicator` is built only by the dock.
fn drop_indicator_visible(drag_session: u64, shift: bool) -> bool {
    drag_session != HOST_DRAG_SESSION || shift
}

/// The component skin with its drop area gated on Shift.
///
/// The area is painted inside the dock — `TabGroupRenderer` builds it from
/// state the area never exposes — so a renderer of our own is the only place
/// the decision can be made; and the renderer is only reachable through
/// `DockAreaRenderer::tab_group_renderer`, so this wraps the skin at that seam.
/// Every other hook is passed straight through, which is what keeps the dock's
/// appearance the component skin's — this adds a rule, not a look.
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

    /// The one hook that is ours rather than the skin's; see
    /// [`drop_indicator_visible`].
    ///
    /// The modifiers are read when the group paints, not when the drag started,
    /// so pressing or letting go of Shift mid-drag is picked up by the next
    /// frame — and a drag repaints on every move.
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
/// `DockSkin::dock_area` builds the area around its own renderer, which leaves
/// no seam to wrap, so the area is built here instead and wears the skin
/// through [`ShiftGatedSkin`]. The skin handle still comes back, for the
/// settings it carries.
fn dock_area(
    id: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<DockArea>, Rc<DockSkin>) {
    let mut skin = None;
    let area = cx.new(|cx| {
        let inner = DockSkin::new(cx);
        skin = Some(inner.clone());
        DockArea::new(id, Some(1), window, cx).with_renderer(Rc::new(ShiftGatedSkin { inner }))
    });
    (
        area,
        skin.expect("DockSkin::new ran inside the constructor"),
    )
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

/// A short name for the program a terminal runs, for its tab.
///
/// The whole path is long enough to crowd the tab bar, and the program name is
/// what the user called it: `/bin/bash` reads as `bash`.
fn shell_label(program: &str) -> &str {
    std::path::Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

/// A small control at the end of a pane's title bar: a × to close, a ⇱ to pop
/// the pane out.
///
/// Hand-rolled rather than the dock's own ×, which refuses to appear in a
/// dock's last tab group — the very pane the user asked to be able to close.
///
/// `action` is what the click will ask the workspace to do, and it is dispatched
/// through `window` rather than `cx`: `App::dispatch_action` reaches the active
/// window with `WindowHandle::update`, and doing that from inside this click's
/// own dispatch re-enters the window and is refused (it logs `window not found`
/// and does nothing). The `window` form defers the dispatch to the next tick,
/// once the click is done.
fn title_button(
    panel: EntityId,
    glyph: &'static str,
    action: impl Action + Clone + 'static,
) -> impl IntoElement {
    div()
        .id(format!("title-button-{glyph}-{panel:?}"))
        .debug_selector(move || format!("title-button-{glyph}"))
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(0x9a9aa5))
        .hover(|style| style.bg(rgb(0x3a3a44)).text_color(rgb(0xe4e4ea)))
        .cursor_pointer()
        .child(glyph)
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(action.clone()), cx);
        })
}

/// The title-bar controls for a pane while it is docked: add a tab beside it,
/// pop it out, or close it. [`floating_title_suffix`] is what it gets once it
/// is floating — no `+` there, since a floating pane has no group to add to.
fn docked_title_suffix(panel: EntityId) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .child(new_tab_button(panel))
        .child(title_button(panel, "⇱", FloatPanel(panel)))
        .child(title_button(panel, "×", ClosePanel(panel)))
}

/// The title-bar controls for a pane that is floating: only a ×.
///
/// There is no "put it back" button. A floating pane goes back into the dock by
/// dragging its title bar onto a pane there — which also says *where* it lands,
/// the one thing a button cannot ask — so a second control for the same job
/// would only be a worse version of the drag.
fn floating_title_suffix(panel: EntityId) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .child(title_button(panel, "×", ClosePanel(panel)))
}

/// The `+` that opens another pane as a tab beside this one.
///
/// A dock toolbar button, so the dock positions it among the other trailing
/// controls; the menu it drops asks for a terminal or a file pane, and the
/// action names this pane so the workspace adds the new one to *this* pane's
/// group. That is the whole of "several tabs in one panel, terminals and file
/// panes mixed".
fn new_tab_button(panel: EntityId) -> impl IntoElement {
    Button::new(format!("new-tab-{panel:?}"))
        .icon(IconName::Plus)
        .tooltip("New tab")
        .xsmall()
        .ghost()
        .debug_selector(|| "new-tab-button".to_string())
        // Under the button, like the dock's own ellipsis menu, rather than over
        // the title it belongs to.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _window, _cx| {
            menu.item(PopupMenuItem::new("Terminal").action(Box::new(NewTerminalTab(panel))))
                .item(PopupMenuItem::new("Files").action(Box::new(NewFilesTab(panel))))
        })
}

/// Draw the last of a terminal's output and tell the workspace it has ended.
///
/// The child's end is reported by `is_running`, not by the channel: the reader
/// thread's sender lives inside the `Pty`, so the receiver stays connected after
/// the child exits and `recv_async` never disconnects. Both endings — the last
/// chunk and a disconnected reader — come through here.
fn finish_terminal(this: &WeakEntity<TerminalPanel>, cx: &mut AsyncWindowContext) {
    let _ = this.update_in(cx, |panel, window, cx| {
        panel.terminal.update(cx, |terminal, _| terminal.pump());
        cx.notify();
        window.refresh();
        cx.emit(TerminalExited);
    });
}

/// One terminal, as a dock panel.
///
/// The pane owns the child process and the screen; this owns the read loop, so
/// a panel that is closed stops reading with it.
pub struct TerminalPanel {
    terminal: Entity<TerminalPane>,
    focus: FocusHandle,
    style: TerminalStyle,
    metrics: CellMetrics,
    /// The grid the emulator last agreed to. Kept so a resize that does not move
    /// a whole cell does not ask the child to redraw.
    pty_size: Size,
    /// Where the grid was last laid out, captured during prepaint.
    ///
    /// A cell rather than a field because the prepaint hook is handed the
    /// application context, not this view's; and captured rather than measured
    /// because the dock, not this panel, decides the size.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Holds the read loop alive; dropped with the panel.
    pump: Option<Task<()>>,
    /// The program this pane runs, for the tab label.
    shell: String,
    /// Set when the dock takes this panel out of its layout.
    ///
    /// Latching, because the workspace reads it from the dock's layout event
    /// rather than from a signal of its own, and that event may be delivered
    /// more than once.
    removed: bool,
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

/// Raised once when a terminal's child process has ended.
///
/// The pump is the only thing watching the child, and it has nobody to tell, so
/// the news travels by event and the workspace closes the pane on receipt.
pub struct TerminalExited;

impl EventEmitter<TerminalExited> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalPanel {
    /// Whether this panel currently holds the keyboard.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) && self.terminal.read(cx).is_running()
    }

    /// Send a key to the child, if this panel has focus.
    ///
    /// Returns whether the keystroke was consumed: the terminal owns every key
    /// while it is focused, and the event must not also reach the input handler,
    /// which would type it a second time (`ls` → `llss`).
    pub fn handle_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        action: termfiles_terminal::KeyAction,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_focused(window, cx) {
            return false;
        }
        self.terminal
            .update(cx, |terminal, _| terminal.key(keystroke, action));
        true
    }

    /// Send the release of a key that [`Self::handle_key`] carried.
    pub fn handle_key_up(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus.is_focused(window) {
            self.terminal
                .update(cx, |pane, _| pane.key_released(keystroke));
        }
    }

    /// Move the keyboard to this terminal.
    pub fn take_focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// The shell's title, for the tab.
    pub fn shell_title(&self, cx: &App) -> Option<String> {
        self.terminal.read(cx).title().map(str::to_owned)
    }

    /// The program this pane runs, e.g. `/bin/bash`.
    fn shell(&self) -> &str {
        &self.shell
    }

    /// Build a panel around a freshly started shell.
    pub fn new(
        program: &str,
        args: &[String],
        cwd: Option<&std::path::Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Self, anyhow::Error> {
        let style = TerminalStyle::default();
        let metrics = CellMetrics::measure_in(&style, cx);
        let pty_size = grid_for(&metrics, window.bounds());
        // The child is started first: it is the fallible step, and `cx.new`
        // cannot hand a `Result` back.
        let pane = TerminalPane::new(program, args, cwd, pty_size)?;
        Ok(Self {
            terminal: cx.new(|_| pane),
            focus: cx.focus_handle(),
            style,
            metrics,
            pty_size,
            area: Rc::new(Cell::new(None)),
            pump: None,
            shell: program.to_string(),
            removed: false,
        })
    }

    /// Start reading the shell's output into the screen.
    ///
    /// Separate from [`Self::new`] because a background read loop started at
    /// construction is a side thread, which a test scheduler refuses; the
    /// workspace starts it once the panel is built.
    pub fn start_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pump = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let Some(output) = this
                    .read_with(cx, |panel, cx| panel.terminal.read(cx).output())
                    .ok()
                    .flatten()
                else {
                    break;
                };

                match output.recv_async().await {
                    Ok(chunk) => {
                        let alive = this.update_in(cx, |panel, _window, cx| {
                            panel.terminal.update(cx, |terminal, _| {
                                terminal.feed(&chunk);
                                terminal.pump_bounded(MAX_CHUNKS_PER_FRAME);
                            });
                            cx.notify();
                            panel.terminal.read(cx).is_running()
                        });
                        match alive {
                            Ok(true) => {}
                            // The child is gone: draw what it left and close the
                            // pane, the way a shell exits on `Ctrl-D`.
                            Ok(false) | Err(_) => {
                                finish_terminal(&this, cx);
                                break;
                            }
                        }
                    }
                    // The reader thread is gone. That is the end too, whether or
                    // not a final chunk reported it.
                    Err(_) => {
                        finish_terminal(&this, cx);
                        break;
                    }
                }
            }
        }));
    }

    /// Match the child's grid to the area the dock gave the panel.
    ///
    /// Run from `render`, against the area the previous frame prepainted: the
    /// dock hands out a new size during layout, which happens after prepaint, so
    /// reading the cell here costs one frame of lag and no tearing.
    fn sync_size(&mut self, cx: &mut Context<Self>) {
        let Some(area) = self.area.get() else {
            return;
        };
        let size = grid_for(&self.metrics, area);
        if size == self.pty_size {
            return;
        }
        self.pty_size = size;
        self.terminal
            .update(cx, |terminal, _| terminal.resize(size));
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        // Every terminal shares this name, so a persisted layout could not tell
        // two apart. Layouts are not persisted yet; give each panel a distinct
        // name before they are.
        "terminal"
    }

    /// The dock says so, not the pump: a panel can leave without its child
    /// doing anything (a close button, a drag out), and this is the only signal
    /// that covers every way. `removed` stays set, so the workspace can prune
    /// its list on the same layout pass.
    fn on_removed(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.removed = true;
    }
}

impl ComponentPanel for TerminalPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A shell that sets its title to the empty string (a mangled `PS1`
        // can) would otherwise draw a tab with no label at all.
        let title = self
            .shell_title(cx)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| shell_label(self.shell()).to_string());
        div().child(title)
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        Some(docked_title_suffix(cx.entity_id()))
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_size(cx);

        let screen = self.terminal.read(cx).screen();
        let background = {
            let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
            screen.background.to_hex()
        };
        let element = TerminalElement::new(screen, self.style.clone(), self.metrics)
            .with_input(self.terminal.clone(), self.focus.clone());

        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(rgb(background))
            .on_scroll_wheel(cx.listener(|panel, event: &ScrollWheelEvent, _window, cx| {
                let lines = match event.delta {
                    ScrollDelta::Lines(point) => point.y.round() as isize,
                    ScrollDelta::Pixels(point) => (point.y / px(16.0)).round() as isize,
                };
                // Wheel-down moves toward the live end, which is the sign the
                // pane's own scroll expects.
                panel
                    .terminal
                    .update(cx, |terminal, _| terminal.scroll(-lines * 3));
                cx.notify();
            }))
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
        let files = cx.new(|_| FilesPane::new(cwd));
        Self {
            files,
            focus: cx.focus_handle(),
        }
    }

    /// Read the directory now in view, off the UI thread.
    ///
    /// A directory listing touches the filesystem, and doing it on the main
    /// thread is what makes file managers stutter on a network mount.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let dir = self.files.read(cx).cwd.clone();
        cx.spawn(async move |this, cx| {
            let listing = cx
                .background_executor()
                .spawn(async move { read_listing(&dir) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel
                    .files
                    .update(cx, |files, _| files.set_listing(listing));
                cx.notify();
            });
        })
        .detach();
    }

    /// The listing behind this panel, for the workspace's own wiring.
    pub fn pane(&self) -> &Entity<FilesPane> {
        &self.files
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

    /// The file pane's own keys. Only handled when this panel has focus; the
    /// terminal claims its own keys before the app ever sees them.
    pub fn handle_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        match event.keystroke.key.as_str() {
            "up" => self.files.update(cx, |files, _| files.move_selection(-1)),
            "down" => self.files.update(cx, |files, _| files.move_selection(1)),
            "enter" => {
                self.open_selected(cx);
                return true;
            }
            "backspace" => {
                if let Some(parent) = self.files.read(cx).cwd.parent() {
                    self.navigate_to(parent.to_path_buf(), cx);
                }
                return true;
            }
            "home" => {
                if let Some(home) = home_dir() {
                    self.navigate_to(home, cx);
                }
                return true;
            }
            _ => return false,
        }
        cx.notify();
        true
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
        Some(docked_title_suffix(cx.entity_id()))
    }
}

impl Render for FilesPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .child(FilesPaneElement::new(self.files.clone()))
    }
}

/// The window's contents: a dock with the file pane and one or more terminals,
/// and any panes that have been popped out to float over it.
pub struct Workspace {
    dock: Entity<DockArea>,
    /// The listing the workspace was built with. New terminals start in its
    /// directory, so this is the *original* pane: any file pane the user opens
    /// later is the dock's to track, and this one cannot be the window's last
    /// content while it is still here.
    files: Entity<FilesPanel>,
    terminals: Vec<Entity<TerminalPanel>>,
    /// Panes lifted out of the dock. Kept here and drawn over it, dragged by
    /// their title bar, put back with their own ⇲ or dropped with their ×.
    floating: Vec<FloatingPane>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cwd = home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let files = cx.new(|cx| FilesPanel::new(cwd.clone(), cx));

        let (dock, _skin) = dock_area("termfiles", window, cx);

        // The shell is the user's, falling back to a bare one; a shell that
        // will not start must not take the window with it, so the fallback is
        // tried too.
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let terminal = Self::spawn_terminal(&shell, &cwd, window, cx);

        dock.update(cx, |dock, cx| {
            // `panel_view` + `panel_handle`, not `panel`: the dock needs the
            // skin's own presentation handle to draw a panel's title, and a bare
            // entity reaches it without one (it then falls back to the name).
            let layout = DockLayout::h_split()
                .child(
                    DockLayout::tabs().panel_view(panel_handle(files.clone()), cx),
                    Some(px(360.0)),
                )
                .child(
                    DockLayout::tabs().panel_view(panel_handle(terminal.clone()), cx),
                    None,
                );
            dock.set_center(layout, window, cx);
        });

        let workspace = Self {
            dock,
            files,
            terminals: vec![terminal],
            floating: Vec::new(),
        };
        // The listing is read once the panel exists, and the keyboard starts on
        // the terminal.
        workspace.files.update(cx, |files, cx| files.reload(cx));
        workspace.terminals[0].update(cx, |terminal, cx| {
            terminal.take_focus(window, cx);
        });

        // One listener catches every removal, whatever asked for it: a pane's
        // own close button, a terminal whose child exited, or a floating pane
        // dropped back in. The same subscription also carries the dock's
        // host-owned drop reports, since the dock has one event type.
        workspace.watch_dock(window, cx);
        workspace
    }

    /// Subscribe to the dock's one event type: removals and host-owned drops.
    ///
    /// Split out of [`Workspace::new`] because the wiring is what a drag has to
    /// travel, and a test that assembles a workspace by hand must not be able to
    /// leave it out and then fail for a reason the app does not have.
    fn watch_dock(&self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = self.dock.clone();
        cx.subscribe_in(&dock, window, Workspace::on_dock_event)
            .detach();
    }

    /// Build a terminal panel and start its read loop.
    ///
    /// Every terminal is subscribed here, so a pane whose child process ends is
    /// closed no matter where it sits in the dock. The subscription is detached
    /// rather than stored: it has to outlive this call, and the workspace that
    /// would otherwise hold it does not exist yet.
    fn spawn_terminal(
        shell: &str,
        cwd: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPanel> {
        let program = shell.to_string();
        let dir = cwd.to_path_buf();
        let panel = cx.new(
            |cx| match TerminalPanel::new(&program, &[], Some(&dir), window, cx) {
                Ok(panel) => panel,
                Err(err) => {
                    log::error!("failed to start {program}: {err:#}; falling back to /bin/sh");
                    TerminalPanel::new("/bin/sh", &[], Some(&dir), window, cx)
                        .expect("a shell must exist")
                }
            },
        );
        panel.update(cx, |panel, cx| panel.start_pump(window, cx));
        // A terminal whose child exits is closed through the same door as any
        // other pane: ask for it by id, and the dock's own layout event does
        // the rest.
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

    /// Close one pane, by the event id of the panel that asked.
    ///
    /// The named panel is one of the two kinds this app docks, and the id alone
    /// does not say which — so the view is recovered and cast, because the dock's
    /// `remove_panel` takes the entity itself. A pane that is floating is not in
    /// the dock at all, so it cannot be asked for there; dropping it from the
    /// floating list is what closes it, and the window is re-decided either way.
    fn remove_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .floating
            .iter()
            .position(|pane| pane.view.entity_id() == panel)
        {
            // Last reference to the view, so the terminal's child goes with it.
            self.floating.remove(ix);
            self.close_window_if_empty(window, cx);
            cx.notify();
            return;
        }
        let Some(view) = self.dock.read(cx).panel(PanelId::from(panel)).cloned() else {
            return;
        };
        self.dock.update(cx, |dock, cx| {
            match view.view().downcast::<TerminalPanel>() {
                Ok(terminal) => dock.remove_panel(terminal, window, cx),
                Err(view) => {
                    if let Ok(files) = view.downcast::<FilesPanel>() {
                        dock.remove_panel(files, window, cx);
                    }
                }
            }
        });
    }

    /// Lift a pane out of the dock so it floats over the rest.
    ///
    /// The pane leaves the dock's tree and the workspace takes over its
    /// lifetime: `dock.remove_panel` tells the panel it was removed (so the
    /// same layout event as a close fires), but the entity is still referenced
    /// here, so nothing is destroyed. The origin is staggered by however many
    /// are already afloat, or the second one would land exactly on the first.
    fn float_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .floating
            .iter()
            .any(|pane| pane.view.entity_id() == panel)
        {
            return;
        }
        let Some(view) = self.dock.read(cx).panel(PanelId::from(panel)).cloned() else {
            return;
        };
        let view = view.view();
        self.dock.update(cx, |dock, cx| {
            match view.clone().downcast::<TerminalPanel>() {
                Ok(terminal) => dock.remove_panel(terminal, window, cx),
                Err(view) => {
                    if let Ok(files) = view.downcast::<FilesPanel>() {
                        dock.remove_panel(files, window, cx);
                    }
                }
            }
        });
        // The panel is off the dock now, so it is no longer being drawn and does
        // not need to be woken by the dock's frame. `on_removed` set its
        // `removed` flag, which the layout event would otherwise prune it with;
        // this list is what keeps it, so clear the flag before that event runs.
        if let Ok(terminal) = view.clone().downcast::<TerminalPanel>() {
            terminal.update(cx, |panel, _| panel.removed = false);
        }
        let step = px(24.0) * self.floating.len() as f32;
        self.floating.push(FloatingPane {
            view,
            origin: gpui::Point::new(px(64.0) + step, px(64.0) + step),
            grab: None,
        });
        // Whatever left the dock may have been the last panel there, in which
        // case the dock now looks empty. That is not the end of the window while
        // this pane is on screen, and `on_dock_event` already decides on both
        // lists together — the dock's layout event it fires is only queued by
        // `remove_panel`, so the pane above is in `floating` by the time it runs.
        cx.notify();
    }

    /// Put a floating pane back into the dock, at whatever the drag landed on.
    ///
    /// `landing` is the dock's own report of a host-owned drop: the tab group
    /// under the pointer and which edge of it, or no edge for its middle, which
    /// merges into that group as another tab.
    fn dock_panel(
        &mut self,
        panel: EntityId,
        landing: DropLanding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self
            .floating
            .iter()
            .position(|pane| pane.view.entity_id() == panel)
        else {
            return;
        };
        let view = self.floating.remove(ix).view;
        match view.downcast::<TerminalPanel>() {
            Ok(terminal) => self.dock.update(cx, |dock, cx| {
                apply_drop(dock, terminal, landing, window, cx);
            }),
            Err(view) => {
                if let Ok(files) = view.downcast::<FilesPanel>() {
                    self.dock.update(cx, |dock, cx| {
                        apply_drop(dock, files, landing, window, cx);
                    });
                }
            }
        }
        cx.notify();
    }

    /// A dragged floating pane was released over the dock.
    ///
    /// `DockEvent::DragDrop` arrives once, on the release, and only when the
    /// release was over one of the dock's groups — so this is both the report
    /// of where it landed and the signal that it landed at all. That is why the
    /// drop is applied here rather than from the pane's own mouse-up: nothing
    /// tells the pane which group it is over (the drop indicator is drawn
    /// inside the dock from a state it never exposes), and this event does not
    /// exist at all for a release somewhere else, which is exactly the release
    /// that should leave the pane floating.
    ///
    /// Docking needs Shift held. The drag's other job is just to move the pane,
    /// and a pane let go over the dock is far more often being repositioned
    /// than put back, so the release that means "put it back" is the one the
    /// user says so on. Without Shift the event is ignored and the pane stays
    /// where it was dropped.
    fn on_drop_target(&mut self, event: &DockEvent, window: &mut Window, cx: &mut Context<Self>) {
        let DockEvent::DragDrop { item, target } = event else {
            return;
        };
        let Some(drag) = item.value().downcast_ref::<FloatingDrag>() else {
            return;
        };
        // The mouse-up set `window`'s modifiers before this event was emitted,
        // and nothing else runs in between, so this is the Shift state at the
        // release. `DockEvent` carries no modifiers of its own.
        if !window.modifiers().shift {
            return;
        }
        // The dock's `DropTarget` cannot be built outside the dock, so the two
        // facts it carries are unpacked here and the rest of the workspace works
        // with its own copy.
        self.dock_panel(
            drag.panel,
            DropLanding {
                node: target.node(),
                placement: target.placement(),
            },
            window,
            cx,
        );
    }

    /// Close the window if nothing is left in it.
    ///
    /// "Nothing" means neither a docked pane nor a floating one. A pane popped
    /// out is still on screen, so it counts; the dock alone emptying is not the
    /// end of the window.
    fn close_window_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_empty() && self.dock.read(cx).is_empty(DockPlacement::Center, cx) {
            window.remove_window();
        }
    }

    /// Something the dock reported — its layout changed, or a host-owned drag
    /// resolved a place to land.
    ///
    /// Both come through the one subscription because the dock has a single
    /// event type. The layout half is where a removed terminal is forgotten and
    /// where an emptied dock closes the window; those come from here rather
    /// than from the removal itself because a pane can leave many ways — its
    /// close button, its child exiting, or a drag — and only the dock sees all
    /// of them.
    fn on_dock_event(
        &mut self,
        _dock: &Entity<DockArea>,
        event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_drop_target(event, window, cx);
        self.terminals.retain(|terminal| !terminal.read(cx).removed);
        // Not `dock.is_empty` alone: floating a pane *out* of the dock empties
        // the dock while the pane is still on screen, so the same "both are
        // empty" rule the deferred path uses has to apply here too. Deciding on
        // the dock alone closed the window the moment the last docked pane was
        // floated.
        self.close_window_if_empty(window, cx);
    }

    /// Route a keystroke to whichever pane holds the keyboard.
    ///
    /// The terminal claims every key while it is focused — including the arrows,
    /// which the file pane would otherwise take — and the event is stopped so it
    /// is not also typed by the input handler (`ls` → `llss`).
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let consumed = if let Some(terminal) = self.focused_terminal(window, cx) {
            terminal.update(cx, |terminal, cx| {
                terminal.handle_key(&event.keystroke, action_of(event), window, cx)
            })
        } else {
            false
        };
        if consumed {
            cx.stop_propagation();
            return;
        }
        if self.files.read(cx).focus_handle(cx).is_focused(window) {
            let consumed = self
                .files
                .update(cx, |files, cx| files.handle_key(event, cx));
            if consumed {
                cx.stop_propagation();
            }
        }
    }

    /// A key that came up. Only the terminal cares: a release is a keystroke of
    /// its own under the Kitty keyboard protocol.
    fn on_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(terminal) = self.focused_terminal(window, cx) {
            terminal.update(cx, |terminal, cx| {
                terminal.handle_key_up(&event.keystroke, window, cx)
            });
        }
    }

    /// The terminal panel that currently holds the keyboard, if any.
    fn focused_terminal(&self, window: &Window, cx: &App) -> Option<Entity<TerminalPanel>> {
        self.terminals
            .iter()
            .find(|terminal| terminal.read(cx).is_focused(window, cx))
            .cloned()
    }

    /// Open another terminal, in the directory the file pane is showing.
    ///
    /// This is how more than one terminal gets on screen: the dock can move and
    /// stack the panels it is given, but only the app can make a new one. No
    /// `beside`: the keyboard asked for a terminal, not for a place, so it lands
    /// beside the others.
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let terminal = Self::spawn_terminal(&shell, &cwd, window, cx);
        self.terminals.push(terminal.clone());
        self.dock.update(cx, |dock, cx| {
            open_panel(dock, terminal, None, window, cx);
        });
    }

    /// Open another file pane.
    pub fn new_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let files = cx.new(|cx| FilesPanel::new(cwd, cx));
        files.update(cx, |files, cx| files.reload(cx));
        self.dock.update(cx, |dock, cx| {
            open_panel(dock, files, None, window, cx);
        });
    }

    /// Open another terminal as a tab beside `panel` — the pane whose title bar
    /// asked. That is the whole of "several tabs in one panel, terminals and
    /// file panes mixed": a group is a list of panels and the dock does not care
    /// what they are, so pointing at a terminal's group puts the new pane in
    /// among the terminals.
    pub fn new_terminal_tab(
        &mut self,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let terminal = Self::spawn_terminal(&shell, &cwd, window, cx);
        self.terminals.push(terminal.clone());
        let beside = self.group_of(panel, cx);
        self.dock.update(cx, |dock, cx| {
            open_panel(dock, terminal, beside, window, cx);
        });
    }

    /// Open a file pane as a tab beside `panel`.
    pub fn new_files_tab(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let files = cx.new(|cx| FilesPanel::new(cwd, cx));
        files.update(cx, |files, cx| files.reload(cx));
        let beside = self.group_of(panel, cx);
        self.dock.update(cx, |dock, cx| {
            open_panel(dock, files, beside, window, cx);
        });
    }

    /// The tab group holding `panel`, if the dock still holds it.
    ///
    /// A pane can be closed between the click that named it and the action
    /// reaching here — the `+` menu dispatches through the window, so the tick
    /// is not the same one. `None` then, and the new pane falls back to a group
    /// of its own rather than vanishing.
    fn group_of(&self, panel: EntityId, cx: &App) -> Option<NodeId> {
        let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
        tree.find_panel_node(PanelId::from(panel))
    }
}

/// Put a pane into the dock where a drag landed.
///
/// A `DropTarget` is the dock's own answer to "where would this go": a tab
/// group, plus the edge it resolved, or `None` for the group's middle. So the
/// same gesture covers both ways to dock — dropping on the middle merges the
/// pane in as another tab (the same call the `+` makes), and dropping on an
/// edge splits a new group off in that direction.
///
/// [`open_panel`] is still what merges, because the activation it has to undo
/// applies to the first group either way; it just has to be told *which*
/// group, so the merge passes the target's node and the split names it too.
fn apply_drop<P: ComponentPanel>(
    dock: &mut DockArea,
    panel: Entity<P>,
    landing: DropLanding,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    // A landing with no edge is the group's middle: merge in, as another tab of
    // that group. An edge carves out a new group in that direction. Either way
    // the node is the dock's own answer to which group was under the pointer.
    let DropLanding { node, placement } = landing;
    match placement {
        Some(placement) => {
            let id = PanelId::from(panel.entity_id());
            dock.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx);
            dock.move_panel(
                id,
                InsertTarget::Split {
                    node,
                    placement,
                    size: None,
                },
                window,
                cx,
            );
        }
        None => open_panel(dock, panel, Some(node), window, cx),
    }
}

/// Put a freshly made panel in the dock: in `beside`'s tab group, or in a group
/// of its own beside the last one.
///
/// `beside` is what mixes the pane kinds: a group is a list of panels and the
/// dock does not care what they are, so pointing at a terminal's group puts a
/// file pane in among the terminals. Without one, two dock calls are needed,
/// because neither does the whole job — `add_panel_view` takes the view but
/// always merges into the *first* tab group (the file pane), so a second
/// terminal would become a tab over the listing, and `move_panel` can carve out
/// a new group but only for a panel the dock already holds.
///
/// Neither call can be dropped, but the first has a side effect that has to be
/// undone. `add_panel_view` inserts with `activate: true`, so it repoints the
/// first group's displayed tab at the new panel even when that panel is about
/// to be moved somewhere else; the move then relocates the panel and leaves the
/// index where the insert left it. The user sees a group they never touched
/// switch to a tab they did not ask for. See the restore at the end.
fn open_panel<P: ComponentPanel>(
    dock: &mut DockArea,
    panel: Entity<P>,
    beside: Option<NodeId>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let id = PanelId::from(panel.entity_id());
    let first = first_tab_group(dock);

    // What the first group was displaying, captured only when the new panel is
    // not headed for it. An insert *into* the first group is meant to display
    // the new tab, and restoring would undo that; the two intents are told
    // apart by comparing `beside` against `first`.
    let displaced = match (beside, first) {
        (Some(node), Some(first)) if node == first => None,
        (_, Some(first)) => active_panel_of(dock, first),
        (_, None) => None,
    };

    dock.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx);

    match beside {
        Some(node) => dock.move_panel(
            id,
            InsertTarget::Tabs {
                node,
                ix: None,
                activate: true,
            },
            window,
            cx,
        ),
        None => {
            let Some(target) = tab_groups(dock).last().copied() else {
                return;
            };
            dock.move_panel(
                id,
                InsertTarget::Split {
                    node: target,
                    placement: Placement::Right,
                    size: None,
                },
                window,
                cx,
            );
        }
    }

    // Undo the first group's stray activation, if the panel did not land there.
    // Compared first because `select_panel` is silent for a display that did not
    // move, and skipping it keeps a no-op edit out of the dock.
    if let (Some(node), Some(displaced)) = (first, displaced)
        && active_panel_of(dock, node) != Some(displaced)
    {
        dock.select_panel(displaced, window, cx);
    }
}

/// Every tab group in the center tree, in pre-order.
///
/// Pre-order is left-to-right, top-to-bottom layout order, which is what makes
/// the first and last entries the leftmost and rightmost groups.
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

/// The tab group the dock inserts into first: the leftmost, in a pre-order walk.
///
/// It is never named by the dock's own API — `add_panel_view` picks it — so a
/// caller that needs to know which group its registration touched has to find
/// it the same way the dock does.
fn first_tab_group(dock: &DockArea) -> Option<NodeId> {
    tab_groups(dock).first().copied()
}

/// The panel a tab group is displaying, by its place in the tree.
fn active_panel_of(dock: &DockArea, node: NodeId) -> Option<PanelId> {
    let tree = dock.layout(DockPlacement::Center)?;
    match tree.find_node(node)?.kind() {
        PaneRef::Tabs { panels, active_ix } => panels.get(active_ix).copied(),
        PaneRef::Split { .. } => None,
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_action(cx.listener(|workspace, _: &NewTerminal, window, cx| {
                workspace.new_terminal(window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &NewFiles, window, cx| {
                workspace.new_files(window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &ClosePanel, window, cx| {
                workspace.remove_panel(action.0, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &FloatPanel, window, cx| {
                workspace.float_panel(action.0, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                    workspace.new_terminal_tab(action.0, window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
                workspace.new_files_tab(action.0, window, cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child({
                // Built eagerly: the panes borrow `cx` while they are made, and
                // `children` would keep the iterator (and that borrow) alive.
                let floating: Vec<_> = self
                    .floating
                    .iter()
                    .enumerate()
                    .map(|(ix, pane)| floating_pane(pane, ix, cx))
                    .collect();
                div()
                    .relative()
                    .size_full()
                    .child(self.dock.clone())
                    .children(floating)
            })
    }
}

/// One floating pane: its frame at the stored origin, which is also what drags.
///
/// Layered over the dock rather than laid out beside it, so the panes
/// underneath keep their sizes and the floating one does not reflow them. The
/// frame is the drag handle — grabbing anywhere on it moves the pane, which is
/// what a floating window's title bar does — and the buttons inside stop the
/// click so a press on them is not also the start of a drag.
///
/// The same drag does two jobs, and the release decides which. The pane follows
/// the pointer while it moves, which is what a floating window's title bar does;
/// if it is let go over one of the dock's groups, the dock reports that as a
/// drop and the pane goes back in there. Let go anywhere else, there is no drop
/// event at all and it stays afloat where it was put.
///
/// `use<>` because the element borrows nothing from `cx`: the listeners it
/// builds are `'static`, so without it the returned `impl IntoElement` would
/// capture `cx`'s lifetime and could not be collected into a `Vec` in `render`.
fn floating_pane(
    pane: &FloatingPane,
    ix: usize,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let id = pane.view.entity_id();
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
        .border_color(rgb(0x4a4a56))
        .bg(rgb(0x1b1b21))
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
                .bg(rgb(0x26262e))
                .cursor_move()
                // The drag starts on the title bar, so a test that drives the
                // real pointer has to be able to point at it. One selector for
                // all of them because a test floats one pane.
                .debug_selector(|| "floating-title".to_string())
                // The payload is what carries this pane across to the dock. It
                // has to be an `AnyDrag` and not the bare struct inside it: the
                // dock's handlers are registered as `on_drag_move::<AnyDrag>` /
                // `on_drop::<AnyDrag>`, and both gate on the *dragged value's*
                // type id, so a drag of any other type is skipped without a
                // word — no drop indicator, no report, no drop.
                .on_drag(AnyDrag::new(FloatingDrag { panel: id }), |_, _, _, cx| {
                    cx.new(|_| Empty)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |workspace, event: &MouseDownEvent, _window, _cx| {
                        // Where on the pane the pointer came down. Subtracted
                        // from every move so the pane tracks the pointer instead
                        // of snapping its corner to it.
                        if let Some(pane) = workspace.floating.get_mut(ix) {
                            let grab = event.position - pane.origin;
                            pane.grab = Some(grab);
                        }
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xc8c8d2))
                        .child(floating_title(pane, cx)),
                )
                .child(floating_title_suffix(id)),
        )
        .on_drag_move(cx.listener(
            move |workspace, event: &DragMoveEvent<AnyDrag>, _window, cx| {
                // One listener per floating pane. Only the one whose title bar
                // was grabbed has an offset, and only the topmost of the panes
                // under the pointer can be; checking the index first means a
                // drag that passes over a pane it did not start on is ignored.
                let Some(pane) = workspace.floating.get_mut(ix) else {
                    return;
                };
                let Some(grab) = pane.grab else {
                    return;
                };
                pane.origin = event.event.position - grab;
                cx.notify();
            },
        ))
        // Fires on the release. The pane keeps the position the drag left it
        // at — where it was put — and the release that docks it is the dock's
        // own drop event, which arrives only if the release was over a group.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |workspace, _event: &MouseUpEvent, _window, cx| {
                if let Some(pane) = workspace.floating.get_mut(ix) {
                    pane.grab = None;
                    cx.notify();
                }
            }),
        )
        .child(div().flex_1().min_h_0().child(pane.view.clone()))
}

/// A floating pane's label: the terminal's own title, or the file pane's name.
///
/// Read from the view rather than carried alongside it, so the label stays a
/// property of the pane and not a second copy that can drift.
fn floating_title(pane: &FloatingPane, cx: &mut App) -> String {
    let view = pane.view.clone();
    match view.downcast::<TerminalPanel>() {
        Ok(terminal) => {
            let title = terminal
                .read(cx)
                .shell_title(cx)
                .filter(|t| !t.trim().is_empty());
            title.unwrap_or_else(|| shell_label(terminal.read(cx).shell()).to_string())
        }
        Err(view) => {
            if view.downcast::<FilesPanel>().is_ok() {
                "files".to_string()
            } else {
                "pane".to_string()
            }
        }
    }
}

/// The action a key-down carries, from whether the platform marked it held.
///
/// gpui reports a key that is already down as another key-down with `is_held`
/// set; that is the platform's own repeat detection, passed through rather than
/// re-derived from a timer.
fn action_of(event: &KeyDownEvent) -> termfiles_terminal::KeyAction {
    if event.is_held {
        termfiles_terminal::KeyAction::Repeat
    } else {
        termfiles_terminal::KeyAction::Press
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ClosePanel, DropLanding, FilesPanel, FloatPanel, FloatingPane, HOST_DRAG_SESSION,
        Workspace, active_panel_of, apply_drop, dock_area, docked_title_suffix,
        drop_indicator_visible, first_tab_group, floating_title_suffix, grid_for, open_panel,
        shell_label, tab_groups,
    };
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
                docked_title_suffix(self.label).into_any_element()
            } else {
                floating_title_suffix(self.label).into_any_element()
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("tab-test", window, cx);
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
                open_panel(dock, third, Some(right_group), window, cx);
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("drop-test", window, cx);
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
                apply_drop(
                    dock,
                    dropped,
                    DropLanding {
                        node: left_group,
                        placement: None,
                    },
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("drop-test", window, cx);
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
            let node = first_tab_group(dock.read(cx)).expect("the only group");

            let dropped = cx.new(|cx| Stub::new("dropped", cx));
            dock.update(cx, |dock, cx| {
                apply_drop(
                    dock,
                    dropped,
                    DropLanding {
                        node,
                        placement: Some(Placement::Right),
                    },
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

    // ---- a floating pane is closed by dropping it from the floating list ----

    /// Closing a floating pane drops it, and does not go looking for it in the dock.
    ///
    /// The pane was removed from the dock when it floated, so a close that only
    /// consults `dock.panel(id)` finds nothing and silently does nothing — the ×
    /// on a floating pane did not work at all. A docked pane is kept alongside so
    /// that the window survives the close and there is something left to assert.
    #[gpui::test]
    fn closing_a_floating_pane_removes_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("float-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

        let (workspace, floating) = cx.update(|window, cx| {
            let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            let workspace = cx.new(|_cx| Workspace {
                dock: dock.clone(),
                files: docked.clone(),
                terminals: Vec::new(),
                floating: vec![FloatingPane {
                    view: gpui::AnyView::from(floating.clone()),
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("float-test", window, cx);
            DockHost { dock }
        });
        let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

        let workspace = cx.update(|window, cx| {
            let only = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
            let layout = DockLayout::tabs().panel_view(panel_handle(only.clone()), cx);
            dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
            cx.new(|_cx| Workspace {
                dock: dock.clone(),
                files: only.clone(),
                terminals: Vec::new(),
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });

        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("drag-dock-test", window, cx);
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
                dock,
                files: docked.clone(),
                terminals: Vec::new(),
                floating: vec![FloatingPane {
                    view: gpui::AnyView::from(floating.clone()),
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let (dock, _skin) = dock_area("dock-panel-test", window, cx);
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

        let node = cx
            .update(|_window, cx| first_tab_group(dock.read(cx)).expect("the docked pane's group"));

        let workspace = cx.update(|window, cx| {
            let workspace = cx.new(|_cx| Workspace {
                dock: dock.clone(),
                files: docked.clone(),
                terminals: Vec::new(),
                floating: vec![FloatingPane {
                    view: gpui::AnyView::from(floating.clone()),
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
}
