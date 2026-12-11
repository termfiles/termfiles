//! One terminal pane: the PTY, the emulator, and the plumbing between them.
//!
//! The pane owns three pieces that must stay on the UI thread (the emulator, the
//! key encoder, and the snapshot) plus one whose whole point is to get off it (the
//! PTY's reader thread). Bytes flow:
//!
//! ```text
//!   child --[reader thread]--> flume channel --> pump() --> Vt::feed --> Screen
//!   child <------------------ Pty::write <--- keystrokes / terminal replies
//! ```
//!
//! Nothing here knows about the application: a `TerminalPane` is driven by
//! [`TerminalPane::pump`] once per frame and read through [`TerminalPane::screen`].

use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use flume::{Receiver, TryRecvError};
use gpui::{Bounds, Keystroke, Pixels};

use crate::input::{KeyAction, KeyEncoder};
use crate::mouse::MouseInput;
use crate::pty::{Pty, Size};
use crate::screen::{Rgb8, Screen};
use crate::vt::{PointerPos, Vt};

/// A terminal running a child process.
pub struct TerminalPane {
    pty: Option<Pty>,
    /// The child's output. Cloned out of the PTY so the pump can hold it while
    /// the PTY itself stays owned here for writing and resizing.
    output: Option<Receiver<Vec<u8>>>,
    vt: Vt,
    keys: KeyEncoder,
    /// Filled by the emulator's write handler and emptied by
    /// [`TerminalPane::flush_pty_writes`]; see [`TerminalPane::new`] for why the
    /// replies are buffered instead of written from the callback.
    replies: Arc<Mutex<Vec<u8>>>,
    /// Written by [`TerminalPane::pump`], read by the painter. An
    /// `Arc<Mutex<..>>` because the element holds it across frames, and because
    /// this is the seam an off-thread emulator would later write through.
    screen: Arc<Mutex<Screen>>,
    /// Last size handed to the PTY and emulator, so a resize that does not
    /// change the grid is skipped.
    size: Size,
    /// Where the caret was drawn last frame, in window coordinates.
    ///
    /// Written by the painter (the only place that knows where the grid was laid
    /// out and which cell the cursor is on) and read by
    /// [`TerminalPane::ime_bounds`] when the platform asks where the caret is.
    ///
    /// Window coordinates because that is the frame `bounds_for_range` answers
    /// in: the platform hands the rectangle to the input method as-is (Wayland's
    /// `set_cursor_rectangle`), or offsets it by the window frame only (macOS).
    ime_caret: Option<Bounds<Pixels>>,
    /// Set once the child's output has ended.
    exited: bool,
    title: Option<String>,
}

impl TerminalPane {
    /// Open a terminal sized per `size` and start `program` with `args`.
    pub fn new(program: &str, args: &[String], cwd: Option<&Path>, size: Size) -> Result<Self> {
        Self::with_env(program, args, cwd, &[], size)
    }

    /// [`Self::new`], with `env` added to the program's environment.
    pub fn with_env(
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
        env: &[(&str, &OsStr)],
        size: Size,
    ) -> Result<Self> {
        let mut vt = Vt::new(size.cols, size.rows)?;
        // Cell pixel dimensions have to reach the emulator before any image
        // arrives: the Kitty graphics protocol sizes a placement in cells from
        // the pixel dimensions, so without this `grid_size` reports zero and the
        // image is placed nowhere. The app also resizes on layout, but a pane
        // built at a fixed size (tests included) never gets that call.
        vt.resize(size.cols, size.rows, size.cell_width, size.cell_height);
        let pty = Pty::spawn(program, args, cwd, env, size)
            .with_context(|| format!("spawn {program}"))?;

        // Terminal replies (device attributes, status reports, cursor position)
        // have to reach the child or a program that queries the terminal waits
        // forever. The callback runs inside `vt_write`, so it must not block:
        // writing straight to the PTY there could apply backpressure mid-parse.
        // Buffer instead, and let `pump` flush once parsing is done.
        let replies = Arc::new(Mutex::new(Vec::<u8>::new()));
        let replies_for_handler = replies.clone();
        vt.set_write_handler(move |bytes| match replies_for_handler.lock() {
            Ok(mut buffer) => buffer.extend_from_slice(bytes),
            Err(_) => log::warn!("terminal reply buffer poisoned; dropping reply"),
        })?;

        Ok(Self {
            output: Some(pty.output()),
            pty: Some(pty),
            vt,
            keys: KeyEncoder::new()?,
            replies,
            screen: Arc::new(Mutex::new(Screen::new(size.cols, size.rows))),
            size,
            ime_caret: None,
            exited: false,
            title: None,
        })
    }

    /// The snapshot the painter renders.
    pub fn screen(&self) -> Arc<Mutex<Screen>> {
        self.screen.clone()
    }

    /// The stream of bytes the child writes.
    ///
    /// Exposed so a caller can block until there is something to read instead of
    /// waking up on a timer: an idle terminal then costs nothing at all.
    pub fn output(&self) -> Option<Receiver<Vec<u8>>> {
        self.output.clone()
    }

    pub fn is_running(&self) -> bool {
        !self.exited
    }

    /// The working directory of the program this pane started (the shell),
    /// if it can be read: see [`Pty::cwd`]. A program the shell is running
    /// in the foreground does not change it.
    pub fn cwd(&self) -> Option<PathBuf> {
        self.pty.as_ref()?.cwd()
    }

    /// The program in the terminal's foreground now, which is not the one
    /// this pane started while that runs another. See
    /// [`Pty::foreground_program`].
    pub fn foreground_program(&self) -> Option<PathBuf> {
        self.pty.as_ref()?.foreground_program()
    }

    /// Whether the program this pane started is reading keys itself, rather
    /// than a program it is running: for a shell, whether its line editor is
    /// waiting at the prompt. See [`Pty::child_at_prompt`].
    pub fn at_prompt(&self) -> bool {
        self.pty.as_ref().is_some_and(Pty::child_at_prompt)
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Tell the pane where the caret is, so the IME's candidate window can
    /// follow it.
    ///
    /// The painter calls this every frame with the cursor quad it just drew, in
    /// window coordinates: only it knows where the grid was laid out and which
    /// cell the cursor is on. See [`TerminalPane::ime_bounds`] for how the
    /// platform uses it.
    pub fn set_ime_caret(&mut self, caret: Option<Bounds<Pixels>>) {
        self.ime_caret = caret;
    }

    /// The caret the last frame was painted with, if any.
    pub fn ime_caret(&self) -> Option<Bounds<Pixels>> {
        self.ime_caret
    }

    /// Where the IME's candidate window belongs.
    ///
    /// The platform hands this rectangle to the input method as the caret
    /// position. It is the quad the last frame drew the cursor with, so it is
    /// handed back unchanged — a pane that returned its whole rectangle instead
    /// put the candidate list in the corner no matter where the user was typing.
    ///
    /// `_element_bounds` is ignored: the painted quad is already exact, and it is
    /// asked *during* an IME event, between paints, so there is nothing fresher
    /// to derive it from.
    pub fn ime_bounds(&self, _element_bounds: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.ime_caret
    }

    /// The range the IME reports as the caret, for platforms that only ask for
    /// a position when there is marked text.
    ///
    /// Wayland's `get_ime_area` skips `bounds_for_range` entirely when there is
    /// no marked range, so a terminal that reports `None` for its own document
    /// never gets a cursor rectangle at all. The range's *value* is never used —
    /// the platform only passes it back to `bounds_for_range`, which answers
    /// from the painted caret — so an empty range is enough; `None` only while no
    /// caret has been drawn.
    pub fn ime_caret_range(&self) -> Option<Range<usize>> {
        self.ime_caret.as_ref().map(|_| 0..0)
    }

    /// Feed the child's output into the emulator and refresh the screen.
    ///
    /// Returns `false` once the child has exited, which is how the caller learns to
    /// stop pumping. Reading is non-blocking: the channel is drained with
    /// `try_recv`, so one call does bounded work no matter how chatty the child.
    pub fn pump(&mut self) -> bool {
        self.pump_bounded(usize::MAX)
    }

    /// [`TerminalPane::pump`], but returning after at most `max_chunks` reads.
    ///
    /// A frame's worth of work has to be bounded: a child that produces output
    /// faster than the painter can draw it would otherwise keep one call busy for
    /// as long as it keeps writing, and the window would never repaint.
    pub fn pump_bounded(&mut self, max_chunks: usize) -> bool {
        let Some(output) = self.output.as_ref() else {
            return false;
        };

        let mut saw_data = false;
        let mut disconnected = false;
        let mut chunks = 0usize;
        loop {
            if chunks >= max_chunks {
                break;
            }
            match output.try_recv() {
                Ok(chunk) => {
                    self.vt.feed(&chunk);
                    saw_data = true;
                    chunks += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }

        if saw_data {
            self.flush_pty_writes();
            self.refresh();
            self.title = self.vt.title();
        }

        if disconnected {
            self.exited = true;
            false
        } else {
            true
        }
    }

    /// Feed one buffer of the child's output into the emulator.
    ///
    /// For callers that already hold a chunk taken off [`TerminalPane::output`]:
    /// a chunk that the wait consumed is no longer in the channel, so it has to be
    /// fed here rather than left to the next drain.
    pub fn feed(&mut self, chunk: &[u8]) {
        self.vt.feed(chunk);
        self.flush_pty_writes();
        self.refresh();
        self.title = self.vt.title();
    }

    /// Send a keystroke to the child.
    ///
    /// `action` says whether this keystroke starts a hold or continues one; see
    /// [`KeyEncoder::encode`]. The bytes only reach a child that has asked for
    /// them: a repeat or release in legacy mode encodes to nothing.
    pub fn key(&mut self, keystroke: &Keystroke, action: KeyAction) {
        // The encoder hands back a slice of its own buffer, so the write happens
        // before the next encode; buffering per keystroke would only add latency.
        // Destructured because the encoded bytes borrow `keys` for as long as
        // they are alive, which `self.write` would conflict with.
        let Self { keys, vt, pty, .. } = self;
        let bytes = keys.encode(vt.terminal(), keystroke, action);
        let Some(pty) = pty.as_mut() else {
            return;
        };
        let typed = !bytes.is_empty();
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write keystroke to pty: {err}");
        }
        // Typing replaces what was on screen, so a selection made before it
        // would point at text that is about to move. A key that sent nothing
        // (a bare release in legacy mode) leaves it alone.
        if typed && vt.has_selection() {
            vt.clear_selection();
            self.refresh();
        }
    }

    /// A mouse button went down over the grid; see [`Vt::select_press`].
    pub fn select_press(&mut self, pos: PointerPos) {
        self.vt.select_press(pos);
        self.refresh();
    }

    /// The pointer moved with the button held; see [`Vt::select_drag`].
    ///
    /// The grid geometry is this pane's own size, so `pos.x` must be measured
    /// in the same whole-pixel cells ([`Size::cell_width`]).
    pub fn select_drag(&mut self, pos: PointerPos) {
        let height = f32::from(self.size.rows) * f32::from(self.size.cell_height.max(1));
        self.vt.select_drag(pos, self.size.cell_width, height);
        self.refresh();
    }

    /// The button came up; see [`Vt::select_release`].
    pub fn select_release(&mut self, pos: PointerPos) {
        self.vt.select_release(pos);
    }

    /// The selected text, ready for the clipboard; `None` when nothing is
    /// selected.
    pub fn selected_text(&self) -> Option<String> {
        self.vt.selected_text()
    }

    /// Whether anything is selected; cheap, unlike [`Self::selected_text`].
    pub fn has_selection(&self) -> bool {
        self.vt.has_selection()
    }

    /// Select the scrollback and the screen; see [`Vt::select_all`].
    pub fn select_all(&mut self) {
        self.vt.select_all();
        self.refresh();
    }

    /// Set the default background, text and cursor colors; see
    /// [`Vt::set_default_colors`].
    pub fn set_default_colors(&mut self, foreground: Rgb8, background: Rgb8, cursor: Rgb8) {
        self.vt.set_default_colors(foreground, background, cursor);
        self.refresh();
    }

    /// Whether the child wants the mouse; see [`Vt::is_mouse_tracking`].
    pub fn is_mouse_tracking(&self) -> bool {
        self.vt.is_mouse_tracking()
    }

    /// Report a mouse event to the child, in the protocol it asked for.
    ///
    /// Does nothing when the child is not tracking the mouse, or its mode
    /// does not report this kind of event.
    pub fn mouse(&mut self, input: MouseInput) {
        let bytes = self.vt.encode_mouse(input, self.size);
        self.write(&bytes);
    }

    /// Send the release of a key that [`TerminalPane::key`] was called for.
    pub fn key_released(&mut self, keystroke: &Keystroke) {
        let Self { keys, vt, pty, .. } = self;
        let bytes = keys.key_released(vt.terminal(), keystroke);
        let Some(pty) = pty.as_mut() else {
            return;
        };
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write key release to pty: {err}");
        }
    }

    /// Send text the user typed, such as an IME commit, to the child as is.
    pub fn type_text(&mut self, text: &str) {
        self.write(text.as_bytes());
    }

    /// Paste text into the child.
    ///
    /// Unlike [`Self::type_text`], a paste is not trusted as keystrokes: it is
    /// bracketed when the child asked for that, so a shell inserts a multi-line
    /// paste instead of running each line, and control bytes are stripped so
    /// the text cannot close the bracket itself. Pasting jumps back to the live
    /// end, where the text lands.
    pub fn paste(&mut self, text: &str) {
        let bytes = self.vt.encode_paste(text);
        self.write(&bytes);
        self.vt.scroll_to_bottom();
        self.refresh();
    }

    /// Resize the emulator and the child's window.
    pub fn resize(&mut self, size: Size) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.vt
            .resize(size.cols, size.rows, size.cell_width, size.cell_height);
        if let Some(pty) = self.pty.as_ref()
            && let Err(err) = pty.resize(size)
        {
            log::warn!("failed to resize pty: {err}");
        }
        self.refresh();
    }

    /// Scroll the viewport. Negative moves back into history.
    pub fn scroll(&mut self, lines: isize) {
        self.vt.scroll(lines);
        self.refresh();
    }

    /// Pull the emulator into the shared screen.
    fn refresh(&mut self) {
        let mut screen = self.screen.lock().unwrap_or_else(|err| err.into_inner());
        self.vt.update_screen(&mut screen);
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(pty) = self.pty.as_mut() else {
            return;
        };
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write to pty: {err}");
        }
    }

    /// Forward whatever replies the emulator produced while parsing.
    fn flush_pty_writes(&mut self) {
        let Ok(mut buffer) = self.replies.lock() else {
            return;
        };
        if buffer.is_empty() {
            return;
        }
        let replies = std::mem::take(&mut *buffer);
        drop(buffer);
        self.write(&replies);
    }
}

impl Drop for TerminalPane {
    fn drop(&mut self) {
        // Drop the receiver side first so the reader thread's next send fails and
        // it exits instead of blocking on a queue nobody drains; `Pty`'s own drop
        // then kills the child and closes the master.
        self.output = None;
    }
}
