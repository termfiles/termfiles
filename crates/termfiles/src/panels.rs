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

use gpui::prelude::*;
use gpui::{
    Action, App, AppContext, AsyncWindowContext, Bounds, Context, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, KeyUpEvent, Pixels, Render, ScrollDelta,
    ScrollWheelEvent, Task, WeakEntity, Window, div, px, rgb,
};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    BasePanel, DockArea, DockEvent, DockLayout, DockPlacement, DockSkin, InsertTarget, NodeId,
    PaneRef, Panel as ComponentPanel, PanelEvent, PanelId, panel_handle,
};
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

/// The close (×) control both panes put at the end of their title bar.
///
/// A hand-rolled button rather than the dock's own: that one refuses to appear
/// in a dock's last tab group, which is exactly the pane the user asked to be
/// able to close.
fn close_button(panel: EntityId) -> impl IntoElement {
    div()
        .id("panel-close")
        .debug_selector(|| "panel-close".to_string())
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(0x9a9aa5))
        .hover(|style| style.bg(rgb(0x3a3a44)).text_color(rgb(0xe4e4ea)))
        .cursor_pointer()
        .child("×")
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            // `window`, not `cx`: `App::dispatch_action` reaches the active
            // window through `WindowHandle::update`, and doing that from inside
            // this click's own dispatch re-enters the window and is refused
            // (it logs "window not found" and does nothing). This form defers
            // the dispatch to the next tick, once the click is done.
            window.dispatch_action(Box::new(ClosePanel(panel)), cx);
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
        Some(close_button(cx.entity_id()))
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
        Some(close_button(cx.entity_id()))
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

/// The window's contents: a dock with the file pane and one or more terminals.
pub struct Workspace {
    dock: Entity<DockArea>,
    /// The listing the workspace was built with. New terminals start in its
    /// directory, so this is the *original* pane: any file pane the user opens
    /// later is the dock's to track, and this one cannot be the window's last
    /// content while it is still here.
    files: Entity<FilesPanel>,
    terminals: Vec<Entity<TerminalPanel>>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cwd = home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let files = cx.new(|cx| FilesPanel::new(cwd.clone(), cx));

        let (dock, _skin) = DockSkin::dock_area("termfiles", Some(1), window, cx);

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
        };
        // The listing is read once the panel exists, and the keyboard starts on
        // the terminal.
        workspace.files.update(cx, |files, cx| files.reload(cx));
        workspace.terminals[0].update(cx, |terminal, cx| {
            terminal.take_focus(window, cx);
        });

        // One listener catches every removal, whatever asked for it: a pane's
        // own close button, or a terminal whose child exited.
        let dock = workspace.dock.clone();
        cx.subscribe_in(&dock, window, Workspace::on_dock_layout_changed)
            .detach();
        workspace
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
    /// does not say which — so the view is recovered from the dock and cast,
    /// because `remove_panel` takes the entity itself.
    fn remove_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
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

    /// The dock's layout changed — a pane left, or one was rearranged.
    ///
    /// This is where a removed terminal is forgotten and where an emptied dock
    /// closes the window. Both come from here rather than from the removal
    /// itself because a pane can leave many ways: its close button, its child
    /// exiting, or a drag, and only the dock sees all of them.
    fn on_dock_layout_changed(
        &mut self,
        _dock: &Entity<DockArea>,
        _event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminals.retain(|terminal| !terminal.read(cx).removed);
        if self.dock.read(cx).is_empty(DockPlacement::Center, cx) {
            window.remove_window();
        }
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
    /// stack the panels it is given, but only the app can make a new one.
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let terminal = Self::spawn_terminal(&shell, &cwd, window, cx);
        self.terminals.push(terminal.clone());
        self.dock.update(cx, |dock, cx| {
            open_beside(dock, terminal, Placement::Right, window, cx);
        });
    }

    /// Open another file pane.
    pub fn new_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.files.read(cx).pane().read(cx).cwd.clone();
        let files = cx.new(|cx| FilesPanel::new(cwd, cx));
        files.update(cx, |files, cx| files.reload(cx));
        self.dock.update(cx, |dock, cx| {
            open_beside(dock, files, Placement::Right, window, cx);
        });
    }
}

/// Put a freshly made panel in a tab group of its own, beside the last one.
///
/// Two dock calls, because neither does the whole job. `add_panel_view` takes
/// the view but always merges into the *first* tab group — the file pane — so a
/// second terminal would become a tab over the listing. `move_panel` can carve
/// out a new group, but only for a panel the dock already holds. Register
/// first, then move: the panel ends up beside `target` instead of inside it.
fn open_beside<P: ComponentPanel>(
    dock: &mut DockArea,
    panel: Entity<P>,
    placement: Placement,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let id = PanelId::from(panel.entity_id());
    dock.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx);
    let Some(target) = last_tab_group(dock) else {
        return;
    };
    dock.move_panel(
        id,
        InsertTarget::Split {
            node: target,
            placement,
            size: None,
        },
        window,
        cx,
    );
}

/// The tab group furthest along the center tree, which is where a new pane
/// wants to land.
///
/// Pre-order walk, so the last one seen is the rightmost group in the layout.
fn last_tab_group(dock: &DockArea) -> Option<NodeId> {
    let tree = dock.layout(DockPlacement::Center)?;
    let mut found = None;
    tree.root().walk(&mut |node| {
        if matches!(node.kind(), PaneRef::Tabs { .. }) {
            found = Some(node.id());
        }
    });
    found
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
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(self.dock.clone())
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
    use super::{ClosePanel, close_button, grid_for, shell_label};
    use gpui::{
        Context, EntityId, FocusHandle, InteractiveElement, IntoElement, Modifiers, MouseButton,
        ParentElement, Render, Styled, TestAppContext, Window, div, px, size,
    };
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

    /// The close button asks the workspace to close *that* pane.
    ///
    /// The button dispatches an action rather than reaching the workspace
    /// directly, and it dispatches it through the *window* rather than the
    /// context. That matters: `App::dispatch_action` reaches the active window
    /// with `WindowHandle::update`, which is refused while the click that would
    /// make the call is still being dispatched — the failure logs a bare
    /// `window not found` and the pane stays put. So the click is simulated for
    /// real here, and the assertion is that the workspace is asked at all, and
    /// asked about the right pane.
    #[gpui::test]
    fn clicking_the_close_button_asks_to_close_its_own_pane(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        /// A view that stands in for the workspace: it draws one close button
        /// and records which pane that button asked to close.
        struct Probe {
            asked: Rc<Cell<Option<EntityId>>>,
            focus: FocusHandle,
        }

        impl Render for Probe {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .track_focus(&self.focus)
                    .on_action(cx.listener(|probe, action: &ClosePanel, _window, _cx| {
                        probe.asked.set(Some(action.0));
                    }))
                    .child(close_button(cx.entity_id()))
            }
        }

        let asked = Rc::new(Cell::new(None));
        let (view, cx) = cx.add_window_view({
            let asked = asked.clone();
            move |window, cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                Probe { asked, focus }
            }
        });
        cx.run_until_parked();

        let button = cx
            .debug_bounds("panel-close")
            .expect("the pane drew its close button");
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        assert_eq!(
            asked.get(),
            Some(view.entity_id()),
            "the close button must ask to close the pane it was drawn on"
        );
    }
}
