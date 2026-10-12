//! The application root: a file pane beside a terminal pane.
//!
//! Layout and orchestration only. Everything a pane knows how to do lives in the
//! `termfiles-files` or `termfiles-terminal` crate; this module decides where
//! they go, what the keyboard means, and keeps the two in sync.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClickEvent, Context, DragMoveEvent, Empty, Entity, FocusHandle, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, Pixels, ScrollDelta, ScrollWheelEvent, SharedString,
    Task, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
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

/// How wide the divider between the panes is.
///
/// Drawn as a hairline but grabbed as a band: a one-pixel target is not
/// clickable. Wide enough to hit, narrow enough not to look like a third pane,
/// and the same number is used to offset the divider inside the window row.
const SPLITTER_WIDTH: f32 = 6.0;

/// How the window's width is divided between the two panes, in pixels.
///
/// The file pane is `files` wide and the terminal takes `width - files`, so
/// resizing is stored against the window's own width and the split moves with it
/// rather than the panes changing size under the same split.
///
/// A separate type from [`Root`] because the interesting part is arithmetic and
/// belongs in a test: a draggable split is easy to get wrong at the edges (a
/// window narrower than both minimums, a drag past the terminal's floor) and a
/// `Root` needs a live window before any of its methods may be called.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Split {
    /// The window width the fraction was taken against.
    window: f32,
    /// How much of it the file pane gets.
    files: f32,
}

/// The narrowest the terminal may be dragged.
///
/// Below a shell's 80-column default the prompt wraps on every command, and a
/// terminal narrower than its own grid is not worth clamping to; the minimum is
/// also what keeps the pointer's travel in a sane range on a small window.
const TERMINAL_MIN_WIDTH: f32 = 320.0;
/// The narrowest the file list may be dragged.
///
/// The listing is a name, a size and a date on one line, so this is about
/// keeping a name readable rather than the pane having a floor in the layout.
const FILES_MIN_WIDTH: f32 = 200.0;

impl Split {
    /// The default split: the terminal at its original fixed width, the file
    /// pane taking the rest.
    ///
    /// The terminal was always `560` and the file pane was whatever was left, so
    /// the default split is only meaningful against a window — it is derived from
    /// one rather than being a constant.
    fn for_window(window: f32) -> Self {
        Self {
            window,
            files: (window - 560.0).max(FILES_MIN_WIDTH),
        }
    }

    /// How wide the file pane should be right now.
    ///
    /// Both floors are honoured even when the window is too narrow for them:
    /// `min_w` on the panes is what actually decides the layout then, and this
    /// only has to return something that never asks for a negative width.
    fn files_width(self, window: f32) -> f32 {
        let ceiling = (window - TERMINAL_MIN_WIDTH).max(FILES_MIN_WIDTH);
        self.files.clamp(FILES_MIN_WIDTH, ceiling)
    }

    /// The file pane, split by a pointer that has moved to `pointer_x`.
    ///
    /// `grab` is how far the pointer was from the divider when the drag started,
    /// captured on mouse-down. Subtracting it keeps the divider under the same
    /// point of the pointer for the whole drag: without it the split jumps by
    /// however far from the band's centre the pointer came down. The result is
    /// clamped, and the split is left untouched unless it actually moved — a
    /// pointer move arrives for every pixel of the drag.
    fn dragged(self, grab: f32, pointer_x: f32, window: f32) -> Self {
        let files = (pointer_x - grab).clamp(
            FILES_MIN_WIDTH,
            (window - TERMINAL_MIN_WIDTH).max(FILES_MIN_WIDTH),
        );
        if files == self.files {
            self
        } else {
            Self { window, files }
        }
    }

    /// Rescale after the window changed width, keeping the panes' proportions.
    ///
    /// The panes' own minimums win over the proportions: there is nothing useful
    /// to show in a file list narrower than one column.
    fn resized(self, window: f32) -> Self {
        if window == self.window {
            return self;
        }
        let files = (self.files / self.window * window).max(FILES_MIN_WIDTH);
        Self { window, files }
    }
}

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
    /// Whether each pane is shown. At least one is always on: turning the last
    /// one off would leave an empty window with no way back.
    show_files: bool,
    show_terminal: bool,
    /// Where the divider between the panes sits.
    ///
    /// Kept in the model rather than in the divider element so that the terminal's
    /// PTY width is derived from the same number the layout uses; otherwise the
    /// shell wraps to a width nothing on screen has.
    split: Split,
    /// The window's width as of the last layout, so the split can keep its
    /// proportions when the window is resized.
    ///
    /// Captured during the same prepaint that reports the panes' widths: this is
    /// the only place the real laid-out geometry is available.
    window_width: f32,
    /// Where inside the divider the pointer came down, subtracted while dragging
    /// so the divider does not jump to the pointer.
    ///
    /// `None` when no drag is in progress. Shared through a cell rather than
    /// stored in the divider because `on_drag`'s constructor and the drag-move
    /// listener cannot reach inside this view to set it.
    drag_offset: Rc<Cell<Option<f32>>>,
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
        terminal_focus.focus(window, cx);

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
            show_files: true,
            show_terminal: true,
            split: Split::for_window(f32::from(window.bounds().size.width)),
            window_width: f32::from(window.bounds().size.width),
            drag_offset: Rc::new(Cell::new(None)),
            pump: None,
            error,
        };
        // The pane draws itself and updates its own selection, so a click has to
        // come back through the pane's notification before this view repaints.
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        root.reload_files(cx);
        // The pump is not started here: it is a background read loop over the
        // PTY, and a view that spawns one at construction cannot be built under
        // a test scheduler that forbids side threads. `open` starts it right
        // after construction instead.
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

    /// Bring the split in line with the window's current width.
    ///
    /// A no-op unless the width changed, so it is safe to call every frame.
    fn sync_window_width(&mut self, width: f32) {
        if width != self.window_width {
            self.window_width = width;
            self.split = self.split.resized(width);
        }
    }

    /// After the layout: read the terminal's laid-out area and resize the PTY.
    ///
    /// Runs every frame from a deferred callback, because a resize is the only
    /// moment the PTY's grid changes and the area it is derived from is not known
    /// until the layout has run. `sync_terminal_size` is a no-op when the grid is
    /// unchanged, so the cost of asking every frame is one comparison.
    fn capture_layout(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.sync_window_width(f32::from(window.viewport_size().width));
        self.sync_terminal_size(cx);
    }

    /// Show or hide the terminal pane.
    ///
    /// Hiding the last visible pane turns the other one on: an empty window has
    /// nothing to click, so the toggle is not allowed to reach that state.
    fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = PaneVisibility {
            files: self.show_files,
            terminal: self.show_terminal,
        }
        .toggle_terminal();
        self.show_files = visible.files;
        self.show_terminal = visible.terminal;
        self.refocus(window, cx);
        cx.notify();
    }

    /// Show or hide the file pane. See [`Root::toggle_terminal`] for the rule
    /// that keeps one pane on.
    fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = PaneVisibility {
            files: self.show_files,
            terminal: self.show_terminal,
        }
        .toggle_files();
        self.show_files = visible.files;
        self.show_terminal = visible.terminal;
        self.refocus(window, cx);
        cx.notify();
    }

    /// Point focus at whichever pane is visible.
    ///
    /// Hiding the focused pane would otherwise leave the keyboard aimed at
    /// something that is no longer on screen; the terminal wins when both are
    /// shown, which matches the pane order.
    fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_terminal {
            self.terminal_focus.focus(window, cx);
        } else if self.show_files {
            self.files_focus.focus(window, cx);
        }
        // The grid is laid out from scratch after a toggle, so the PTY has to be
        // told its new size once that has happened. Waiting for the next frame
        // means the area is the freshly laid-out one; `sync_terminal_size` is a
        // no-op when nothing changed. Without this the shell keeps its old width
        // until the child next writes, which wraps the prompt at the old width.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(30))
                .await;
            let _ = this.update_in(cx, |root, window, cx| {
                root.sync_terminal_size(cx);
                window.refresh();
                cx.notify();
            });
        })
        .detach();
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
                    self.terminal_focus.focus(window, cx);
                } else {
                    self.files_focus.focus(window, cx);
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
    /// The pane draws itself; what belongs here is the focus handle, the width
    /// the split gives it, and the click-to-focus rule, none of which the pane
    /// can know about.
    ///
    /// The width is a fixed pixel value rather than a share of the row: the
    /// terminal's PTY columns are computed from the same number, so a
    /// percentage would let the two disagree about where the divider is.
    /// `min_w_0` overrides the pane's own minimum, which would fight the clamp.
    fn render_files(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let files = self.files.clone();
        let width = self.split.files_width(self.window_width);

        div()
            .id("files-focus")
            .debug_selector(|| "files-focus".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .min_w_0()
            .h_full()
            .track_focus(&self.files_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|root, _: &MouseDownEvent, window, cx| {
                    root.files_focus.focus(window, cx);
                    cx.notify();
                }),
            )
            // With the terminal hidden there is no header to click, so the file
            // pane grows its own along the top. Inside this column, not a sibling
            // of it: the window row would otherwise place it beside the listing
            // and squeeze the listing into a narrow column.
            .when(!self.show_terminal, |this| this.child(self.files_header(cx)))
            .child(FilesPaneElement::new(files))
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let background = self.terminal_background(cx);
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
            .debug_selector(|| "terminal".into())
            .flex()
            .flex_col()
            // What the divider does not take. The file pane is the other side and
            // is laid out to a fixed width, so this is the pane that absorbs the
            // window's own resizing.
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(background))
            .track_focus(&self.terminal_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|root, _: &MouseDownEvent, window, cx| {
                    root.terminal_focus.focus(window, cx);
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
            .child(self.render_header(cx))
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

    /// The draggable divider between the two panes.
    ///
    /// The band is out of flow (`absolute`) so it does not consume any of the
    /// row: if it did, the two panes plus the divider would exceed the window's
    /// width and the terminal's grid would be short by six pixels of what it
    /// paints into. It is centred on the boundary, half in each pane.
    ///
    /// What is painted is a hairline inside the band; the band itself is
    /// transparent at rest and lights up on hover, which is the only cue that
    /// there is anything to drag.
    fn render_splitter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let divider = self.split.files_width(self.window_width);

        div()
            .id("splitter")
            .debug_selector(|| "splitter".into())
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(divider - SPLITTER_WIDTH / 2.0))
            .w(px(SPLITTER_WIDTH))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .hover(|style| style.bg(rgb(theme::SPLITTER_HOVER)))
            // The drag's own value is `()`: nothing needs to travel with it, the
            // pointer position is the whole input. The view it renders is empty
            // because nothing follows the cursor — the divider moves instead.
            .on_drag((), |_, _, _, cx| cx.new(|_| Empty))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|root, event: &MouseDownEvent, _window, _cx| {
                    // How far the pointer is from the divider's centre. Subtracted
                    // from every move so the divider tracks the pointer rather
                    // than jumping to it — the band is six pixels wide and the
                    // divider is its middle.
                    let centre = root.split.files_width(root.window_width);
                    root.drag_offset
                        .set(Some(f32::from(event.position.x) - centre));
                }),
            )
            .on_drag_move(
                cx.listener(|root, event: &DragMoveEvent<()>, window, cx| {
                    let Some(grab) = root.drag_offset.get() else {
                        return;
                    };
                    let window_width = f32::from(window.viewport_size().width);
                    let moved = root.split.dragged(
                        grab,
                        f32::from(event.event.position.x),
                        window_width,
                    );
                    if moved == root.split {
                        return;
                    }
                    root.split = moved;
                    // The PTY is left to the deferred callback: it resizes once
                    // the new split has been laid out, which is one frame later
                    // and keeps a resize — which restarts the emulator's grid —
                    // off every frame of the drag.
                    cx.notify();
                }),
            )
            .child(
                div()
                    .h_full()
                    .w(px(1.0))
                    .bg(rgb(theme::BORDER)),
            )
    }

    /// One on/off chip in the header.
    ///
    /// `on` selects the filled state. The element is given an id because it is
    /// clickable — gpui tracks hover and the pointer cursor per interactive
    /// element, and one without an id cannot be hit-tested.
    fn pane_toggle(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        on_click: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> impl IntoElement + use<> {
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(20.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(rgb(if on { theme::TOGGLE_ON } else { theme::BG }))
            .text_color(rgb(if on { theme::TEXT } else { theme::TEXT_MUTED }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::BORDER)))
            .on_click(cx.listener(move |root, _: &ClickEvent, window, cx| {
                on_click(root, window, cx);
            }))
            .child(label)
    }

    /// The header above the grid: the two pane toggles, then the child's title.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.0))
            .h(px(32.0))
            .child(self.pane_toggle(
                "toggle-files",
                "files",
                self.show_files,
                cx,
                Self::toggle_files,
            ))
            .child(self.pane_toggle(
                "toggle-terminal",
                "terminal",
                self.show_terminal,
                cx,
                Self::toggle_terminal,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .size(px(8.0))
                    .rounded_full()
                    .bg(rgb(if self.terminal.read(cx).is_running() {
                        theme::EXEC
                    } else {
                        theme::TEXT_MUTED
                    })),
            )
            .child(
                div()
                    .max_w(px(220.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(SharedString::from(
                        self.terminal
                            .read(cx)
                            .title()
                            .map(str::to_owned)
                            .unwrap_or_else(|| "terminal".into()),
                    )),
            )
    }

    /// The toggle strip shown when the terminal is hidden.
    ///
    /// It reuses [`Root::render_header`], so the two never drift: with the
    /// terminal hidden its status dot and title simply sit over the file pane.
    fn files_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(self.render_header(cx))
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

/// Which panes are on screen.
///
/// A separate type from [`Root`] because `Root` owns a `Window`-bound focus
/// handle and entities, so its toggle logic cannot be exercised without opening
/// a window — while the rule worth testing is pure, and is the one that is easy
/// to get wrong: hiding the last visible pane would leave no UI to click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaneVisibility {
    files: bool,
    terminal: bool,
}

impl PaneVisibility {
    /// Hide the terminal, turning the file pane back on if it was the last one.
    fn toggle_terminal(self) -> Self {
        let terminal = !self.terminal;
        Self {
            terminal,
            // Never both off: an empty window has nothing to click.
            files: self.files || !terminal,
        }
    }

    /// Hide the file pane, turning the terminal back on if it was the last one.
    fn toggle_files(self) -> Self {
        let files = !self.files;
        Self {
            files,
            terminal: self.terminal || !files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FILES_MIN_WIDTH, PaneVisibility, Split, TERMINAL_MIN_WIDTH};

    /// A window wide enough for both panes at their minimums, so the clamps are
    /// not what the assertion is about unless it says so.
    fn wide_window() -> f32 {
        1200.0
    }

    #[test]
    fn the_default_split_leaves_the_terminal_at_its_old_width() {
        let split = Split::for_window(wide_window());
        assert_eq!(split.files_width(wide_window()), 640.0);
    }

    #[test]
    fn dragging_moves_the_divider_under_the_pointer() {
        let split = Split::for_window(wide_window());
        // Grabbed dead centre, moved 100px right: the pane grows by 100.
        let moved = split.dragged(0.0, 640.0 + 100.0, wide_window());
        assert_eq!(moved.files_width(wide_window()), 740.0);

        // Grabbed 3px right of centre, moved to the same pointer position: the
        // divider tracks the pointer, so it lands 3px left of the raw position.
        let grabbed_off_centre = split.dragged(3.0, 740.0, wide_window());
        assert_eq!(grabbed_off_centre.files_width(wide_window()), 737.0);
    }

    #[test]
    fn a_drag_that_does_not_move_leaves_the_split_alone() {
        let split = Split::for_window(wide_window());
        // The same pointer position as the grab: `grab` is the pointer's offset
        // from the divider, so this is the divider not moving.
        let same = split.dragged(0.0, 640.0, wide_window());
        assert_eq!(same, split);
    }

    /// Neither pane can be dragged out of existence: the divider stops at each
    /// pane's minimum however far past it the pointer goes.
    #[test]
    fn the_drag_is_clamped_at_both_panes_minimums() {
        let split = Split::for_window(wide_window());
        let window = wide_window();

        let far_left = split.dragged(0.0, -5000.0, window);
        assert_eq!(far_left.files_width(window), FILES_MIN_WIDTH);

        let far_right = split.dragged(0.0, 5000.0, window);
        assert_eq!(
            far_right.files_width(window),
            window - TERMINAL_MIN_WIDTH,
            "the terminal cannot be squeezed below its minimum"
        );
    }

    /// A window too narrow for the file pane's share of a default split still
    /// yields a usable width rather than a negative one.
    #[test]
    fn a_narrow_window_falls_back_to_whole_pixels() {
        let tiny = 300.0;
        let split = Split::for_window(tiny);
        let width = split.files_width(tiny);
        assert!(width >= FILES_MIN_WIDTH, "got {width}");
        assert!(width.is_finite());
        // Whatever it returns must leave the terminal a positive width.
        assert!(width < tiny || width == FILES_MIN_WIDTH);
    }

    #[test]
    fn resizing_the_window_keeps_the_proportions() {
        let split = Split::for_window(1200.0);
        // 640 of 1200 is 53%; doubling the window gives 1280 of 2400. Compared
        // with a tolerance: the widths are pixels as `f32`, and 640/1200*2400
        // does not land on the integer.
        let resized = split.resized(2400.0);
        let width = resized.files_width(2400.0);
        assert!(
            (width - 1280.0).abs() < 0.01,
            "expected ~1280, got {width}"
        );
    }

    #[test]
    fn resizing_to_the_same_width_changes_nothing() {
        let split = Split::for_window(wide_window());
        assert_eq!(split.resized(wide_window()), split);
    }

    /// The file pane is never asked to be narrower than its minimum, however far
    /// the window is shrunk.
    #[test]
    fn shrinking_the_window_stops_at_the_file_panes_minimum() {
        let split = Split::for_window(1200.0);
        let shrunk = split.resized(240.0);
        assert_eq!(shrunk.files_width(240.0), FILES_MIN_WIDTH);
    }

    fn shown(files: bool, terminal: bool) -> PaneVisibility {
        PaneVisibility { files, terminal }
    }

    #[test]
    fn a_toggle_hides_its_own_pane() {
        assert_eq!(shown(true, true).toggle_terminal(), shown(true, false));
        assert_eq!(shown(true, true).toggle_files(), shown(false, true));
        // And shows it again.
        assert_eq!(shown(true, false).toggle_terminal(), shown(true, true));
        assert_eq!(shown(false, true).toggle_files(), shown(true, true));
    }

    /// The invariant: the window is never left with both panes hidden, so there
    /// is always something to click to get the other one back.
    #[test]
    fn the_last_pane_cannot_be_hidden() {
        // Terminal visible only, then hide it: the file pane comes back.
        assert_eq!(shown(false, true).toggle_terminal(), shown(true, false));
        // File pane visible only, then hide it: the terminal comes back.
        assert_eq!(shown(true, false).toggle_files(), shown(false, true));
    }

    #[test]
    fn some_pane_is_always_visible_from_any_state() {
        for files in [true, false] {
            for terminal in [true, false] {
                for next in [
                    shown(files, terminal).toggle_files(),
                    shown(files, terminal).toggle_terminal(),
                    shown(files, terminal).toggle_files().toggle_terminal(),
                    shown(files, terminal).toggle_terminal().toggle_files(),
                ] {
                    assert!(
                        next.files || next.terminal,
                        "both panes ended up hidden: {next:?}"
                    );
                }
            }
        }
    }

    /// Resizing the two panes by dragging the divider between them.
    ///
    /// The arithmetic above is checked on bare numbers; these drive the real view
    /// through a real window — a mouse-down on the divider, moves, a release — and
    /// check the panes the layout ended up with. What is worth guarding is the
    /// wiring, because it is the part that fails silently: a divider left in the
    /// row instead of out of flow leaves the terminal six pixels narrower than the
    /// grid it paints into.
    mod dragging {
        use gpui::{
            Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
        };

        use super::super::Root;

        /// A window with the app in it, laid out once so the panes have real
        /// widths.
        fn app(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
            let (root, window) = cx.add_window_view(|window, cx| Root::new(window, cx));
            window.run_until_parked();
            (root, window)
        }

        /// The divider's x, read back from where it was actually laid out.
        ///
        /// Taken from the painted bounds rather than from the model: the model's
        /// number is what the test would otherwise be asserting, and the point is
        /// that the number reaches the layout.
        fn divider_x(cx: &mut VisualTestContext) -> f32 {
            let bounds = cx
                .debug_bounds("splitter")
                .expect("the splitter is painted whenever both panes are shown");
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0
        }

        /// The file pane and the terminal, as laid out in the last frame.
        fn pane_widths(cx: &mut VisualTestContext) -> (f32, f32) {
            let files = cx
                .debug_bounds("files-focus")
                .expect("the file pane is painted");
            let terminal = cx.debug_bounds("terminal").expect("the terminal is painted");
            (f32::from(files.size.width), f32::from(terminal.size.width))
        }

        fn window_width(cx: &mut VisualTestContext) -> f32 {
            cx.update(|window, _| f32::from(window.viewport_size().width))
        }

        /// Press on the divider at `from`, move to `to`, release.
        fn drag(cx: &mut VisualTestContext, from: f32, to: f32) {
            let y = px(200.0);
            cx.simulate_mouse_down(point(px(from), y), MouseButton::Left, Modifiers::none());
            // The first move has to clear gpui's drag threshold before the drag
            // starts; the second is the one that is measured.
            let towards = if to > from { from + 10.0 } else { from - 10.0 };
            cx.simulate_mouse_move(point(px(towards), y), MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(point(px(to), y), MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(point(px(to), y), MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        }

        #[gpui::test]
        fn the_divider_follows_the_pointer(cx: &mut TestAppContext) {
            let (_root, cx) = app(cx);

            let before_divider = divider_x(cx);
            let (before_files, before_terminal) = pane_widths(cx);

            drag(cx, before_divider, before_divider + 120.0);

            let after_divider = divider_x(cx);
            let (after_files, after_terminal) = pane_widths(cx);

            assert!(
                (after_divider - (before_divider + 120.0)).abs() < 1.5,
                "divider moved {before_divider} -> {after_divider}, not {}",
                before_divider + 120.0
            );
            // The file pane took the space and the terminal gave it up.
            assert!(
                (after_files - (before_files + 120.0)).abs() < 1.5,
                "file pane went {before_files} -> {after_files}"
            );
            assert!(
                (after_terminal - (before_terminal - 120.0)).abs() < 1.5,
                "terminal went {before_terminal} -> {after_terminal}"
            );
        }

        /// A drag that ends where it started leaves the layout alone: the
        /// pointer's travel resizes, not the button being held.
        #[gpui::test]
        fn a_click_on_the_divider_resizes_nothing(cx: &mut TestAppContext) {
            let (_root, cx) = app(cx);

            let before = divider_x(cx);
            let widths = pane_widths(cx);

            let y = px(200.0);
            cx.simulate_mouse_down(point(px(before), y), MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(point(px(before), y), MouseButton::Left, Modifiers::none());
            cx.run_until_parked();

            assert_eq!(divider_x(cx), before);
            assert_eq!(pane_widths(cx), widths);
        }

        /// Neither pane can be dragged away: the divider stops at each one's
        /// minimum and the shell is never asked to paint into a sliver.
        #[gpui::test]
        fn the_drag_stops_at_both_panes_minimums(cx: &mut TestAppContext) {
            let (_root, cx) = app(cx);
            let width = window_width(cx);

            // Hard left: the file pane stops at its own minimum.
            let start = divider_x(cx);
            drag(cx, start, -2000.0);
            let (files, terminal) = pane_widths(cx);
            assert!(files > 0.0, "the file pane was dragged out of existence");
            assert!(
                terminal > 0.0 && terminal <= width,
                "the terminal got {terminal} of a {width} window"
            );

            // Hard right: the terminal stops at its minimum.
            let start = divider_x(cx);
            drag(cx, start, width + 2000.0);
            let (files, terminal) = pane_widths(cx);
            assert!(
                files > 0.0 && files <= width,
                "the file pane got {files} of a {width} window"
            );
            assert!(terminal > 0.0, "the terminal was dragged out of existence");
        }

        /// The pane widths have to fit the window exactly: the divider is out of
        /// flow, so it takes no width of its own from either pane.
        #[gpui::test]
        fn the_divider_takes_no_width_from_the_panes(cx: &mut TestAppContext) {
            let (_root, cx) = app(cx);
            let width = window_width(cx);
            let (files, terminal) = pane_widths(cx);
            assert!(
                (files + terminal - width).abs() < 1.5,
                "{files} + {terminal} != {width}"
            );

            // And the terminal's right edge is the window's: no gap where the
            // divider sits.
            let terminal = cx.debug_bounds("terminal").expect("terminal painted");
            let right = f32::from(terminal.origin.x) + f32::from(terminal.size.width);
            assert!(
                (right - width).abs() < 1.5,
                "the terminal ends at {right} in a {width} wide window"
            );
        }

        /// Hiding a pane gives the terminal the whole window: there is no split
        /// left to hold the divider.
        #[gpui::test]
        fn hiding_a_pane_gives_the_terminal_the_whole_window(cx: &mut TestAppContext) {
            let (root, cx) = app(cx);

            let width = window_width(cx);
            let before = cx.debug_bounds("terminal").expect("terminal painted");
            assert!(
                f32::from(before.size.width) < width,
                "there was no split to remove: {} of {width}",
                f32::from(before.size.width)
            );

            // Two separate updates: drawing re-enters the root view, so doing it
            // inside `root.update` would lease the entity twice.
            cx.update(|window, cx| {
                root.update(cx, |root, cx| root.toggle_files(window, cx));
            });
            cx.update(|window, cx| {
                // The toggle only marks the view dirty; bounds are written while
                // painting.
                let _ = window.draw(cx);
            });
            cx.run_until_parked();

            let terminal = cx.debug_bounds("terminal").expect("terminal painted");
            let taken = f32::from(terminal.size.width);
            assert!(
                (taken - width).abs() < 1.5,
                "the terminal is {taken} wide in a {width} window"
            );
        }

        /// The split is recomputed from the window's width on every frame, so a
        /// stored width that is a frame out of date cannot be drawn.
        ///
        /// This is the resize lag: the window's new size arrives together with the
        /// frame that draws it, while anything scheduled for after that frame (the
        /// PTY sync) runs later still. Reading the width in `render` is what makes
        /// the frame itself correct instead of waiting for the flush.
        #[gpui::test]
        fn a_stale_split_is_corrected_by_the_frame_that_draws_it(cx: &mut TestAppContext) {
            let (root, cx) = app(cx);
            let width = window_width(cx);
            let share = {
                let (files, terminal) = pane_widths(cx);
                files / (files + terminal)
            };
            // Drain anything already scheduled, so the only thing that can correct
            // the split is the frame being drawn. Otherwise a callback left over
            // from a previous frame would be flushed first and make this pass
            // whether or not `render` reads the width.
            cx.run_until_parked();

            // Put the model a frame behind, the way a window resize used to leave
            // it: the split scaled to a window width that is no longer the real one.
            root.update(cx, |root, cx| {
                let stale = width - 300.0;
                root.window_width = stale;
                root.split = root.split.resized(stale);
                cx.notify();
            });

            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });

            let (files, terminal) = pane_widths(cx);
            assert!(
                (files + terminal - width).abs() < 1.5,
                "{files} + {terminal} != {width}"
            );
            assert!(
                (files / width - share).abs() < 0.02,
                "the frame drew the stale split: {files} of {width}, wanted the \
                 {share} share"
            );
        }

        /// The window's own resize moves the divider with it, in the frame the
        /// resize caused.
        ///
        /// Only one frame is drawn after the resize: a corrected *later* frame is
        /// exactly the fault being guarded against — the divider sitting at its
        /// old position (the panes keeping their absolute widths instead of their
        /// proportions) until something else forces a repaint.
        #[gpui::test]
        fn resizing_the_window_keeps_the_divider_with_it(cx: &mut TestAppContext) {
            let (_root, cx) = app(cx);

            let (before_files, before_terminal) = pane_widths(cx);
            let before_width = before_files + before_terminal;
            let share = before_files / before_width;

            cx.simulate_resize(gpui::size(px(before_width + 400.0), px(1000.0)));
            // Exactly one frame, the one the resize asked for. No
            // `run_until_parked`: that would draw as many frames as it takes to
            // settle and hide a one-frame lag.
            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });

            let (files, terminal) = pane_widths(cx);
            let width = window_width(cx);
            assert!(
                (width - (before_width + 400.0)).abs() < 1.5,
                "the window did not resize: {width}"
            );
            assert!(
                (files / width - share).abs() < 0.02,
                "the divider did not keep its share on the resize frame: {files} of \
                 {width}, wanted {before_files} of {before_width}"
            );
            assert!(
                (files + terminal - width).abs() < 1.5,
                "{files} + {terminal} != {width}"
            );
        }
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The split is read from the window's own width here rather than left to
        // the deferred callback: the callback runs in the effect flush, and a
        // window resize can be rendered before that, which would draw the panes
        // at their old widths for one frame — the divider visibly lagging behind
        // the window it is supposed to move with. Reading it up front makes the
        // frame correct whenever it happens; the deferred callback then only has
        // the PTY left to sync, which needs the layout that has just run.
        self.sync_window_width(f32::from(window.viewport_size().width));

        let files = self.render_files(cx);
        let terminal = self.render_terminal(cx);
        let both_panes = self.show_files && self.show_terminal;
        let splitter = both_panes.then(|| self.render_splitter(cx));

        cx.defer_in(window, |root, window, cx| root.capture_layout(window, cx));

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
            // With the terminal hidden there is no header to click, so the file
            // pane grows one of its own along the top (see `render_files`).
            .when(self.show_files, |this| this.child(files))
            .when(self.show_terminal, |this| this.child(terminal))
            // Last, so the band paints over the seam between the panes. Only
            // when there are two panes to divide: with one hidden the divider
            // would sit over the middle of a single pane with nothing to drag.
            .when_some(splitter, |this, splitter| this.child(splitter))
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
        |window, cx| {
            cx.new(|cx| {
                let mut root = Root::new(window, cx);
                // Start the PTY read loop. It is kept out of `Root::new` so the
                // view can be constructed under a test scheduler; see there.
                root.start_pump(window, cx);
                root
            })
        },
    )
    .expect("failed to open window");
    cx.activate(true);
}
