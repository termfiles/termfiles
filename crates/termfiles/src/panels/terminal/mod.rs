//! A terminal as a dock panel: the shell, its screen, and the loop that reads
//! the shell's output.
//!
//! This module is the panel itself: building it, reading the output, keys,
//! and drawing it. [`mouse`] is the mouse on it, [`text`] text in and out
//! (copying, pasting, dropped paths), and [`moves`] its shell's moves.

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

use termfiles_files::{DraggedFiles, home_dir};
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
    AttachTo, OpenLinkedFiles, OpenLinkedTerminal, SendMovesTo, SplitPane, ToggleImmutableGroup,
};
use crate::layout;
use crate::settings::{Settings, TerminalSettings};
use crate::shells::{Start, typed_paths};

use super::chrome::docked_title_suffix;
use super::link::{Link, Member, ShellCd};
use super::panel::WindowPanel;
use super::workspace::Workspace;

mod mouse;
mod moves;
#[cfg(test)]
pub(in crate::panels) use moves::READ_BY_HAND;
mod text;

use mouse::{MouseGrab, drag_listener};

/// How much output one frame may consume from a busy shell.
///
/// Bounded because the painter, not the parser, is what costs: draining the
/// whole channel before each paint lets a fast producer make the amount to draw
/// grow with the backlog, so the screen falls further behind with every frame.
const MAX_CHUNKS_PER_FRAME: usize = 64;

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

impl EventEmitter<PanelEvent> for TerminalPanel {}

/// Raised once when a terminal's child process has ended, so the workspace
/// closes the panel.
pub struct TerminalExited;

impl EventEmitter<TerminalExited> for TerminalPanel {}

/// Raised when a linked terminal's shell has changed directory, with where
/// it is now.
pub struct TerminalMoved(pub PathBuf);

impl EventEmitter<TerminalMoved> for TerminalPanel {}

/// Raised when a terminal's shell has got to a directory another pane asked
/// it to: not a move of its own to pass on, but where it is is still
/// news (for an archive it has left; see [`crate::archives`]).
pub struct TerminalArrived;

impl EventEmitter<TerminalArrived> for TerminalPanel {}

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

    /// Start its shell again, in the directory it was last in, in place of
    /// the one that ended: for a tab an immutable group keeps (see
    /// `panels::immutable`). The panel stays the same, with its links and
    /// the panes attached to it.
    pub(in crate::panels) fn restart(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), anyhow::Error> {
        let start = crate::shells::start_for(&self.shell);
        let link_env = ShellCd::env(cx.entity_id());
        let env: Vec<_> = link_env
            .iter()
            .chain(&start.env)
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let cwd = self.last_cwd.clone().or_else(|| self.start_dir.clone());
        let mut pane = TerminalPane::with_env(
            &self.shell,
            &start.args,
            cwd.as_deref(),
            &env,
            self.pty_size,
        )?;
        let theme = &Settings::get(cx).theme;
        pane.set_default_colors(
            rgb8(theme.foreground),
            rgb8(theme.background),
            rgb8(theme.cursor),
        );
        self.pane = cx.new(|_| pane);
        self.shell_cd = ShellCd::default();
        self.start_pump(window, cx);
        cx.notify();
        Ok(())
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
        #[cfg(test)]
        if moves::READ_BY_HAND.get() {
            return;
        }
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
        let locked = super::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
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
                let group_lock = super::immutable::group_lock(&workspace, this, cx);
                // The actions go to the terminal the menu was opened on, and its
                // key bindings show beside them.
                menu.action_context(focus.clone())
                    .menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                    .menu("Paste", Box::new(Paste))
                    .separator()
                    .menu("Select All", Box::new(SelectAll))
                    .separator()
                    .menu(
                        "Open Linked Terminal",
                        Box::new(OpenLinkedTerminal(this.into())),
                    )
                    .menu(
                        "Open Linked File Pane",
                        Box::new(OpenLinkedFiles(this.into())),
                    )
                    .menu_with_disabled("Split", Box::new(SplitPane(this.into())), !can_split)
                    .separator()
                    .menu("Send Moves To…", Box::new(SendMovesTo(this.into())))
                    .menu("Attach To…", Box::new(AttachTo(this.into())))
                    .when_some(group_lock, |menu, (node, immutable)| {
                        menu.separator().menu(
                            super::immutable::lock_label(immutable),
                            Box::new(ToggleImmutableGroup(node.into())),
                        )
                    })
            })
            .into_any_element()
    }
}

impl WindowPanel for TerminalPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, cx: &App) -> String {
        format!("Terminal “{}”", self.label(cx))
    }

    fn floating_title(&self, cx: &App) -> String {
        self.label(cx)
    }

    /// Where the shell is now, or failing that where it started, with the
    /// shell a layout asked for.
    fn layout_pane(&self, cx: &App) -> Option<layout::Pane> {
        let dir = self
            .pane
            .read(cx)
            .cwd()
            .or_else(|| self.start_dir.clone())
            .or_else(home_dir)?;
        Some(layout::Pane::Terminal {
            // Through the archive, for a mount, as a file pane saves it.
            dir: super::files::FilesPanel::shown(&dir, cx),
            shell: self.layout_shell.clone(),
        })
    }

    fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    fn member(this: &Entity<Self>) -> Option<Member> {
        Some(Member::from(this))
    }
}
