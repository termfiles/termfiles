//! The terminal emulator.
//!
//! [`Vt`] wraps libghostty-vt — Ghostty's VT engine, the same code that backs the
//! Ghostty terminal — and turns raw child output into a [`Screen`].
//!
//! The emulator, what goes into it and how it is set up are here. The rest is
//! split by what it is about:
//!
//! - `commands` tells the commands and their outputs apart, by the shell's
//!   marks; `folds` folds an output, `heights` shows only some rows of one,
//!   and `limit` drops the oldest rows of a long one;
//! - `view` is where the view is, and how the rows are laid out in it;
//! - `draw` fills the [`Screen`] with it, by the cells and images `cells`
//!   reads;
//! - `searching` finds text in the screen and its scrollback;
//! - `selection` is selecting with the mouse, and the text selected.
//!
//! ## Threading
//!
//! libghostty-vt's types are `!Send` and `!Sync` by design: the underlying C API
//! uses thread-local state and takes no locks, so a `Vt` must be created, fed,
//! and read from a single thread. In termfiles that thread is the GPUI main
//! thread. [`Vt::feed`] is a memcpy into the emulator and [`Vt::update_screen`]
//! is one pass over the visible grid, both cheap enough that emulation does not
//! need an off-thread hop. If profiling ever says otherwise, the emulator can
//! move to a dedicated OS thread with channels on both sides; the [`Screen`]
//! boundary already lets that happen without touching the painter.
//!
//! [`Screen`]: termfiles_terminal_protocol::Screen

mod cells;
mod commands;
mod draw;
mod folds;
mod following;
mod heights;
mod limit;
mod searching;
mod selection;
mod view;

use anyhow::Context as _;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::kitty::graphics::set_png_decoder;
use libghostty_vt::paste;
use libghostty_vt::screen::{Screen as ActiveScreen, TrackedGridRef};
use libghostty_vt::style::{Palette, RgbColor};
use libghostty_vt::terminal::{CursorStyle, Mode, Point, PointCoordinate, PointSpace};
use libghostty_vt::{RenderState, Terminal, TerminalOptions};
use std::cell::RefCell;
use std::time::Instant;

use termfiles_terminal_protocol::{Blocks, CursorShape, Hyperlink, MouseInput, Rgb8, Size};

use crate::cursor_blink::CursorBlink;
use crate::escapes::Escapes;
use crate::marks::KeptMarks;
use crate::mouse::MouseReporter;
use crate::png::PngDecoder;
use crate::prompts::Prompts;
use crate::runs::Runs;
use crate::shell_marks::{ShellMark, ShellMarks};
use crate::trim;

use folds::{Fold, fold_span};
use following::Following;
use heights::{Height, Scrolled};
use limit::OUTPUT_CHECK;
use searching::Searching;
use selection::SelectionGesture;
use view::{HeldTop, KeptTop};

/// How much memory a terminal's rows may take, its scrollback with them.
///
/// `max_scrollback` is this, in bytes, though libghostty-vt documents it as
/// a number of lines. A row takes 8 bytes a column, so this keeps some
/// 64,000 rows of 120 columns, and 38,000 of 200. It is not worked out from
/// the columns: it is fixed as the terminal is made, and a pane gets its
/// width after that. The memory is taken only as rows fill it.
const SCROLLBACK_BYTES: usize = 64 * 1024 * 1024;

/// How much output is fed to the emulator before the rows of it are looked
/// at again: at most as many rows as there are bytes.
const FEED: usize = 16 * 1024;

/// How much image data the Kitty graphics protocol may store.
///
/// A non-zero limit is what enables the protocol at all; libghostty rejects
/// images outright while it is zero. 64 MiB is kitty's own default and enough
/// for several full-window images, which is what `icat`-style previews use.
const KITTY_IMAGE_STORAGE_LIMIT: u64 = 64 * 1024 * 1024;

// TODO: read the terminal colors from the user's Ghostty configuration instead
// of hard-coding them. libghostty reports whatever the *child* sets (OSC 10/11)
// and the embedder's defaults, but a termfiles theme should seed those defaults.
const DEFAULT_FG: Rgb8 = Rgb8::new(0xd7, 0xde, 0xe9);
const DEFAULT_BG: Rgb8 = Rgb8::new(0x10, 0x13, 0x18);
const DEFAULT_CURSOR: Rgb8 = Rgb8::new(0x62, 0xa0, 0xea);

/// Owns the VT state for one terminal.
pub struct Vt {
    /// Declared before `terminal` so it is dropped first: the gesture holds
    /// tracked references into the terminal's grid.
    selection: SelectionGesture,
    /// The folds made, each kept by the cells at its ends, which the
    /// emulator moves as rows rewrap and lets go of as the scrollback is
    /// trimmed. Declared before `terminal` for the same reason as
    /// `selection`.
    folds: Vec<Fold>,
    /// The outputs being followed, and how many have been. Declared before
    /// `terminal` for the same reason as `selection`.
    following: Vec<Following>,
    follows: u64,
    /// The search, while one is open. Declared before `terminal` for the same
    /// reason as `selection`.
    searching: Option<Searching>,
    /// The marks of the rows in the scrollback. Declared before `terminal`
    /// for the same reason as `selection`.
    marks: RefCell<KeptMarks>,
    mouse: MouseReporter,
    terminal: Terminal<'static, 'static>,
    render_state: RenderState<'static>,
    cursor_blink: CursorBlink,
    /// Whether the cursor blinks while the program has not said.
    blinks_by_default: bool,
    /// Scratch buffer reused while snapshotting, so filling a screen does not
    /// allocate once per cell.
    text_buf: String,
    /// Set when something the snapshot's dirty tracking does not cover has
    /// changed — the default colors, the default cursor — so the next one is rebuilt anyway.
    redraw: bool,
    /// Where the view is. The emulator's own viewport stays at the bottom,
    /// but while rows are read through it.
    top: KeptTop,
    /// How commands are shown as blocks, if they are.
    blocks: Option<Blocks>,
    /// The outputs scrolled within the rows shown of them.
    scrolled: Vec<Scrolled>,
    /// The outputs given a height of their own.
    heights: Vec<Height>,
    /// The commands run: how long each took, and the status it ended with.
    runs: Runs,
    prompts: Prompts,
    shell_marks: ShellMarks,
    /// Where the top of the view is held, if it is; see [`Vt::hold_view`].
    held: Option<HeldTop>,
    /// The first cell of the prompt that was at the top of the emulator's
    /// screen with nothing under it, which is how clearing it leaves it.
    /// What is above it is out of view until it is scrolled back to.
    cleared: Option<TrackedGridRef>,
    /// Whether the shell has marked a prompt. With none left in the scrollback,
    /// all there is is then the output of one whose prompt is gone.
    marks_prompts: bool,
    /// Whether the program in the foreground reads keys itself. What it
    /// draws is then shown whole: it may be a menu or an editor.
    reading_keys: bool,
    /// What was dropped of the outputs, each by its first cell that is left.
    dropped: Vec<(TrackedGridRef, usize)>,
    escapes: Escapes,
    /// How many rows the output since the last look at how long it is may have
    /// taken.
    fed_rows: usize,
    /// What is known of the rows of the output being printed.
    checked: trim::Checked,
    /// Whether long outputs have their oldest rows dropped: until that goes
    /// wrong, which may have lost rows.
    limits_outputs: bool,
    /// A cell's size in pixels, as the emulator was told.
    cell_size: (u16, u16),
}

/// The row of the screen a tracked cell is on now; `None` once the emulator
/// has let go of it.
pub(crate) fn tracked_row(cell: &TrackedGridRef) -> Option<usize> {
    let point = cell.point(PointSpace::Screen).ok().flatten()?;
    Some(point.y as usize)
}

fn rgb_color(color: Rgb8) -> RgbColor {
    RgbColor {
        r: color.r,
        g: color.g,
        b: color.b,
    }
}

impl Vt {
    /// Create a terminal with no attached process.
    pub fn new(cols: u16, rows: u16) -> anyhow::Result<Self> {
        let cols = cols.max(1);
        let rows = rows.max(1);

        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: SCROLLBACK_BYTES,
        })?;

        terminal
            .set_default_fg_color(Some(rgb_color(DEFAULT_FG)))?
            .set_default_bg_color(Some(rgb_color(DEFAULT_BG)))?
            .set_default_cursor_color(Some(rgb_color(DEFAULT_CURSOR)))?
            .set_default_color_palette(Some(Palette::default()))?;

        // Enabling the protocol is two steps: a non-zero storage limit, and a
        // PNG decoder for `f=100` payloads (what every real program sends —
        // raw RGB is only used by hand-rolled writers). Both are terminal-wide,
        // so they are set once here rather than per frame.
        terminal
            .set_kitty_image_storage_limit(KITTY_IMAGE_STORAGE_LIMIT)
            .context("enable kitty graphics")?;
        set_png_decoder(Some(Box::<PngDecoder>::default()))?;

        Ok(Self {
            selection: SelectionGesture::new()?,
            mouse: MouseReporter::new()?,
            terminal,
            render_state: RenderState::new()?,
            cursor_blink: CursorBlink::default(),
            blinks_by_default: false,
            text_buf: String::new(),
            redraw: false,
            top: KeptTop::Bottom,
            blocks: None,
            scrolled: Vec::new(),
            heights: Vec::new(),
            runs: Runs::default(),
            prompts: Prompts::default(),
            shell_marks: ShellMarks::default(),
            held: None,
            cleared: None,
            marks_prompts: false,
            reading_keys: false,
            dropped: Vec::new(),
            escapes: Escapes::default(),
            fed_rows: 0,
            checked: trim::Checked::default(),
            limits_outputs: true,
            cell_size: (0, 0),
            folds: Vec::new(),
            following: Vec::new(),
            follows: 0,
            searching: None,
            marks: RefCell::default(),
        })
    }

    /// Whether the child has turned on a mouse tracking mode, and so wants
    /// clicks, drags and the wheel instead of the terminal acting on them.
    pub fn is_mouse_tracking(&self) -> bool {
        self.terminal.is_mouse_tracking().unwrap_or(false)
    }

    /// The bytes a mouse event should send the child, in whatever protocol
    /// it asked for; empty when its tracking mode does not report this event.
    ///
    /// `input` is over a row of the view, which the child knows as the row
    /// of the viewport it shows; nothing is sent over one it does not know,
    /// a folded line or one outside the viewport.
    pub fn encode_mouse(&mut self, mut input: MouseInput, size: Size) -> Vec<u8> {
        let view = self.pointed();
        let viewport_top = self.viewport_row();
        if !view.is_viewport(viewport_top) {
            let Some(row) = view
                .rows
                .get(usize::from(input.pos.row))
                .and_then(|shown| shown.row())
                .and_then(|y| y.checked_sub(viewport_top))
                .filter(|&row| row < usize::from(size.rows))
            else {
                return Vec::new();
            };
            let moved = row as f32 - f32::from(input.pos.row);
            input.pos.y += moved * f32::from(size.cell_height);
            input.pos.row = row as u16;
        }
        let Self {
            mouse, terminal, ..
        } = self;
        mouse.encode(terminal, input, size)
    }

    /// Drop what is kept of rows the emulator has let go of, as it trims the
    /// scrollback or clears it.
    fn drop_lost(&mut self) {
        let kept = |row: &TrackedGridRef| tracked_row(row).is_some();
        let before = self.folds.len();
        self.folds
            .retain(|fold| fold_span(fold).is_some_and(|span| span.last > span.first));
        self.redraw |= self.folds.len() != before;
        self.heights.retain(|height| kept(&height.output));
        self.runs.drop_lost();
        self.prompts.drop_lost();
        self.held.take_if(|held| !kept(&held.row));
        self.dropped.retain(|(row, _)| kept(row));
        self.cleared.take_if(|row| !kept(row));
        self.scrolled
            .retain(|scrolled| kept(&scrolled.output) && kept(&scrolled.top));
    }

    /// Track the first cell of the row the cursor is on. `None` while a program has a
    /// screen of its own.
    fn track_cursor_row(&self) -> Option<TrackedGridRef> {
        let is_primary = matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary));
        let cursor = usize::from(self.terminal.cursor_y().ok()?);
        { is_primary.then(|| self.active_top() + cursor) }.and_then(|y| self.track_row(y))
    }

    /// Track the first cell of row `y` of the screen.
    fn track_row(&self, y: usize) -> Option<TrackedGridRef> {
        let y = u32::try_from(y).ok()?;
        self.terminal
            .track_grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .ok()
    }

    /// Show each command as a block of its own, or stop.
    pub fn set_blocks(&mut self, blocks: Option<Blocks>) {
        self.redraw |= self.blocks != blocks;
        self.blocks = blocks;
    }

    /// Say whether the program in the foreground reads keys itself.
    pub fn set_reading_keys(&mut self, reading: bool) {
        self.redraw |= self.reading_keys != reading;
        self.reading_keys = reading;
    }

    /// The first row of the emulator's own screen, below its scrollback.
    fn active_top(&self) -> usize {
        self.total_rows().saturating_sub(self.rows())
    }

    /// How many rows the screen has with its scrollback.
    fn total_rows(&self) -> usize {
        self.terminal.total_rows().unwrap_or(0)
    }

    fn rows(&self) -> usize {
        usize::from(self.terminal.rows().unwrap_or(1).max(1))
    }

    /// The link in this cell of the viewport: one the child marked with OSC
    /// 8, or an address in the text.
    pub fn hyperlink_at(&self, col: u16, row: u16) -> Option<Hyperlink> {
        let view: Vec<Option<u32>> = self
            .pointed()
            .rows
            .iter()
            .map(|shown| shown.row().and_then(|y| u32::try_from(y).ok()))
            .collect();
        crate::hyperlink::at(&self.terminal, &view, col, row)
    }

    /// The emulator handle, for things that need terminal modes rather than
    /// contents — key encoding, most importantly.
    pub fn terminal(&self) -> &Terminal<'static, 'static> {
        &self.terminal
    }

    /// Feed raw child output to the emulator.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.feed_read_at(bytes, Instant::now());
    }

    /// [`Vt::feed`], of bytes read from the program at `at`, which can be a
    /// while ago: how long a command ran goes by that.
    pub fn feed_read_at(&mut self, bytes: &[u8], at: Instant) {
        for bytes in bytes.chunks(FEED) {
            // Where a line has ended the cursor is easily put back, with no
            // character yet to be combined with the next.
            let line_end = bytes.iter().rposition(|&byte| byte == b'\n');
            let (lines, rest) = bytes.split_at(line_end.map_or(0, |at| at + 1));
            if !lines.is_empty() {
                self.write(lines, at);
                let cols = usize::from(self.terminal.cols().unwrap_or(1).max(1));
                let line_ends = lines.iter().filter(|&&byte| byte == b'\n').count();
                self.fed_rows += line_ends.max(lines.len() / cols);
                if self.fed_rows >= OUTPUT_CHECK {
                    let fed = std::mem::take(&mut self.fed_rows);
                    self.settle_followed();
                    self.limit_output(fed);
                }
            }
            self.write(rest, at);
        }
    }

    fn write(&mut self, mut bytes: &[u8], at: Instant) {
        while !bytes.is_empty() {
            // Up to a mark, for the emulator to be where it was sent.
            let (length, mark) = self.shell_marks.next(bytes);
            let (read, rest) = bytes.split_at(length);
            self.terminal.vt_write(read);
            self.escapes.read(read);
            self.redraw |= self.cursor_blink.read(read);
            match mark {
                Some(ShellMark::Prompt) => {
                    if let Some(first) = self.track_cursor_row() {
                        self.prompts.draw(first);
                    }
                }
                Some(ShellMark::Input) => {
                    if let Some(cell) = self.track_cursor_row() {
                        self.prompts.draw_input(cell);
                    }
                }
                Some(ShellMark::Started) => {
                    self.end_followed_before();
                    self.start_run(at);
                }
                Some(ShellMark::Ended(status)) => {
                    if self.runs.end(status, at) {
                        self.redraw = true;
                        self.end_followed();
                    }
                }
                None => {}
            }
            bytes = rest;
        }
    }

    /// Register the callback that receives terminal responses (device
    /// attributes, status reports, cursor position reports, ...), which must be
    /// forwarded to the child.
    ///
    /// It runs synchronously inside [`Vt::feed`], so it must not block: a program
    /// that asks where the cursor is waits until the reply reaches the PTY.
    /// Registering replaces the previous callback rather than adding another.
    pub fn set_write_handler<F: FnMut(&[u8]) + 'static>(&mut self, mut handler: F) -> VtResult<()> {
        self.terminal
            .on_pty_write(move |_terminal, data| handler(data))
            .map(|_| ())
    }

    /// Resize the emulated screen.
    ///
    /// libghostty reflows the primary screen and records the pixel size, which
    /// image protocols and size-report queries read back.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_width: u16, cell_height: u16) {
        if cols == 0 || rows == 0 {
            return;
        }
        if let Err(err) =
            self.terminal
                .resize(cols, rows, u32::from(cell_width), u32::from(cell_height))
        {
            log::warn!("terminal resize to {cols}x{rows} failed: {err}");
        }
        self.cell_size = (cell_width, cell_height);
        self.marks.get_mut().forget();
        self.checked.forget();
    }

    /// Number of scrollback rows above the viewport.
    pub fn scrollback_rows(&self) -> usize {
        self.terminal.scrollback_rows().unwrap_or(0)
    }

    /// Set the colors the terminal uses where the program has not set its
    /// own: the background, the text, and the cursor.
    ///
    /// The terminal was created with built-in defaults; this replaces them,
    /// and the next screen update redraws with the new ones.
    pub fn set_default_colors(&mut self, foreground: Rgb8, background: Rgb8, cursor: Rgb8) {
        let result = self
            .terminal
            .set_default_fg_color(Some(rgb_color(foreground)))
            .and_then(|terminal| terminal.set_default_bg_color(Some(rgb_color(background))))
            .and_then(|terminal| terminal.set_default_cursor_color(Some(rgb_color(cursor))));
        if let Err(err) = result {
            log::warn!("failed to set the terminal's default colors: {err}");
        }
        self.redraw = true;
    }

    /// Set the shape the cursor has, and whether it blinks, where the
    /// program has not said (DECSCUSR), and once it asks for the default one (`CSI 0 SP q`) or resets the
    /// terminal.
    pub fn set_default_cursor(&mut self, shape: CursorShape, blinking: bool) {
        let style = match shape {
            CursorShape::Block => CursorStyle::Block,
            CursorShape::Bar => CursorStyle::Bar,
            CursorShape::Underline => CursorStyle::Underline,
        };
        if let Err(err) = self.terminal.set_default_cursor_style(Some(style)) {
            log::warn!("failed to set the default shape of the cursor: {err}");
        }
        self.blinks_by_default = blinking;
        self.redraw = true;
    }

    /// The bytes a paste of `text` should put on the wire.
    ///
    /// Ghostty's own encoder does the work: it replaces control bytes (ESC
    /// among them, which defuses a pasted `ESC[201~` that would end the
    /// bracket early and run what follows), wraps the text in bracketed-paste
    /// markers when the child has turned mode 2004 on, and otherwise turns
    /// newlines into carriage returns, the way a keyboard Enter sends them.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        let bracketed = self.terminal.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
        let mut data = text.as_bytes().to_vec();
        // Encoding is byte-for-byte, plus `ESC[200~` and `ESC[201~` around it.
        let mut buf = vec![0; data.len() + 12];
        match paste::encode(&mut data, bracketed, &mut buf) {
            Ok(len) => {
                buf.truncate(len);
                buf
            }
            Err(err) => {
                log::warn!("failed to encode a paste of {} bytes: {err}", text.len());
                Vec::new()
            }
        }
    }

    /// The terminal title, as set by the child via OSC 0/2.
    pub fn title(&self) -> Option<String> {
        self.terminal.title().ok().map(str::to_owned)
    }
}
