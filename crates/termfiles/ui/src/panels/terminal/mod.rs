//! A terminal as a dock panel: the shell, its screen, and the loop that reads
//! the shell's output.
//!
//! This module is the panel itself: building it, reading the output, keys,
//! and drawing it. [`mouse`] is the mouse on it, [`bars`] dragging the bars
//! that say how far it is scrolled, [`heights`] dragging a block's edge,
//! [`buttons`] the buttons of a block, [`timing`] the time a command has run,
//! [`hyperlinks`]
//! the links in its text, [`text`] text in and out
//! (copying, pasting, dropped paths), [`folding`] folding a command's
//! output, [`search`] its search bar, and [`moves`] its shell's moves.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, DispatchPhase, Edges, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollDelta, ScrollWheelEvent, Subscription,
    Task, WeakEntity, Window, canvas, div, px, rgb,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};

use termfiles_files_ui::home_dir;
use termfiles_files_ui::{DragPreview, Dragged, FilesStyle, Origin};
use termfiles_protocol::shells::Start;
use termfiles_protocol::work;
use termfiles_terminal_protocol::{
    Blocks, Command, Hyperlink, KeyAction, MouseAction, MouseButton as TermMouseButton, MouseInput,
    PointerPos, Rgb8, Size,
};
use termfiles_terminal_ui::{
    CellMetrics, Exited, OutputTaken, TerminalElement, TerminalPane, TerminalStyle, mods_from,
};

use crate::actions::context;
use crate::actions::terminal::{
    Copy, CopyLastOutput, CopyLink, CopyOutput, OpenLink, Paste, SaveLastOutput, SaveOutput,
    ScrollToNextPrompt, ScrollToPreviousPrompt, Search, SearchOutput, SelectAll, StopSavingOutput,
};
use crate::layout;
use crate::settings::Settings;
use crate::work::Core;

use super::dock::chrome::docked_title_suffix;
use super::drops::drop_area;
use super::link::{Link, Member, ShellCd};
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;

mod bars;
mod buttons;
mod folding;
mod heights;
pub mod hyperlinks;
mod mouse;
mod moves;
mod outputs;
mod saving;
mod search;
#[cfg(feature = "testing")]
pub use moves::READ_BY_HAND;
pub use saving::FollowedOutput;
mod text;
mod timing;

use hyperlinks::Hyperlinks;
use mouse::{MouseGrab, drag_listener};

/// The program a new terminal runs: `[terminal] shell`, else nushell, whatever
/// `$SHELL` says — nushell runs a script that lets its linked panes move it (see
/// `termfiles_core::shells`). A terminal whose shell will not start falls back to
/// `/bin/sh`.
pub fn default_shell(cx: &App) -> String {
    crate::settings::get(cx)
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

/// The terminal's font and how its cursor blinks, from `[terminal]`, how its
/// selection looks, from `[theme.terminal.selection]`, and the colors of
/// what is found, from `[theme.terminal.search]`, and of commands' blocks, from
/// `[theme.terminal.command]`.
fn terminal_style(
    Settings {
        terminal: settings,
        theme,
        ..
    }: &Settings,
) -> TerminalStyle {
    TerminalStyle {
        font_family: settings.font.family.clone().into(),
        font_size: px(settings.font.size),
        line_height_factor: settings.font.line_height,
        cursor_blink: Duration::from_millis(settings.cursor.blink.into()),
        selection: Hsla::from(rgb(theme.terminal_selection))
            .opacity(theme.terminal_selection_opacity),
        selection_radius: px(theme.terminal_selection_radius),
        found: gpui::rgba(theme.terminal_search_match).into(),
        found_current: gpui::rgba(theme.terminal_search_current).into(),
        running: gpui::rgba(theme.terminal_command_running).into(),
        succeeded: gpui::rgba(theme.terminal_command_succeeded).into(),
        failed: gpui::rgba(theme.terminal_command_failed).into(),
        other: { theme.terminal_command_other }.map(|color| gpui::rgba(color).into()),
        ..TerminalStyle::default()
    }
}

/// The grid a laid-out area implies.
pub fn grid_for(metrics: &CellMetrics, area: Bounds<Pixels>) -> Size {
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
pub fn shell_label(program: &str) -> &str {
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
    pub pane: Entity<TerminalPane>,
    pub focus: FocusHandle,
    pub style: TerminalStyle,
    pub metrics: CellMetrics,
    /// The space around the grid, in the terminal's background.
    padding: Edges<Pixels>,
    /// The grid the emulator last agreed to, so a resize that does not move a
    /// whole cell does not ask the child to redraw.
    pty_size: Size,
    /// Where the grid was last laid out, captured during prepaint (whose hook
    /// gets the app context, not this view's — hence the shared cell).
    pub area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// What the pane tells: that it changed, output taken in, and its end.
    pane_events: [Subscription; 3],
    /// The program this panel runs, for the tab label.
    shell: String,
    /// The shell a layout asked for, which saving the layout keeps; `None`
    /// for the configured one, so a saved layout follows the config.
    pub layout_shell: Option<String>,
    /// Where the shell started, for when its directory now cannot be read.
    pub start_dir: Option<PathBuf>,
    /// How its layout gave where it starts (`dir`, `default-dir` or
    /// `"$args.N"`), which a saved layout gives the same way; a pane no
    /// layout started is saved with `default-dir`.
    pub layout_dir: layout::PaneDir,
    /// Who a button press on the grid went to, until it is released.
    ///
    /// Decided once, at the press, so a gesture cannot start as a report to
    /// the child and end as a selection (or the other way round) because the
    /// child switched modes or Shift was released halfway.
    grab: Option<MouseGrab>,
    /// Where a selecting drag last had the pointer, which may be outside
    /// the pane; `None` until it first moves.
    drag_at: Option<gpui::Point<Pixels>>,
    /// The output a selecting drag began in, if only some of it is shown,
    /// told by `OutputWindow::output`: the drag scrolls it. See
    /// [`outputs`].
    drag_output: Option<usize>,
    /// Scrolls a selecting drag held past the top or bottom; dropped, which
    /// stops it, when the drag ends. See [`Self::start_edge_scroll`].
    edge_scroll: Option<Task<()>>,
    /// Moves the view a frame at a time while the wheel glides; see
    /// [`Self::glide_by`].
    glider: Option<Task<()>>,
    /// Rows moving after a fold; see [`Self::send_fold`].
    moving: Option<folding::Move>,
    /// Draws moving rows frame by frame.
    mover: Option<Task<()>>,
    /// Wheel and touchpad scrolling not yet applied: the remainder of a
    /// row, or the pixel offset for smooth scrolling.
    wheel: mouse::Wheel,
    /// The output scrolled on its own, if one is.
    output_scroll: Option<outputs::OutputScroll>,
    /// What the wheel is scrolling; see [`Self::scroll_output_under`].
    gesture: Option<outputs::Gesture>,
    /// What one of a block's buttons copied just now.
    copied: Option<buttons::Copied>,
    /// The search bar, while it is open; see [`search`].
    search: Option<search::SearchBar>,
    /// How it searches, kept for the next one.
    search_options: search::SearchOptions,
    /// The outputs being saved as they are printed; see [`saving`].
    savings: Vec<saving::Saving>,
    /// Has the last of them written as the pane is closed.
    _save_last: Subscription,
    /// Draws a running command's time again; see [`timing`].
    turning: Option<Task<()>>,
    /// The links in the text, as the pointer is on them.
    pub hyperlinks: Hyperlinks,
    /// Asking the shell to change directory, for a linked pane.
    shell_cd: ShellCd,
    /// The panes this one is linked with, if any.
    pub link: Option<Link>,
    /// The workspace holding the pane, which knows what is sent to it.
    /// Set once the workspace has made the pane; a pane made on its own (in
    /// a test) has none, and offers no split.
    pub workspace: WeakEntity<Workspace>,
    /// In a hidden group, and so not drawn.
    pub hidden: bool,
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
/// news (for an archive it has left; see `termfiles_core::archives`).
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
        let settings = crate::settings::get(cx);
        let style = terminal_style(settings);
        let metrics = CellMetrics::measure_in(&style, cx);
        let [top, mut right, bottom, mut left] = settings.terminal.padding.map(px);
        if settings.terminal.blocks {
            left += termfiles_terminal_ui::blocks::INSET;
            right += termfiles_terminal_ui::blocks::INSET + termfiles_terminal_ui::blocks::LANE;
        }
        let pty_size = grid_for(&metrics, window.bounds());
        // The child is started first: it is the fallible step, and `cx.new`
        // cannot hand a `Result` back.
        let shell_cd = ShellCd::new(cx.entity_id(), cx);
        let link_env = shell_cd.env(cx.entity_id());
        let env: Vec<_> = link_env
            .iter()
            .chain(&start.env)
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let make = crate::pane_makers::PaneMakers::get(cx).terminal;
        let pane = make(program, &start.args, cwd, &env, pty_size, cx)?;
        Self::set_defaults(&pane, cx);
        Ok(Self {
            pane_events: Self::hear(&pane, cx),
            pane,
            focus: cx.focus_handle(),
            style,
            metrics,
            padding: Edges {
                top,
                right,
                bottom,
                left,
            },
            pty_size,
            area: Rc::new(Cell::new(None)),
            shell: program.to_string(),
            layout_shell: None,
            start_dir: cwd.map(Path::to_path_buf),
            layout_dir: layout::PaneDir::at_home(home_dir().as_deref()),
            grab: None,
            drag_at: None,
            drag_output: None,
            edge_scroll: None,
            glider: None,
            moving: None,
            mover: None,
            wheel: mouse::Wheel::default(),
            output_scroll: None,
            gesture: None,
            copied: None,
            search: None,
            search_options: search::SearchOptions::default(),
            savings: Vec::new(),
            _save_last: cx.on_release(|panel, cx| panel.stop_saving(cx)),
            turning: None,
            hyperlinks: Hyperlinks::default(),
            shell_cd,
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
    pub fn restart(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), anyhow::Error> {
        let start =
            Core::get(cx).ask(|answer| work::Command::ShellStart(self.shell.clone(), answer));
        let link_env = self.shell_cd.env(cx.entity_id());
        let env: Vec<_> = link_env
            .iter()
            .chain(&start.env)
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let cwd = self.last_cwd.clone().or_else(|| self.start_dir.clone());
        let make = crate::pane_makers::PaneMakers::get(cx).terminal;
        let pane = make(
            &self.shell,
            &start.args,
            cwd.as_deref(),
            &env,
            self.pty_size,
            cx,
        )?;
        Self::set_defaults(&pane, cx);
        self.pane_events = Self::hear(&pane, cx);
        self.pane = pane;
        self.shell_cd = ShellCd::new(cx.entity_id(), cx);
        self.search_again(cx);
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
    pub fn label(&self, cx: &App) -> String {
        self.pane
            .read(cx)
            .title()
            .filter(|title| !title.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| shell_label(&self.shell).to_string())
    }

    /// Give the pane the colors and the cursor the settings say, which a
    /// program in it may change.
    fn set_defaults(pane: &Entity<TerminalPane>, cx: &mut App) {
        let settings = crate::settings::get(cx);
        let cursor = Command::SetDefaultCursor {
            shape: settings.terminal.cursor.shape,
            blinking: settings.terminal.cursor.blink > 0,
        };
        let blocks = Command::SetBlocks(settings.terminal.blocks.then_some(Blocks {
            output_rows: settings.terminal.output_rows,
            trims_prompts: settings.terminal.trim_prompt,
        }));
        let theme = &settings.theme;
        let colors = Command::SetDefaultColors {
            foreground: rgb8(theme.terminal_foreground),
            background: rgb8(theme.terminal_background),
            cursor: rgb8(theme.terminal_cursor),
        };
        pane.update(cx, |pane, cx| {
            pane.send(colors, cx);
            pane.send(cursor, cx);
            pane.send(blocks, cx);
        });
    }

    /// Hear what `pane` tells: that there is something to draw, output
    /// taken in, which may have moved the shell, and the end of it, which
    /// closes the panel the way a shell exits on `Ctrl-D`.
    fn hear(pane: &Entity<TerminalPane>, cx: &mut Context<Self>) -> [Subscription; 3] {
        [
            // The dock draws a panel as it last was until the panel itself
            // says it changed: its pane saying so (the cursor blinks) is
            // not enough.
            cx.observe(pane, |_, _, cx| cx.notify()),
            cx.subscribe(pane, |panel, _, _: &OutputTaken, cx| {
                panel.notice_move(cx);
                panel.offer_cd(cx);
                panel.find_hyperlink(cx);
                cx.notify();
            }),
            // With no window to do it in: the window may be hidden.
            cx.subscribe(pane, |_, _, _: &Exited, cx| {
                cx.notify();
                cx.refresh_windows();
                cx.emit(TerminalExited);
            }),
        ]
    }

    /// Start reading the shell's output into the screen.
    ///
    /// Separate from [`Self::new`] because a background read loop started at
    /// construction is a side thread, which a test scheduler refuses.
    pub fn start_pump(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "testing")]
        if moves::READ_BY_HAND.get() {
            return;
        }
        self.pane
            .update(cx, |pane, cx| pane.send(Command::StartReading, cx));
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
            self.pane
                .update(cx, |terminal, cx| terminal.send(Command::Resize(size), cx));
        }
    }

    /// Send a key to the child. The terminal owns every key while it is
    /// focused and running — the arrows included — and stops the event so the
    /// input handler does not type it a second time (`ls` → `llss`).
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed in the search bar is the bar's.
        if !self.pane.read(cx).is_running() || self.search_focused(window, cx) {
            return;
        }
        self.pane.update(cx, |terminal, cx| {
            terminal.key(&event.keystroke, key_action(event), cx)
        });
        cx.stop_propagation();
    }

    /// A release is a keystroke of its own under the Kitty keyboard protocol.
    fn on_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focused(window, cx) {
            return;
        }
        self.pane.update(cx, |terminal, cx| {
            terminal.key_released(&event.keystroke, cx)
        });
    }

    pub fn scroll_to_previous_prompt(
        &mut self,
        _: &ScrollToPreviousPrompt,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroll_to_prompt(-1, cx);
    }

    pub fn scroll_to_next_prompt(
        &mut self,
        _: &ScrollToNextPrompt,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroll_to_prompt(1, cx);
    }

    /// The pixel offset the view is drawn at, for a smooth scroll.
    #[cfg(feature = "testing")]
    pub fn wheel_offset(&self) -> Pixels {
        self.wheel.offset()
    }

    /// Put a prompt at the top of the view, whole. With smooth scrolling
    /// the view glides there, from where a glide under way was going: a
    /// second press while the first glides goes on to the next prompt.
    fn scroll_to_prompt(&mut self, count: isize, cx: &mut Context<Self>) {
        if crate::settings::get(cx).terminal.scroll == crate::settings::Scrolling::Smooth {
            self.finish_glide(cx);
            let rows = self.pane.read(cx).rows_to_prompt(count);
            // Up by the part of a row drawn above, down by the rows.
            let distance = self.wheel.offset() - self.metrics.line_height * rows as f32;
            self.glide_by(distance, cx);
            return;
        }
        self.wheel.stop();
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::ScrollToPrompt(count), cx)
        });
        self.find_hyperlink(cx);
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
    /// So it is not offered, and the × termfiles puts in its tab is the way to close.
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
        let locked = super::dock::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &crate::settings::get(cx).theme,
        ))
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_size(cx);

        let screen = self.pane.read(cx).screen();
        let (background, at_live_end) = {
            let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
            (screen.background.to_hex(), screen.scroll_below == 0)
        };
        // Typing or output scrolled the view to the bottom, where there is
        // no row below to draw, so drop any pixel offset; but not a glide
        // back up from there, which has yet to move.
        if at_live_end && !self.wheel.gliding_up() {
            self.wheel.stop();
        }
        let now = self.time_running(cx);
        let link = self.hyperlinks.shown.as_ref();
        let mut element = TerminalElement::new(screen, self.style.clone(), self.metrics)
            .with_input(self.pane.clone(), self.focus.clone())
            .with_hyperlink(link.map_or_else(Vec::new, |link| link.spans.clone()))
            .with_offset(self.wheel.offset())
            .with_hovered(self.hovered_block(cx))
            .with_now(now)
            .with_saving(self.is_saving())
            .with_lane_hovered(self.pointer_beside() || self.drags_lane_bar());
        if let Some((output, offset)) = self.output_offset() {
            element = element.with_output_offset(output, offset);
        }
        if let Some(rows) = self.coming_rows(cx) {
            element = element.with_moving(rows);
        }

        let panel = div()
            .id(("terminal-pane", cx.entity_id()))
            .key_context(context::TERMINAL)
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .relative()
            .size_full()
            .min_w_0()
            .when(link.is_some(), |panel| panel.cursor_pointer())
            .when(self.resizes_output(cx), |panel| panel.cursor_row_resize())
            .bg(rgb(background))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy_last_output))
            .on_action(cx.listener(Self::copy_output))
            .on_action(cx.listener(Self::save_last_output))
            .on_action(cx.listener(Self::save_output))
            .on_action(cx.listener(Self::stop_saving_output))
            .on_action(cx.listener(Self::open_search))
            .on_action(cx.listener(Self::search_output))
            .on_action(cx.listener(Self::search_last_output))
            .on_action(cx.listener(Self::widen_search))
            .on_action(cx.listener(Self::toggle_search_case))
            .on_action(cx.listener(Self::toggle_search_regex))
            .on_action(cx.listener(Self::close_search))
            .on_action(cx.listener(Self::previous_match))
            .on_action(cx.listener(Self::next_match))
            .on_action(cx.listener(Self::toggle_fold))
            .on_action(cx.listener(Self::fold_last_output))
            .on_action(cx.listener(Self::unfold_all))
            .on_action(cx.listener(Self::toggle_output_height))
            .on_action(cx.listener(Self::scroll_to_previous_prompt))
            .on_action(cx.listener(Self::scroll_to_next_prompt))
            .on_action(cx.listener(Self::open_link))
            .on_action(cx.listener(Self::copy_link))
            // gpui notes a press, to begin a drag from it, only where a drag or
            // a click is heard when the button goes down; and a link can be
            // pressed on before it was pointed out (gpui-pre 0.3.9).
            .on_click(|_, _, _| {})
            .when_some(self.dragged_link(), |panel, link| {
                let this = cx.entity();
                panel
                    .on_drag(link, move |link, begun, _window, cx| {
                        let style = this.update(cx, |panel, cx| panel.lift_hyperlink(cx));
                        let font = cx.theme().font_family.clone();
                        cx.new(|_| DragPreview::new(link, begun, font, style))
                    })
                    .external_drag_payload(|link: &Dragged, _, _| link.external())
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            // These moves only arrive while the pointer is over the panel; a
            // drag's are heard window-wide instead (below). The release is
            // caught either way, so the gesture always ends.
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(cx.listener(|panel, over: &bool, _window, cx| {
                if !over {
                    panel.pointer_moved(None, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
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
                    .pt(self.padding.top)
                    .pr(self.padding.right)
                    .pb(self.padding.bottom)
                    .pl(self.padding.left)
                    .overflow_hidden()
                    .on_children_prepainted({
                        let area = self.area.clone();
                        move |bounds: Vec<Bounds<Pixels>>, _window, _cx| {
                            area.set(bounds.first().copied());
                        }
                    })
                    .child(element),
            )
            .children(self.going_rows(cx))
            .children(self.block_buttons(cx))
            .children(self.search_bar(window, cx))
            .children(self.hyperlink_address(cx))
            .child(drop_area(cx))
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
        let opened_on = cx.weak_entity();
        let focus = self.focus.clone();
        panel
            .context_menu(move |menu, window, cx| {
                // The actions go to the terminal the menu was opened on, and its
                // key bindings show beside them.
                let menu = menu.action_context(focus.clone());
                let position = window.mouse_position();
                let (menu, output, fold, height) = match opened_on.upgrade() {
                    Some(panel) => {
                        let panel = panel.read(cx);
                        (
                            panel.hyperlink_items(menu, position, cx),
                            panel.output_row(position, cx),
                            panel.fold_item(position, cx),
                            panel.output_height_item(position, cx),
                        )
                    }
                    None => (menu, None, None, None),
                };
                let is_saved = output.is_some_and(|row| {
                    let panel = opened_on.upgrade();
                    panel.is_some_and(|panel| panel.read(cx).is_saved_at(row, cx))
                });
                let menu = menu
                    .menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                    .when_some(output, |menu, row| {
                        menu.menu("Copy Output", Box::new(CopyOutput(row)))
                            .map(|menu| match is_saved {
                                true => menu.menu("Stop Saving Output", Box::new(StopSavingOutput)),
                                false => menu.menu("Save Output As…", Box::new(SaveOutput(row))),
                            })
                            .menu("Search Output", Box::new(SearchOutput(row)))
                    })
                    .menu("Paste", Box::new(Paste))
                    .separator()
                    .menu("Select All", Box::new(SelectAll))
                    .menu("Search", Box::new(Search))
                    .when_some(fold, |menu, (label, action)| {
                        menu.separator().menu(label, Box::new(action))
                    })
                    .when_some(height, |menu, (label, action)| {
                        menu.menu(label, Box::new(action))
                    });
                pane_items(menu, this, PaneKind::Terminal, &workspace, window, cx)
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
            dir: self
                .layout_dir
                .moved_to(super::files::FilesPanel::shown(&dir, cx)),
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
