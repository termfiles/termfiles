//! The application root: a file pane beside a terminal pane.
//!
//! Layout and orchestration only. Everything a pane knows how to do lives in the
//! `termfiles-files` or `termfiles-terminal` crate; this module decides where
//! they go, what the keyboard means, and keeps the two in sync.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    Pixels, ScrollDelta, ScrollWheelEvent, SharedString, Task, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, rgb, size,
};

use termfiles_files::{FilesPane, FilesPaneElement, read_listing};
use termfiles_terminal::{
    CellMetrics, KeyAction, Size as PtySize, TerminalElement, TerminalPane, TerminalStyle,
};

use crate::theme;

/// The most output chunks consumed per frame.
///
/// Bounded because the painter, not the parser, is what costs: draining the whole
/// channel before each paint lets a fast producer make the amount to draw grow
/// with the backlog, so the screen falls further behind with every frame. Draining
/// costs ~3µs per chunk against ~50 ms to paint a full grid, so this budget keeps a
/// frame's parsing well under its drawing while still finishing a 1000-line burst
/// in a few dozen frames.
const MAX_CHUNKS_PER_FRAME: usize = 64;

pub struct Root {
    files: Entity<FilesPane>,
    /// The terminal pane, wrapped in an entity so the element it paints can
    /// route IME and text input back to it.
    terminal: Entity<TerminalPane>,
    terminal_style: TerminalStyle,
    metrics: CellMetrics,
    /// The grid the PTY and the emulator currently believe they have.
    pty_size: PtySize,
    /// The area the terminal was last laid out in, captured during prepaint and
    /// consumed by the pump, which turns it into a PTY resize and a per-frame
    /// output budget.
    ///
    /// Shared through a cell rather than stored directly because the prepaint
    /// listener is handed the application context, not this view's.
    terminal_area: Rc<Cell<Option<Bounds<Pixels>>>>,
    terminal_focus: FocusHandle,
    files_focus: FocusHandle,
    /// Holds the pump loop alive; dropped with the view.
    pump: Option<Task<()>>,
    /// A startup failure worth showing. The pane is usable either way.
    error: Option<String>,
}

impl Root {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let terminal_style = TerminalStyle::default();
        let metrics = CellMetrics::measure_in(&terminal_style, cx);

        let cwd = termfiles_files::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let pty_size = grid_for(&metrics, window.bounds());

        // TODO: start the child in the directory the files pane is showing, and
        // follow the files pane as it navigates. The home directory is the
        // placeholder until that wiring exists.
        let (terminal, error) = match TerminalPane::new(&shell, &[], Some(&cwd), pty_size) {
            Ok(terminal) => (terminal, None),
            // One shell failing to start should not take the window with it.
            Err(err) => {
                log::error!("failed to start {shell}: {err:#}");
                let fallback = TerminalPane::new("/bin/sh", &[], Some(&cwd), pty_size)
                    .expect("a shell must exist");
                (fallback, Some(format!("{shell}: {err:#}")))
            }
        };

        let terminal_focus = cx.focus_handle();
        let files_focus = cx.focus_handle();
        terminal_focus.focus(window);

        let files = cx.new(|_cx| FilesPane::new(cwd));
        let terminal = cx.new(|_cx| terminal);

        let mut root = Self {
            files: files.clone(),
            terminal,
            terminal_style,
            metrics,
            pty_size,
            terminal_area: Rc::new(Cell::new(None)),
            terminal_focus,
            files_focus,
            pump: None,
            error,
        };
        // The pane draws itself and updates its own selection, so a click has to
        // come back through the pane's notification before this view repaints.
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        root.reload_files(cx);
        root.start_pump(window, cx);
        root
    }

    /// Read the current directory off the UI thread.
    fn reload_files(&mut self, cx: &mut Context<Self>) {
        let dir = self.files.read(cx).cwd.clone();
        cx.spawn(async move |this, cx| {
            // A directory listing touches the filesystem; doing it on the main
            // thread is what makes file managers stutter on a network mount.
            let listing = cx
                .background_executor()
                .spawn(async move { read_listing(&dir) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.files.update(cx, |files, _| files.set_listing(listing));
                cx.notify();
            });
        })
        .detach();
    }

    /// Feed the child's output into the emulator until the child exits.
    ///
    /// The loop blocks on the child's output channel rather than polling a timer,
    /// so an idle terminal costs nothing. One pass per wake: the chunk the wait
    /// took, plus whatever else is queued behind it.
    fn start_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pump = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let Some(output) = this
                    .read_with(cx, |root, cx| root.terminal.read(cx).output())
                    .ok()
                    .flatten()
                else {
                    break;
                };

                // Everything this pass does happens in one `update_in`: feeding
                // the awaited chunk and draining the rest are the same unit of
                // work, and splitting them cost a second window update (and a
                // second notify) for every keystroke's echo.
                let alive = match output.recv_async().await {
                    Ok(chunk) => match this.update_in(cx, |root, _window, cx| {
                        let chunks = root.chunks_for_frame();
                        root.terminal.update(cx, |terminal, _| {
                            terminal.feed(&chunk);
                            terminal.pump_bounded(chunks)
                        });
                        root.sync_terminal_size(cx);
                        cx.notify();
                        root.terminal.read(cx).is_running()
                    }) {
                        Ok(alive) => alive,
                        Err(_) => break,
                    },
                    Err(_) => {
                        // Disconnected: the reader thread is finished. Drain what
                        // is left, then repaint once so the final screen is drawn.
                        let _ = this.update_in(cx, |root, window, cx| {
                            root.terminal.update(cx, |terminal, _| terminal.pump());
                            cx.notify();
                            window.refresh();
                        });
                        break;
                    }
                };
                if !alive {
                    break;
                }
            }
        }));
    }

    /// How much output this frame may consume.
    ///
    /// Bounded on purpose: see [`MAX_CHUNKS_PER_FRAME`]. Before the terminal has
    /// been laid out there is nothing to draw, so the first pass drains freely to
    /// catch up on whatever the child printed while the window was being created.
    fn chunks_for_frame(&self) -> usize {
        if self.terminal_area.get().is_none() {
            return usize::MAX;
        }
        MAX_CHUNKS_PER_FRAME
    }

    /// Match the PTY and the emulator to the space the terminal was given.
    fn sync_terminal_size(&mut self, cx: &mut Context<Self>) {
        let Some(area) = self.terminal_area.get() else {
            return;
        };
        let pty_size = grid_for(&self.metrics, area);
        if pty_size == self.pty_size {
            return;
        }
        self.pty_size = pty_size;
        self.terminal.update(cx, |terminal, _| terminal.resize(pty_size));
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self
            .files
            .read(cx)
            .selected_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        let (path, kind) = entry;
        if kind.is_dir() {
            self.navigate_to(path, cx);
        } else {
            // TODO: hand non-directory selections to an external opener
            // (`xdg-open`) or a built-in viewer, once there is one to hand to.
            log::info!("opening {} is not implemented yet", path.display());
        }
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = self.files.read(cx).cwd.parent() {
            self.navigate_to(parent.to_path_buf(), cx);
        }
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        if let Some(home) = termfiles_files::home_dir() {
            self.navigate_to(home, cx);
        }
    }

    fn navigate_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.files.update(cx, |files, _| files.cwd = dir);
        self.reload_files(cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The terminal owns every keystroke while it has focus. Keeping
        // application shortcuts is this module's job, not the pane's, so any key
        // that reaches here belongs to the child.
        if self.terminal_focus.is_focused(window) {
            // gpui reports a key that is already down as another key-down, with
            // `is_held` set; that is the platform's own repeat detection, so it
            // is passed through rather than re-derived from a timer.
            let action = if event.is_held {
                KeyAction::Repeat
            } else {
                KeyAction::Press
            };
            self.terminal
                .update(cx, |terminal, _| terminal.key(&event.keystroke, action));
            // The text was typed at the child, which is the whole job. Stopping
            // here also keeps the platform from handing the same character to
            // the input handler a second time: an IME-enabled window is always
            // given every printable key's character as *text* after its key
            // event, on the assumption that the focus is a text field that just
            // read it from the key map and ignored it. A terminal did read it,
            // so letting it through types everything twice (`ls` → `llss`).
            cx.stop_propagation();
            cx.notify();
            return;
        }

        match event.keystroke.key.as_str() {
            "up" => self.files.update(cx, |files, _| files.move_selection(-1)),
            "down" => self.files.update(cx, |files, _| files.move_selection(1)),
            "enter" => self.open_selected(cx),
            "backspace" => self.go_up(cx),
            "home" => self.go_home(cx),
            "tab" => {
                if self.files_focus.is_focused(window) {
                    self.terminal_focus.focus(window);
                } else {
                    self.files_focus.focus(window);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// A key that came up. Only the terminal cares: a release is a keystroke of
    /// its own under the Kitty keyboard protocol, and nothing in the file pane
    /// has state that outlives a press.
    fn on_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal_focus.is_focused(window) {
            return;
        }
        self.terminal
            .update(cx, |terminal, _| terminal.key_released(&event.keystroke));
        cx.notify();
    }

    /// The file pane, wrapped so it participates in this view's focus handling.
    ///
    /// The pane draws itself; what belongs here is the focus handle and the
    /// click-to-focus rule, neither of which the pane can know about.
    fn render_files(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let files = self.files.clone();

        div()
            .id("files-focus")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .track_focus(&self.files_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|root, _: &MouseDownEvent, window, cx| {
                    root.files_focus.focus(window);
                    cx.notify();
                }),
            )
            .child(FilesPaneElement::new(files))
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let background = self.terminal_background(cx);
        let title = self
            .terminal
            .read(cx)
            .title()
            .map(str::to_owned)
            .unwrap_or_else(|| "terminal".into());
        let running = self.terminal.read(cx).is_running();
        let element = TerminalElement::new(
            self.terminal.read(cx).screen(),
            self.terminal_style.clone(),
            self.metrics,
        )
        // TODO: the IME stays live while the file pane has focus, so the mode
        // toggle still switches modes and the indicator sits at the terminal's
        // last caret. gpui only disables Wayland's text input when the *window*
        // loses keyboard focus, never when focus moves between elements inside
        // it, and it exposes no per-element way to do it. Zed behaves the same,
        // so this is an upstream gpui limitation, not something to paper over.
        .with_input(self.terminal.clone(), self.terminal_focus.clone());

        div()
            .id("terminal")
            .flex()
            .flex_col()
            .w(px(560.0))
            .min_w(px(320.0))
            .border_l_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(background))
            .track_focus(&self.terminal_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|root, _: &MouseDownEvent, window, cx| {
                    root.terminal_focus.focus(window);
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|root, event: &ScrollWheelEvent, _window, cx| {
                let lines = match event.delta {
                    ScrollDelta::Lines(point) => point.y.round() as isize,
                    ScrollDelta::Pixels(point) => (point.y / px(16.0)).round() as isize,
                };
                // Wheel-down moves toward the live end, which is the sign
                // `TerminalPane::scroll` expects.
                root.terminal.update(cx, |terminal, _| terminal.scroll(-lines * 3));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(12.0))
                    .h(px(32.0))
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded_full()
                            .bg(rgb(if running { theme::EXEC } else { theme::TEXT_MUTED })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(SharedString::from(title)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    // The laid-out area, captured for the pump: it decides both
                    // the PTY's size and how much output a frame may consume.
                    .on_children_prepainted({
                        let area = self.terminal_area.clone();
                        move |bounds: Vec<Bounds<Pixels>>, _window, _cx| {
                            area.set(bounds.first().copied());
                        }
                    })
                    .child(element),
            )
    }

    /// The color behind the grid, for the strip the terminal does not cover.
    fn terminal_background(&self, cx: &Context<Self>) -> u32 {
        let screen = self.terminal.read(cx).screen();
        let screen = screen.lock().unwrap_or_else(|err| err.into_inner());
        screen.background.to_hex()
    }
}

/// The grid a laid-out area implies.
fn grid_for(metrics: &CellMetrics, area: Bounds<Pixels>) -> PtySize {
    let (cols, rows) = metrics.grid_size(area.size);
    let (cell_width, cell_height) = metrics.cell_size_px();
    PtySize {
        cols,
        rows,
        cell_width,
        cell_height,
    }
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.render_files(cx);
        let terminal = self.render_terminal(cx);
        div()
            .flex()
            .size_full()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .text_size(px(13.0))
            .track_focus(&self.terminal_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .px(px(12.0))
                        .py(px(6.0))
                        .bg(rgb(0x3a1f22))
                        .text_color(rgb(0xe06c75))
                        .child(SharedString::from(error)),
                )
            })
            .child(files)
            .child(terminal)
    }
}

/// Open the application window.
pub fn open(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(600.0), px(360.0))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("termfiles".into()),
                ..Default::default()
            }),
            app_id: Some("termfiles".into()),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Root::new(window, cx)),
    )
    .expect("failed to open window");
    cx.activate(true);
}
