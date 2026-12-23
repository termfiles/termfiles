//! A terminal's core: the PTY, the emulator, and the plumbing between them.
//!
//! The pane owns three pieces that must stay on the UI thread (the emulator, the
//! key encoder, and the snapshot) plus one whose whole point is to get off it (the
//! PTY, with a thread to read and one to write). Bytes flow:
//!
//! ```text
//!   child --[reader thread]--> flume channel --> pump() --> Vt::feed --> Screen
//!   child <--[writer thread]-- Pty::write <--- keystrokes / terminal replies
//! ```
//!
//! Nothing here knows about the application or gpui: a [`Terminal`] is
//! driven by commands ([`Terminal::handle`]) and by [`Terminal::pump`] as the
//! child writes, and its screen is read through [`Terminal::screen`].

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use flume::{Receiver, TryRecvError};
use termfiles_terminal_protocol::{
    Command, CursorShape, KeyAction, Keystroke, MouseInput, PointerPos, Printed, Reply, Rgb8,
    Screen, SharedScreen, Size, State, Update,
};

use crate::input::KeyEncoder;
use crate::pty::{Chunk, Pty};
use crate::vt::Vt;

/// A terminal running a child process.
pub struct Terminal {
    pty: Option<Pty>,
    /// The child's output. Cloned out of the PTY so the pump can hold it while
    /// the PTY itself stays owned here for writing and resizing.
    output: Option<Receiver<Chunk>>,
    vt: Vt,
    keys: KeyEncoder,
    /// Filled by the emulator's write handler and emptied by
    /// [`Terminal::flush_pty_writes`]; see [`Terminal::new`] for why the
    /// replies are buffered instead of written from the callback.
    replies: Arc<Mutex<Vec<u8>>>,
    /// Written by [`Terminal::pump`], read by the painter. An
    /// `Arc<Mutex<..>>` because the element holds it across frames, and because
    /// this is the seam an off-thread emulator would later write through.
    screen: SharedScreen,
    /// Last size handed to the PTY and emulator, so a resize that does not
    /// change the grid is skipped.
    size: Size,
    /// Set once the child's output has ended.
    exited: bool,
    title: Option<String>,
}

impl Terminal {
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
        // forever. The callback runs inside `vt_write`, which has the emulator,
        // so it only notes them, and `pump` writes them once parsing is done.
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
            exited: false,
            title: None,
        })
    }

    /// The snapshot the painter renders.
    pub fn screen(&self) -> SharedScreen {
        self.screen.clone()
    }

    /// The stream of bytes the child writes.
    ///
    /// Exposed so a caller can block until there is something to read instead of
    /// waking up on a timer: an idle terminal then costs nothing at all.
    pub fn output(&self) -> Option<Receiver<Chunk>> {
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

    /// Feed the child's output into the emulator and refresh the screen.
    ///
    /// Returns `false` once the child has exited, which is how the caller learns to
    /// stop pumping. Reading is non-blocking: the channel is drained with
    /// `try_recv`, so one call does bounded work no matter how chatty the child.
    pub fn pump(&mut self) -> bool {
        self.pump_bounded(usize::MAX, Duration::MAX)
    }

    /// [`Terminal::pump`], but returning after at most `max_chunks` reads, or
    /// once it has taken `time`.
    ///
    /// A frame's worth of work has to be bounded: a child that produces output
    /// faster than the painter can draw it would otherwise keep one call busy for
    /// as long as it keeps writing, and the window would never repaint.
    ///
    /// Both are needed: how long a chunk takes goes by how many lines it has,
    /// and one of the shortest (`yes`) takes a hundred times one of long ones.
    pub fn pump_bounded(&mut self, max_chunks: usize, time: Duration) -> bool {
        let start = Instant::now();
        let Some(output) = self.output.as_ref() else {
            return false;
        };

        let mut saw_data = false;
        let mut disconnected = false;
        let mut chunks = 0usize;
        loop {
            if chunks >= max_chunks || start.elapsed() >= time {
                break;
            }
            match output.try_recv() {
                Ok(chunk) => {
                    self.vt.feed_read_at(&chunk.bytes, chunk.at);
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

    /// Feed bytes into the emulator as if the child had just written them.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.feed_chunk(&Chunk {
            bytes: bytes.to_vec(),
            at: Instant::now(),
        });
    }

    /// Feed one buffer of the child's output into the emulator.
    ///
    /// For callers that already hold a [`Chunk`] taken off [`Terminal::output`]:
    /// a chunk that the wait consumed is no longer in the channel, so it has to be
    /// fed here rather than left to the next drain.
    pub fn feed_chunk(&mut self, chunk: &Chunk) {
        self.vt.feed_read_at(&chunk.bytes, chunk.at);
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
        let Some(pty) = pty.as_ref() else {
            return;
        };
        let typed = !bytes.is_empty();
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write keystroke to pty: {err}");
        }
        // A key that sent nothing (a bare release in legacy mode, a lone
        // modifier) leaves the view and the selection alone.
        if typed {
            self.typed();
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

    /// The output of the last command; see [`Vt::last_output`].
    pub fn last_output(&self) -> Option<String> {
        self.vt.last_output()
    }

    /// What a followed output has printed since this was last asked; see
    /// [`Vt::take_printed`]. With the child, its output has ended too.
    fn take_printed(&mut self, id: u64) -> Option<Printed> {
        let mut printed = self.vt.take_printed(id)?;
        if self.exited && !printed.ended {
            printed.settled += &std::mem::take(&mut printed.rest);
            printed.ended = true;
            self.vt.unfollow(id);
        }
        Some(printed)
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

    /// Set the default cursor; see [`Vt::set_default_cursor`].
    pub fn set_default_cursor(&mut self, shape: CursorShape, blinking: bool) {
        self.vt.set_default_cursor(shape, blinking);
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

    /// Send the release of a key that [`Terminal::key`] was called for.
    pub fn key_released(&mut self, keystroke: &Keystroke) {
        let Self { keys, vt, pty, .. } = self;
        let bytes = keys.key_released(vt.terminal(), keystroke);
        let Some(pty) = pty.as_ref() else {
            return;
        };
        if let Err(err) = pty.write(bytes) {
            log::warn!("failed to write key release to pty: {err}");
        }
    }

    /// Send text the user typed, such as an IME commit, to the child as is.
    pub fn type_text(&mut self, text: &str) {
        self.write(text.as_bytes());
        if !text.is_empty() {
            self.typed();
        }
    }

    /// After the user typed something: jump back to the live end, where it
    /// is echoed, and drop the selection, which would point at text that is
    /// about to move.
    fn typed(&mut self) {
        self.vt.scroll_to_bottom();
        self.vt.clear_selection();
        self.refresh();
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

    /// Scroll to a prompt; see [`Vt::scroll_to_prompt`].
    pub fn scroll_to_prompt(&mut self, count: isize) {
        self.vt.scroll_to_prompt(count);
        self.refresh();
    }

    /// Do `command`, returning what it changed and, for one asking
    /// something, the answer.
    ///
    /// [`Command::StartReading`] changes nothing here: it is for whoever
    /// waits on [`Self::output`] to start doing so.
    pub fn handle(&mut self, command: Command) -> Update {
        let mut output = false;
        let reply = match command {
            Command::Key(keystroke, action) => {
                self.key(&keystroke, action);
                None
            }
            Command::KeyReleased(keystroke) => {
                self.key_released(&keystroke);
                None
            }
            Command::TypeText(text) => {
                self.type_text(&text);
                None
            }
            Command::Paste(text) => {
                self.paste(&text);
                None
            }
            Command::Mouse(input) => {
                self.mouse(input);
                None
            }
            Command::SelectPress(pos) => {
                self.select_press(pos);
                None
            }
            Command::SelectDrag(pos) => {
                self.select_drag(pos);
                None
            }
            Command::SelectRelease(pos) => {
                self.select_release(pos);
                None
            }
            Command::SelectAll => {
                self.select_all();
                None
            }
            Command::Scroll(lines) => {
                self.scroll(lines);
                None
            }
            Command::RowsToPrompt(count) => Some(Reply::Rows(self.vt.rows_to_prompt(count))),
            Command::ScrollToPrompt(count) => {
                self.scroll_to_prompt(count);
                None
            }
            Command::ToggleFold { row } => {
                self.vt.toggle_fold(row);
                self.refresh();
                None
            }
            Command::FoldLastOutput => {
                self.vt.fold_last_output();
                self.refresh();
                None
            }
            Command::UnfoldAll => {
                self.vt.unfold_all();
                self.refresh();
                None
            }
            Command::ScrollOutput { row, lines } => {
                self.vt.scroll_output(row, lines);
                self.refresh();
                None
            }
            Command::ToggleOutputHeight { row } => {
                self.vt.toggle_output_height(row);
                self.refresh();
                None
            }
            Command::SetOutputHeight { output, rows } => {
                self.vt.set_output_height(output, rows);
                self.refresh();
                None
            }
            Command::HoldView(hold) => {
                self.vt.hold_view(hold);
                self.refresh();
                None
            }
            Command::SetBlocks(blocks) => {
                self.vt.set_blocks(blocks);
                self.refresh();
                None
            }
            Command::OutputHeightAt { row } => {
                Some(Reply::OutputHeight(self.vt.output_height_at(row)))
            }
            Command::Resize(size) => {
                self.resize(size);
                None
            }
            Command::SetDefaultColors {
                foreground,
                background,
                cursor,
            } => {
                self.set_default_colors(foreground, background, cursor);
                None
            }
            Command::SetDefaultCursor { shape, blinking } => {
                self.set_default_cursor(shape, blinking);
                None
            }
            Command::StartReading => None,
            Command::ReadNow => {
                output = self.read_now();
                None
            }
            Command::Feed(bytes) => {
                self.feed(&bytes);
                output = true;
                None
            }
            Command::SelectedText => Some(Reply::Text(self.selected_text())),
            Command::LastOutput => Some(Reply::Text(self.last_output())),
            Command::OutputAt { row } => Some(Reply::Text(self.vt.output_at_row(row))),
            Command::CommandOf { block } => Some(Reply::Text(self.vt.command_of(block))),
            Command::Follow { row } => Some(Reply::Followed(self.vt.follow(row))),
            Command::Unfollow { id } => {
                self.vt.unfollow(id);
                None
            }
            Command::IsFollowed { row } => Some(Reply::Yes(self.vt.is_followed(row))),
            Command::TakePrinted { id } => Some(Reply::Printed(self.take_printed(id))),
            Command::Search(query) => {
                self.vt.search(&query);
                self.refresh();
                None
            }
            Command::SearchOutput { row } => {
                let is_there = self.vt.search_output(row);
                self.refresh();
                Some(Reply::Yes(is_there))
            }
            Command::WidenSearch => {
                self.vt.widen_search();
                self.refresh();
                None
            }
            Command::GoToMatch { back } => {
                self.vt.go_to_match(back);
                self.refresh();
                None
            }
            Command::EndSearch => {
                self.vt.end_search();
                self.refresh();
                None
            }
            Command::FoldableAt { row } => Some(Reply::Foldable(self.vt.foldable_at(row))),
            Command::HyperlinkAt { col, row } => {
                Some(Reply::Hyperlink(self.vt.hyperlink_at(col, row)))
            }
            Command::Cwd => Some(Reply::Path(self.cwd())),
            Command::ForegroundProgram => Some(Reply::Path(self.foreground_program())),
            Command::AtPrompt => Some(Reply::Yes(self.at_prompt())),
        };
        Update {
            output,
            reply,
            ..self.update()
        }
    }

    /// What the terminal shows besides its screen, as it is now.
    pub fn state(&self) -> State {
        State {
            title: self.title.clone(),
            running: !self.exited,
            mouse_tracking: self.is_mouse_tracking(),
            has_selection: self.has_selection(),
            matches: self.vt.matches(),
            size: self.size,
        }
    }

    /// The state now, as an update that took in no output.
    pub fn update(&self) -> Update {
        Update {
            state: self.state(),
            output: false,
            reply: None,
        }
    }

    /// Take in what the child has written so far, without waiting for
    /// more: whether anything came.
    fn read_now(&mut self) -> bool {
        let Some(output) = self.output.clone() else {
            return false;
        };
        let mut any = false;
        while let Ok(chunk) = output.try_recv() {
            self.feed_chunk(&chunk);
            any = true;
        }
        // Notes the end too, which may come with nothing more written.
        self.pump();
        any
    }

    /// Pull the emulator into the shared screen.
    fn refresh(&mut self) {
        let reads_keys = self.pty.as_ref().is_some_and(Pty::program_reads_keys);
        self.vt.set_reading_keys(reads_keys);
        let mut screen = self.screen.lock().unwrap_or_else(|err| err.into_inner());
        self.vt.update_screen(&mut screen);
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(pty) = self.pty.as_ref() else {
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

impl Drop for Terminal {
    fn drop(&mut self) {
        // Drop the receiver side first so the reader thread's next send fails and
        // it exits instead of blocking on a queue nobody drains; `Pty`'s own drop
        // then kills the child and closes the master.
        self.output = None;
    }
}
