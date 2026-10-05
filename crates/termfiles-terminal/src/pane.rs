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

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use flume::{Receiver, TryRecvError};
use gpui::Keystroke;

use crate::input::{KeyAction, KeyEncoder};
use crate::pty::{Pty, Size};
use crate::screen::Screen;
use crate::vt::Vt;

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
    /// Set once the child's output has ended.
    exited: bool,
    title: Option<String>,
}

impl TerminalPane {
    /// Open a terminal sized per `size` and start `program` with `args`.
    pub fn new(program: &str, args: &[String], cwd: Option<&Path>, size: Size) -> Result<Self> {
        let mut vt = Vt::new(size.cols, size.rows)?;
        let pty =
            Pty::spawn(program, args, cwd, size).with_context(|| format!("spawn {program}"))?;

        // Terminal replies (device attributes, status reports, cursor position)
        // have to reach the child or a program that queries the terminal waits
        // forever. The callback runs inside `vt_write`, so it must not block:
        // writing straight to the PTY there could apply backpressure mid-parse.
        // Buffer instead, and let `pump` flush once parsing is done.
        let replies = Arc::new(Mutex::new(Vec::<u8>::new()));
        let replies_for_handler = replies.clone();
        vt.set_write_handler(move |bytes| {
            match replies_for_handler.lock() {
                Ok(mut buffer) => buffer.extend_from_slice(bytes),
                Err(_) => log::warn!("terminal reply buffer poisoned; dropping reply"),
            }
        })?;

        Ok(Self {
            output: Some(pty.output()),
            pty: Some(pty),
            vt,
            keys: KeyEncoder::new()?,
            replies,
            screen: Arc::new(Mutex::new(Screen::new(size.cols, size.rows))),
            size,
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

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Feed the child's output into the emulator and refresh the screen.
    ///
    /// Returns `false` once the child is gone, which is how the caller learns to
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
    /// a chunk that the wait consumed is gone from the channel, so it has to be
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
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write keystroke to pty: {err}");
        }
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

    /// Send literal text, such as a paste or an IME commit, to the child.
    pub fn paste(&mut self, text: &str) {
        self.write(text.as_bytes());
    }

    /// Resize the emulator and the child's window.
    pub fn resize(&mut self, size: Size) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.vt
            .resize(size.cols, size.rows, size.cell_width, size.cell_height);
        if let Some(pty) = self.pty.as_ref() {
            if let Err(err) = pty.resize(size) {
                log::warn!("failed to resize pty: {err}");
            }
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
