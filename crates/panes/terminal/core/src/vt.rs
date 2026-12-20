//! The terminal emulator.
//!
//! [`Vt`] wraps libghostty-vt — Ghostty's VT engine, the same code that backs the
//! Ghostty terminal — and turns raw child output into a [`Screen`].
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

use anyhow::Context as _;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::fmt::Format;
use libghostty_vt::kitty::graphics::{ImageFormat, PlacementIterator, set_png_decoder};
use libghostty_vt::paste;
use libghostty_vt::render::{
    CellIteration, CellIterator, CursorVisualStyle, Dirty, RowIterator, Snapshot,
};
use libghostty_vt::screen::GridRef;
use libghostty_vt::screen::{
    CellSemanticContent, CellWide, RowSemanticPrompt, Screen as ActiveScreen, TrackedGridRef,
};
use libghostty_vt::selection::gesture::{DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent};
use libghostty_vt::selection::{FormatOptions, Selection};
use libghostty_vt::style::{Palette, RgbColor, StyleColor, Underline};
use libghostty_vt::terminal::{CursorStyle, Mode, ScrollViewport};
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};
use libghostty_vt::{RenderState, Terminal, TerminalOptions};
use std::cell::RefCell;
use std::time::{Duration, Instant};

use termfiles_terminal_protocol::{
    Attrs, Blocks, Cell, Cursor, CursorShape, Foldable, Frame, FrameOutput, Hyperlink, Image,
    MouseInput, OutputHeight, OutputUses, OutputWindow, PixelFormat, Placement, PointerPos, Rgb8,
    Screen, SelectedSpan, Size,
};

use crate::cursor_blink::CursorBlink;
use crate::escapes::Escapes;
use crate::layout::{Block, Cut, Dropped, Layout, Place, Shown, Span, Top, View, Window};
use crate::marks::{KeptMarks, RowMarks};
use crate::mouse::MouseReporter;
use crate::png::PngDecoder;
use crate::runs::{RunMark, RunMarks, Runs};
use crate::trim;

/// How much memory a terminal's rows may take, its scrollback with them.
///
/// `max_scrollback` is this, in bytes, though libghostty-vt documents it as
/// a number of lines. A row takes 8 bytes a column, so this keeps some
/// 64,000 rows of 120 columns, and 38,000 of 200. It is not worked out from
/// the columns: it is fixed as the terminal is made, and a pane gets its
/// width after that. The memory is taken only as rows fill it.
const SCROLLBACK_BYTES: usize = 64 * 1024 * 1024;

/// How many rows of one output are kept, so that it does not push what came
/// before it out of the scrollback.
const OUTPUT_ROWS: usize = 10_000;

/// How many rows more than that an output has before its oldest are dropped.
/// They are moved a row at a time, so as many coloured ones take some ten
/// milliseconds, and plain ones a few.
const OUTPUT_ROWS_OVER: usize = 500;

/// The same while the rows come so fast that this many are printed at once.
/// Dropping them then mostly takes as long however many go (see
/// [`crate::trim`]).
const OUTPUT_ROWS_OVER_FAST: usize = 5_000;
const FAST: usize = 1_000;

/// How many rows of output there are between looks at how long it is.
const OUTPUT_CHECK: usize = 500;

/// How long an output is before its rows are read, to tell whether its oldest
/// can be dropped. At each look as many are read as [`OUTPUT_READ`] times
/// those that came since the last, so that all have been once some have to
/// go, with no long wait for it.
const OUTPUT_READ_FROM: usize = OUTPUT_ROWS - 6 * OUTPUT_CHECK;
const OUTPUT_READ: usize = 4;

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

/// How long two clicks may be apart and still count as a double or triple
/// click, which select a word and a line.
const REPEAT_CLICK_INTERVAL: Duration = Duration::from_millis(500);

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
    run_marks: RunMarks,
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

/// Where the top of the view is, kept by a cell, as a [`Place`] is by a row.
enum KeptTop {
    Bottom,
    At { row: TrackedGridRef, offset: isize },
}

/// An output of which a window shows other rows than the last: its first
/// cell, and the first of the row at the window's top.
struct Scrolled {
    output: TrackedGridRef,
    top: TrackedGridRef,
}

/// An output that is not to be as tall as is allowed for any, told by its
/// first cell: the most rows shown of it, or `None` for all of them.
struct Height {
    output: TrackedGridRef,
    rows: Option<usize>,
}

/// A place the top of the view is held at, kept as [`KeptTop`] is.
struct HeldTop {
    row: TrackedGridRef,
    offset: isize,
    /// Whether the view followed the output before.
    followed: bool,
}

/// A command's output folded away, kept by its first cell and its last.
struct Fold {
    first: TrackedGridRef,
    last: TrackedGridRef,
}

/// Ghostty's selection gesture state machine and the reusable events fed to it.
///
/// The gesture turns pointer presses, drags and releases into a selection —
/// a single click and drag selects a range, a double click a word, a triple
/// click a line — and keeps its anchor as a *tracked* grid reference, so
/// output arriving mid-drag does not invalidate it. The selection it returns
/// is installed on the terminal, which tracks it from then on.
struct SelectionGesture {
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    /// What press times are measured from; only the gaps between them matter.
    epoch: Instant,
    /// Set when the selection changes. Libghostty's dirty tracking is about
    /// grid contents, so the next snapshot is rebuilt regardless.
    changed: bool,
    /// Whether a selection has been installed and not cleared since. Kept so
    /// that asking — which every keystroke does — costs nothing.
    active: bool,
    /// The cells it ends at, which libghostty does not tell.
    ends: Option<[TrackedGridRef; 2]>,
    /// Whether the button is down, and may go on to select.
    held: bool,
}

/// Make this the terminal's selection, and keep in `ends` where it ends.
/// Returns whether anything is selected.
fn install_selection(
    terminal: &Terminal<'static, 'static>,
    ends: &mut Option<[TrackedGridRef; 2]>,
    selected: Option<&Selection<'_>>,
) -> VtResult<bool> {
    terminal.set_selection(selected)?;
    let track = |grid: GridRef<'_>| {
        let at = terminal
            .point_from_grid_ref(&grid, PointSpace::Screen)
            .ok()??;
        terminal.track_grid_ref(Point::Screen(at)).ok()
    };
    *ends = selected.and_then(|selected| Some([track(selected.start())?, track(selected.end())?]));
    Ok(selected.is_some())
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

        let mut press = PressEvent::new()?;
        press.set_repeat_interval(REPEAT_CLICK_INTERVAL)?;

        Ok(Self {
            selection: SelectionGesture {
                gesture: Gesture::new()?,
                press,
                drag: DragEvent::new()?,
                release: ReleaseEvent::new()?,
                epoch: Instant::now(),
                changed: false,
                active: false,
                ends: None,
                held: false,
            },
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
            run_marks: RunMarks::default(),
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
            marks: RefCell::default(),
        })
    }

    /// The grid reference for a cell of the view, clamped onto the grid. A
    /// folded line stands for its first row, and a line showing none for
    /// the last row before it.
    fn grid_ref_at<'t>(
        terminal: &'t Terminal<'static, 'static>,
        view: &View,
        pos: PointerPos,
    ) -> Option<GridRef<'t>> {
        let cols = terminal.cols().unwrap_or(1).max(1);
        // The empty line before a block is taken as the row above it.
        let upto = (usize::from(pos.row) + 1).min(view.rows.len());
        let y = view.rows[..upto]
            .iter()
            .rev()
            .chain(&view.rows[upto..])
            .find_map(|shown| shown.pressed())?;
        terminal
            .grid_ref(Point::Screen(PointCoordinate {
                x: pos.col.min(cols - 1),
                y: u32::try_from(y).ok()?,
            }))
            .ok()
    }

    /// A mouse button went down over the grid: start a selection gesture.
    ///
    /// A single click clears any selection; a quick second or third click in
    /// the same place selects the word or line under it.
    pub fn select_press(&mut self, pos: PointerPos) {
        self.selection.held = true;
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let Some(grid_ref) = Self::grid_ref_at(terminal, &view, pos) else {
            return;
        };
        let result = selection
            .press
            .set_position(f64::from(pos.x), f64::from(pos.y))
            .and_then(|press| press.set_time(selection.epoch.elapsed()))
            .and_then(|press| press.apply(&mut selection.gesture, terminal, grid_ref))
            .and_then(|selected| {
                install_selection(terminal, &mut selection.ends, selected.as_ref())
            });
        match result {
            Ok(active) => selection.active = active,
            Err(err) => log::warn!("selection press failed: {err}"),
        }
        selection.changed = true;
    }

    /// The pointer moved with the button held: extend the selection to it.
    ///
    /// `cell_width` and `height` describe the grid in pixels, which the gesture
    /// needs to decide which side of a cell the pointer is on.
    pub fn select_drag(&mut self, pos: PointerPos, cell_width: u16, height: f32) {
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let Some(grid_ref) = Self::grid_ref_at(terminal, &view, pos) else {
            return;
        };
        let geometry = Geometry {
            columns: u32::from(terminal.cols().unwrap_or(1).max(1)),
            cell_width: u32::from(cell_width.max(1)),
            padding_left: 0,
            screen_height: (height.max(1.0)) as u32,
        };
        let result = selection
            .drag
            .set_position(f64::from(pos.x), f64::from(pos.y))
            .and_then(|drag| drag.apply(&mut selection.gesture, terminal, grid_ref, geometry))
            .and_then(|selected| match selected {
                Some(selected) => install_selection(terminal, &mut selection.ends, Some(&selected)),
                None => Ok(false),
            });
        match result {
            Ok(true) => selection.active = true,
            Ok(false) => {}
            Err(err) => log::warn!("selection drag failed: {err}"),
        }
        selection.changed = true;
    }

    /// The button came up: finish the gesture, keeping what it selected.
    pub fn select_release(&mut self, pos: PointerPos) {
        self.selection.held = false;
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let grid_ref = Self::grid_ref_at(terminal, &view, pos);
        if let Err(err) = selection
            .release
            .apply(&mut selection.gesture, terminal, grid_ref)
        {
            log::warn!("selection release failed: {err}");
        }
    }

    /// Select everything there is to select: the scrollback and the screen.
    pub fn select_all(&mut self) {
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let result = terminal.select_all().and_then(|selected| {
            install_selection(terminal, &mut selection.ends, selected.as_ref())
        });
        match result {
            Ok(active) => selection.active = active,
            Err(err) => log::warn!("failed to select all: {err}"),
        }
        selection.changed = true;
    }

    /// Drop the selection, as typing into the terminal does.
    pub fn clear_selection(&mut self) {
        if !self.selection.active {
            return;
        }
        if let Err(err) = self.terminal.set_selection(None) {
            log::warn!("failed to clear the selection: {err}");
        }
        self.selection.active = false;
        self.selection.ends = None;
        self.selection.changed = true;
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

    /// Whether anything is selected.
    pub fn has_selection(&self) -> bool {
        self.selection.active
    }

    /// The selected text, the way Ghostty copies it: soft-wrapped lines joined
    /// back together and trailing blanks trimmed. `None` when nothing is
    /// selected.
    pub fn selected_text(&self) -> Option<String> {
        self.text_of(None)
    }

    /// The text of `selection`, or of the selection made when `None`,
    /// copied as [`Self::selected_text`] copies.
    fn text_of(&self, selection: Option<&Selection<'_>>) -> Option<String> {
        let mut options = FormatOptions::new()
            .with_emit_format(Format::Plain)
            .with_unwrap(true)
            .with_trim(true);
        if let Some(selection) = selection {
            options = options.with_selection(selection);
        }
        match self.terminal.format_selection_alloc(None, options) {
            Ok(bytes) => bytes
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .filter(|text| !text.is_empty()),
            Err(err) => {
                log::warn!("failed to read the text: {err}");
                None
            }
        }
    }

    /// The output of the last command: the one running at the prompt at
    /// the bottom, or else the one before it. `None` when that printed
    /// nothing, or the shell does not mark its prompts (OSC 133), without
    /// which nothing tells a command's output from the rest.
    ///
    /// Folded or not, all of it.
    pub fn last_output(&self) -> Option<String> {
        let selection = self.output_at(self.last_output_row()?)?;
        self.text_of(Some(&selection))
    }

    /// The output of the command at this row of the view: the output the
    /// row is in, or the one folded there; all of it either way. `None` on
    /// a row of no command's output.
    pub fn output_at_row(&self, row: u16) -> Option<String> {
        let y = self.pointed().rows.get(usize::from(row))?.pressed()?;
        let selection = self.output_at(y)?;
        self.text_of(Some(&selection))
    }

    /// The command run in the block that starts at row `block` of the screen:
    /// what was typed at its prompt, without the prompt.
    pub fn command_of(&self, block: usize) -> Option<String> {
        let commands = self.commands(self.end(self.total_rows()));
        let command = commands
            .iter()
            .find(|command| command.rows.first == block)?;
        let cols = self.terminal.cols().ok()?;
        let rows = prompt_rows(command);
        let typed = |&(x, y): &(u16, usize)| self.content(x, y) == Some(CellSemanticContent::Input);
        let first = rows
            .clone()
            .flat_map(|y| (0..cols).map(move |x| (x, y)))
            .find(typed)?;
        let last = rows
            .rev()
            .flat_map(|y| (0..cols).rev().map(move |x| (x, y)))
            .find(typed)?;
        let grid = |(x, y): (u16, usize)| {
            let y = u32::try_from(y).ok()?;
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .ok()
        };
        let selection = Selection::new(grid(first)?, grid(last)?, false);
        self.text_of(Some(&selection))
    }

    /// A row of the screen in the last command's output; see
    /// [`Self::last_output`].
    fn last_output_row(&self) -> Option<usize> {
        let total = self.terminal.scrollbar().ok()?.total as usize;
        let find = |rows: std::ops::Range<usize>| rows.rev().find(|&y| self.output_at(y).is_some());
        let last = (0..total).rev().find(|&y| self.starts_prompt(y))?;
        if let Some(running) = find(last + 1..total) {
            return Some(running);
        }
        let before = (0..last).rev().find(|&y| self.starts_prompt(y))?;
        find(before + 1..last)
    }

    /// What [`Self::toggle_fold`] would do at this row of the view.
    pub fn foldable_at(&self, row: u16) -> Option<Foldable> {
        match self.pointed().rows.get(usize::from(row))? {
            Shown::Folded(_) => Some(Foldable::Unfold),
            Shown::Row(y) => self.output_span(*y).map(|_| Foldable::Fold),
            Shown::Dropped(_) | Shown::Gap | Shown::Blank => None,
        }
    }

    /// Fold the output of the command at this row of the view, or unfold
    /// the fold shown there.
    pub fn toggle_fold(&mut self, row: u16) {
        match self.pointed().rows.get(usize::from(row)).copied() {
            Some(Shown::Folded(span)) => self.unfold(span),
            Some(Shown::Row(y)) => self.fold_output_at(y),
            Some(Shown::Dropped(_) | Shown::Gap | Shown::Blank) | None => {}
        }
    }

    /// Fold the output of the last command; see [`Self::last_output`].
    pub fn fold_last_output(&mut self) {
        if let Some(y) = self.last_output_row() {
            self.fold_output_at(y);
        }
    }

    /// Unfold every fold.
    pub fn unfold_all(&mut self) {
        self.redraw |= !self.folds.is_empty();
        self.folds.clear();
    }

    /// The rows of the output that row `y` of the screen is in, if it can
    /// be folded: it takes more than one row, and is not folded already.
    fn output_span(&self, y: usize) -> Option<Span> {
        let selection = self.output_at(y)?;
        let row = |grid| {
            self.terminal
                .point_from_grid_ref(&grid, PointSpace::Screen)
                .ok()
                .flatten()
                .map(|point| point.y as usize)
        };
        let span = Span {
            first: row(selection.start())?,
            last: row(selection.end())?,
        };
        let overlaps = self
            .folded_spans()
            .iter()
            .any(|fold| fold.first <= span.last && span.first <= fold.last);
        (span.last > span.first && !overlaps).then_some(span)
    }

    fn fold_output_at(&mut self, y: usize) {
        let Some(span) = self.output_span(y) else {
            return;
        };
        let track = |y: usize, x: u16| {
            let y = u32::try_from(y).ok()?;
            self.terminal
                .track_grid_ref(Point::Screen(PointCoordinate { x, y }))
                .ok()
        };
        let last_col = self.terminal.cols().unwrap_or(1).max(1) - 1;
        if let (Some(first), Some(last)) = (track(span.first, 0), track(span.last, last_col)) {
            self.folds.push(Fold { first, last });
            self.redraw = true;
        }
    }

    fn unfold(&mut self, span: Span) {
        self.folds
            .retain(|fold| fold_span(fold).is_none_or(|fold| fold.first != span.first));
        self.redraw = true;
    }

    /// The folds as rows of the screen.
    fn folded_spans(&self) -> Vec<Span> {
        self.folds.iter().filter_map(fold_span).collect()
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
        self.held.take_if(|held| !kept(&held.row));
        self.dropped.retain(|(row, _)| kept(row));
        self.cleared.take_if(|row| !kept(row));
        self.scrolled
            .retain(|scrolled| kept(&scrolled.output) && kept(&scrolled.top));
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

    /// The commands on the first `end` rows of the screen, by the shell's
    /// marks; none if it has made none. Output from before the first prompt is
    /// a block of its own.
    fn commands(&self, end: usize) -> Vec<Block> {
        let marks = self.marks(end);
        // A prompt drawn after clearing the screen is not more of the one
        // before it, though nothing was typed there.
        let top = self.active_top();
        let cleared = self.cleared.as_ref().and_then(tracked_row);
        let starts: Vec<usize> = (0..end)
            .filter(|&y| marks[y].prompt == RowSemanticPrompt::Prompt)
            .filter(|&y| {
                Some(y) == cleared || marks[y].starts || (y == top && self.is_cleared(end))
            })
            .collect();
        let all = Span {
            first: 0,
            last: end.saturating_sub(1),
        };
        let Some(&first) = starts.first() else {
            let of_one = self.marks_prompts && end > 0;
            return Vec::from_iter(of_one.then_some(Block {
                rows: all,
                output: Some(all),
            }));
        };
        let before = (first > 0).then(|| Span {
            first: 0,
            last: first - 1,
        });
        let before = before.map(|rows| Block {
            rows,
            output: Some(rows),
        });
        let ends = starts.iter().skip(1).copied().chain([end]);
        let commands = starts.iter().zip(ends).map(|(&first, end)| {
            let output = (first..end).find(|&y| marks[y].output);
            Block {
                rows: Span {
                    first,
                    last: end - 1,
                },
                output: output.map(|first| Span {
                    first,
                    last: end - 1,
                }),
            }
        });
        before.into_iter().chain(commands).collect()
    }

    /// The empty rows at the edges of the prompts of `commands`: those a
    /// prompt starts with, as many leave a line above themselves, and those
    /// between a command and its output. Never the row of the cursor, nor all
    /// there is of a block.
    fn empty_edges(&self, commands: &[Block], end: usize) -> Vec<Span> {
        let marks = self.marks(end);
        let cursor = self.active_top() + usize::from(self.terminal.cursor_y().unwrap_or(0));
        let is_empty = |y: usize| marks[y].empty && y != cursor;
        let mut edges = Vec::new();
        for command in commands {
            let Span { first, last } = command.rows;
            let prompt_end = command.output.map_or(last + 1, |output| output.first);
            if (first..prompt_end).all(is_empty) {
                continue;
            }
            let mut y = first;
            while y < prompt_end {
                let run = (y..prompt_end).take_while(|&y| is_empty(y)).count();
                // Where nothing was typed at a prompt, the block has the next
                // one too.
                let starts = run > 0 && marks[y].prompt == RowSemanticPrompt::Prompt;
                if starts || (run > 0 && y + run == prompt_end) {
                    edges.push(Span {
                        first: y,
                        last: y + run - 1,
                    });
                }
                y += run.max(1);
            }
        }
        edges
    }

    /// The marks of the first `end` rows of the screen, which is the primary
    /// one: those in the scrollback as they are kept, the rest read now.
    fn marks(&self, end: usize) -> Vec<RowMarks> {
        let scrollback = self.active_top().min(end);
        let cols = self.terminal.cols().unwrap_or(1);
        let read = |y| self.row_marks(y);
        let mut kept = self.marks.borrow_mut();
        let kept = kept.of_scrollback(scrollback, cols, read, |y| self.track_row(y));
        let rest = (scrollback..end).map(read);
        kept.iter().copied().chain(rest).collect()
    }

    fn row_marks(&self, y: usize) -> RowMarks {
        let prompt = self.prompt_row(y).unwrap_or(RowSemanticPrompt::None);
        let output = prompt == RowSemanticPrompt::None
            && self.content(0, y) != Some(CellSemanticContent::Input);
        RowMarks {
            prompt,
            starts: self.starts_prompt(y),
            output,
            empty: !output && !self.has_text(y),
        }
    }

    /// The first row of the emulator's own screen, below its scrollback.
    fn active_top(&self) -> usize {
        self.total_rows().saturating_sub(self.rows())
    }

    /// Whether the emulator's screen, with `end` the row past the last with
    /// anything on it, is a prompt at its top and nothing else.
    fn is_cleared(&self, end: usize) -> bool {
        let top = self.active_top();
        top > 0
            && end < self.total_rows()
            && (top..end).all(|y| {
                matches!(
                    self.prompt_row(y),
                    Some(RowSemanticPrompt::Prompt | RowSemanticPrompt::Continuation)
                )
            })
    }

    /// Note that the shell marks its prompts, if one is on the screen.
    fn notice_prompts(&mut self) {
        if !self.marks_prompts && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            self.marks_prompts = (self.active_top()..self.total_rows())
                .any(|y| self.prompt_row(y) == Some(RowSemanticPrompt::Prompt));
        }
    }

    /// Note that the screen was cleared, if it looks so.
    fn notice_clear(&mut self) {
        if self.blocks.is_none()
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            return;
        }
        if self.is_cleared(self.end(self.total_rows())) {
            self.cleared = self.track_row(self.active_top());
        }
    }

    /// The row past the last with anything on it, the cursor included.
    fn end(&self, total: usize) -> usize {
        let cursor = usize::from(self.terminal.cursor_y().unwrap_or(0));
        let bottom = (total - self.rows().min(total) + cursor + 1).min(total);
        (bottom..total)
            .rev()
            .find(|&y| self.has_text(y))
            .map_or(bottom, |y| y + 1)
    }

    fn has_text(&self, y: usize) -> bool {
        let (Ok(y), Ok(cols)) = (u32::try_from(y), self.terminal.cols()) else {
            return false;
        };
        (0..cols).any(|x| {
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .and_then(|grid| grid.cell())
                .and_then(|cell| cell.has_text())
                .unwrap_or(false)
        })
    }

    /// The screen as it is laid out now. The alternate screen, which a
    /// full-screen program draws on and which has no scrollback, is shown
    /// as it is.
    fn layout(&self) -> Layout {
        let total = self.total_rows();
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return Layout::rows(total, Vec::new(), &[]);
        }
        let dropped: Vec<Dropped> = self
            .dropped
            .iter()
            .filter_map(|(row, rows)| {
                Some(Dropped {
                    row: tracked_row(row)?,
                    rows: *rows,
                })
            })
            .collect();
        let folds = self.folded_spans();
        let mut cuts: Vec<Cut> = folds.iter().copied().map(Cut::Folded).collect();
        let Some(blocks) = self.blocks else {
            return Layout::rows(total, cuts, &dropped);
        };
        let end = self.end(total);
        let commands = self.commands(end);
        if commands.is_empty() {
            return Layout::rows(total, cuts, &dropped);
        }
        let allowed = self.allowed_rows(blocks);
        if allowed.is_some() || !self.heights.is_empty() {
            let heights: Vec<(usize, Option<usize>)> = self
                .heights
                .iter()
                .filter_map(|height| Some((tracked_row(&height.output)?, height.rows)))
                .collect();
            let scrolled: Vec<(usize, usize)> = self
                .scrolled
                .iter()
                .filter_map(|scrolled| {
                    Some((tracked_row(&scrolled.output)?, tracked_row(&scrolled.top)?))
                })
                .collect();
            for (index, command) in commands.iter().enumerate() {
                let live = self.reading_keys && index + 1 == commands.len();
                let Some(span) = command.output.filter(|span| !live && !folds.contains(span))
                else {
                    continue;
                };
                let own = heights.iter().find(|(output, _)| *output == span.first);
                let Some(rows) = own
                    .map_or(allowed, |(_, rows)| *rows)
                    .filter(|rows| span.rows() > *rows)
                else {
                    continue;
                };
                // The last rows are shown until it is scrolled: they come
                // last as it runs, and say how it went.
                let top = scrolled
                    .iter()
                    .find(|(output, _)| *output == span.first)
                    .map_or(span.last + 1 - rows, |(_, top)| *top);
                cuts.push(Cut::Window { span, top, rows });
            }
        }
        if blocks.trims_prompts {
            let edges = self.empty_edges(&commands, end);
            cuts.extend(edges.into_iter().map(Cut::Hidden));
        }
        let start = self.cleared.as_ref().and_then(tracked_row);
        let mut layout = Layout::blocks(&commands, cuts, &dropped, start);
        if let Some(held) = &self.held
            && let Some(row) = tracked_row(&held.row)
        {
            layout.hold(Place {
                row,
                offset: held.offset,
            });
        }
        layout
    }

    /// How many rows of an output are shown at most: as many as asked, but
    /// leaving room in the view for the command and the next prompt.
    fn allowed_rows(&self, blocks: Blocks) -> Option<usize> {
        let most = self.rows().saturating_sub(5).max(3);
        (blocks.output_rows > 0).then(|| usize::from(blocks.output_rows).min(most))
    }

    /// The output at row `row` of the view.
    fn output_in(&self, row: u16) -> Option<Span> {
        let y = self.pointed().rows.get(usize::from(row))?.pressed()?;
        self.commands(self.end(self.total_rows()))
            .iter()
            .filter_map(|command| command.output)
            .find(|output| output.contains(y))
    }

    /// Whether the output at this row of the view is taller than is
    /// allowed, and if so whether it is shown whole all the same.
    pub fn output_height_at(&self, row: u16) -> Option<OutputHeight> {
        let blocks = self.blocks?;
        let y = self.pointed().rows.get(usize::from(row))?.row()?;
        if self.layout().window_at(y).is_some() {
            return Some(OutputHeight::Limited);
        }
        let output = self.output_in(row)?;
        let is_taller = output.rows() > self.allowed_rows(blocks)?;
        (is_taller && self.has_own_height(output.first)).then_some(OutputHeight::Full)
    }

    /// Whether the output that starts at row `output` of the screen was given
    /// a height of its own.
    fn has_own_height(&self, output: usize) -> bool {
        self.heights
            .iter()
            .any(|height| tracked_row(&height.output) == Some(output))
    }

    /// Give the output that starts at row `output` of the screen a height of
    /// its own, or take the one it has.
    fn keep_height(&mut self, output: usize, height: Option<Option<usize>>) {
        self.heights
            .retain(|height| tracked_row(&height.output) != Some(output));
        if let Some(rows) = height
            && let Some(output) = self.track_row(output)
        {
            self.heights.push(Height { output, rows });
        }
        self.redraw = true;
    }

    /// Show all of the output at this row of the view, or only as much as
    /// is allowed again.
    pub fn toggle_output_height(&mut self, row: u16) {
        let Some(height) = self.output_height_at(row) else {
            return;
        };
        let Some(output) = self.output_in(row) else {
            return;
        };
        // What is at the top of a view scrolled back stays there.
        if let Some(y) = self.pointed().rows.iter().find_map(|shown| shown.row())
            && matches!(self.top, KeptTop::At { .. })
        {
            self.keep_top(Top::At(Place::row(y)));
        }
        match height {
            OutputHeight::Limited => self.keep_height(output.first, Some(None)),
            OutputHeight::Full => self.keep_height(output.first, None),
        }
    }

    /// Show at most `rows` rows of the output that starts at row `output` of
    /// the screen. With all it has it is shown whole from then on, also when
    /// a narrower pane wraps it into more, unless it is still being printed:
    /// what comes then scrolls in as many rows as it was given.
    pub fn set_output_height(&mut self, output: usize, rows: usize) {
        let commands = self.commands(self.end(self.total_rows()));
        let Some(index) = commands
            .iter()
            .position(|command| command.output.is_some_and(|span| span.first == output))
        else {
            return;
        };
        let Some(span) = commands[index].output else {
            return;
        };
        let rows = rows.clamp(1, span.rows());
        let is_whole = rows == span.rows() && index + 1 < commands.len();
        self.keep_height(output, Some((!is_whole).then_some(rows)));
        // With its last rows shown it follows them again.
        let last_top = span.last + 1 - rows;
        self.scrolled.retain(|scrolled| {
            tracked_row(&scrolled.output) != Some(output)
                || tracked_row(&scrolled.top).is_some_and(|top| top < last_top)
        });
    }

    /// Keep the top of the view where it is, whatever height the outputs
    /// get, or let go of it. A view that followed the output does so again.
    pub fn hold_view(&mut self, hold: bool) {
        if hold == self.held.is_some() {
            return;
        }
        if hold {
            let layout = self.layout();
            let top = layout.place(layout.view(self.rows(), self.top()).above);
            self.held = self.track_row(top.row).map(|row| HeldTop {
                row,
                offset: top.offset,
                followed: matches!(self.top, KeptTop::Bottom),
            });
            self.keep_top(Top::At(top));
        } else if let Some(held) = self.held.take() {
            let layout = self.layout();
            let first = layout.view(self.rows(), self.top()).above;
            self.keep_top(if held.followed {
                Top::Bottom
            } else {
                layout.top(self.rows(), first)
            });
        }
    }

    /// Scroll the output at this row of the view within the rows shown of
    /// it, by `lines`; negative goes back.
    pub fn scroll_output(&mut self, row: u16, lines: isize) {
        let Some(y) = self
            .pointed()
            .rows
            .get(usize::from(row))
            .and_then(|shown| shown.row())
        else {
            return;
        };
        let Some(Window {
            span, top, rows, ..
        }) = self.layout().window_at(y)
        else {
            return;
        };
        let last_top = span.last + 1 - rows;
        let to = top.saturating_add_signed(lines).clamp(span.first, last_top);
        if to == top {
            return;
        }
        self.scrolled
            .retain(|scrolled| tracked_row(&scrolled.output) != Some(span.first));
        // At its end it goes on showing the last rows as more come.
        if to < last_top
            && let (Some(output), Some(top)) = (self.track_row(span.first), self.track_row(to))
        {
            self.scrolled.push(Scrolled { output, top });
        }
        self.redraw = true;
    }

    /// Where the view is, as a place in the layout. A place whose row the
    /// emulator has let go of is at the top of what is left.
    fn top(&self) -> Top {
        match &self.top {
            KeptTop::Bottom => Top::Bottom,
            KeptTop::At { row, offset } => Top::At(tracked_row(row).map_or(
                Place { row: 0, offset: -1 },
                |row| Place {
                    row,
                    offset: *offset,
                },
            )),
        }
    }

    fn keep_top(&mut self, top: Top) {
        self.top = match top {
            Top::Bottom => KeptTop::Bottom,
            Top::At(Place { row, offset }) => match self.track_row(row) {
                Some(row) => KeptTop::At { row, offset },
                None => KeptTop::Bottom,
            },
        };
        self.redraw = true;
    }

    /// The view as it is now, which the pointer is over.
    fn pointed(&self) -> View {
        self.layout().view(self.rows(), self.top())
    }

    /// The row of the screen at the top of the emulator's viewport.
    fn viewport_row(&self) -> usize {
        self.terminal
            .grid_ref(Point::Viewport(PointCoordinate { x: 0, y: 0 }))
            .ok()
            .and_then(|grid| {
                self.terminal
                    .point_from_grid_ref(&grid, PointSpace::Screen)
                    .ok()
                    .flatten()
            })
            .map_or(0, |point| point.y as usize)
    }

    /// How many rows the screen has with its scrollback.
    fn total_rows(&self) -> usize {
        self.terminal.total_rows().unwrap_or(0)
    }

    fn rows(&self) -> usize {
        usize::from(self.terminal.rows().unwrap_or(1).max(1))
    }

    /// The whole output of the command whose output row `y` is in.
    fn output_at(&self, y: usize) -> Option<Selection<'_>> {
        let y = u32::try_from(y).ok()?;
        let grid = self
            .terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .ok()?;
        self.terminal.select_output(grid).ok().flatten()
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
                    self.limit_output(fed);
                }
            }
            self.write(rest, at);
        }
    }

    fn write(&mut self, mut bytes: &[u8], at: Instant) {
        while !bytes.is_empty() {
            // Up to a mark, for the emulator to be where it was sent.
            let (length, mark) = self.run_marks.next(bytes);
            let (read, rest) = bytes.split_at(length);
            self.terminal.vt_write(read);
            self.escapes.read(read);
            self.redraw |= self.cursor_blink.read(read);
            match mark {
                Some(RunMark::Started) => self.start_run(at),
                Some(RunMark::Ended(status)) => self.redraw |= self.runs.end(status, at),
                None => {}
            }
            bytes = rest;
        }
    }

    /// Note that the command typed at the last prompt started.
    fn start_run(&mut self, at: Instant) {
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return;
        }
        if let Some(block) = self.prompt_above().and_then(|row| self.track_row(row)) {
            self.runs.start(block, at);
        }
    }

    /// Where the prompt right above the cursor starts, as [`Self::commands`]
    /// has it. Only its own rows are looked at, as this is done in the middle of
    /// the output, for each command there.
    fn prompt_above(&self) -> Option<usize> {
        let (total, top) = (self.total_rows(), self.active_top());
        let cleared = self.cleared.as_ref().and_then(tracked_row);
        let starts = |y: usize| {
            self.prompt_row(y) == Some(RowSemanticPrompt::Prompt)
                && (Some(y) == cleared
                    || self.starts_prompt(y)
                    || (y == top && self.is_cleared(self.end(total))))
        };
        let cursor = top + usize::from(self.terminal.cursor_y().ok()?);
        // The cursor is on the row after, unless the shell left it on the
        // prompt's last.
        let last = if self.row_marks(cursor).output {
            cursor.checked_sub(1)?
        } else {
            cursor
        };
        (0..=last)
            .rev()
            .take_while(|&y| !self.row_marks(y).output)
            .find(|&y| starts(y))
    }

    /// Drop the oldest rows of the output being printed, once it has well
    /// over [`OUTPUT_ROWS`]. `fed` is how many rows may have come since the last
    /// time.
    fn limit_output(&mut self, fed: usize) {
        if !self.limits_outputs
            || self.total_rows() < OUTPUT_READ_FROM
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
            || !self.escapes.is_between()
        {
            return;
        }
        let commands = self.commands(self.end(self.total_rows()));
        let Some(Block {
            rows,
            output: Some(output),
        }) = commands.last().copied()
        else {
            return;
        };
        // An output with no prompt before it is of no command that is known,
        // or of one with nothing left before it to keep.
        if rows.first == output.first || output.rows() < OUTPUT_READ_FROM {
            return;
        }
        if let Err(err) = self
            .checked
            .read(&self.terminal, output.first, OUTPUT_READ * fed)
        {
            log::warn!("failed to read the rows of an output: {err}");
            self.checked.forget();
        }
        let over = if fed < FAST {
            OUTPUT_ROWS_OVER
        } else {
            OUTPUT_ROWS_OVER_FAST
        };
        if output.rows() < OUTPUT_ROWS + over {
            return;
        }
        // Not from within a line that wraps.
        let first = output.first;
        let keep = (output.last + 1 - OUTPUT_ROWS..output.last).find(|&y| !self.continues_line(y));
        let Some(keep) = keep else {
            return;
        };
        // Where a selection is has to move with the rows.
        let selecting = self.selection.active || self.selection.held;
        match self.drop_rows(first..keep, fed >= FAST && !selecting) {
            Ok(true) => self.redraw = true,
            // It is looked at again as more comes: what stops it can have
            // gone by then.
            Ok(false) => {}
            Err(err) => {
                log::error!("failed to drop the oldest rows of an output: {err}");
                self.limits_outputs = false;
            }
        }
    }

    /// Whether row `y` goes on with the line of the row above.
    fn continues_line(&self, y: usize) -> bool {
        let Ok(y) = u32::try_from(y) else {
            return false;
        };
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .and_then(|grid| grid.row())
            .and_then(|row| row.is_wrap_continuation())
            .unwrap_or(false)
    }

    /// Drop the first rows of an output, `rows`, and note that they were.
    /// Returns whether it did; see [`trim::drop_rows`], `fast` too.
    fn drop_rows(&mut self, rows: std::ops::Range<usize>, fast: bool) -> VtResult<bool> {
        let Self {
            terminal,
            folds,
            scrolled,
            heights,
            runs,
            held,
            dropped,
            top,
            checked,
            marks,
            selection,
            ..
        } = self;
        let start = rows.start;
        // What is kept by one of the rows goes to the first left. A fold
        // wholly in them then ends before it starts, and is let go of below.
        let to = |row: usize, is_last: bool| match row {
            row if row < start => None,
            row if row >= rows.end => Some(row - rows.len()),
            _ if is_last => Some(start - 1),
            _ => Some(start),
        };
        let top = match top {
            KeptTop::Bottom => None,
            KeptTop::At { row, .. } => Some(row),
        };
        let (firsts, lasts): (Vec<_>, Vec<_>) = folds
            .iter_mut()
            .map(|fold| (&mut fold.first, &mut fold.last))
            .unzip();
        let of_scrolled = scrolled
            .iter_mut()
            .flat_map(|of| [&mut of.output, &mut of.top]);
        let kept = firsts
            .into_iter()
            .chain(of_scrolled)
            .chain(heights.iter_mut().map(|height| &mut height.output))
            .chain(runs.cells())
            .chain(held.as_mut().map(|held| &mut held.row))
            .chain(dropped.iter_mut().map(|(row, _)| row))
            .chain(top)
            .chain(marks.get_mut().last())
            .map(|row| (row, false))
            .chain(lasts.into_iter().map(|row| (row, true)));
        let moved: Vec<(&mut TrackedGridRef, PointCoordinate)> = kept
            .filter_map(|(row, is_last)| {
                let at = row.point(PointSpace::Screen).ok().flatten()?;
                let y = u32::try_from(to(at.y as usize, is_last)?).ok()?;
                Some((row, PointCoordinate { x: at.x, y }))
            })
            .collect();
        let goes = |row: Option<usize>| row.is_some_and(|row| rows.contains(&row));
        let ends = selection.ends.iter().flatten();
        let selection_goes = { ends }.any(|end| goes(tracked_row(end)));
        let anchor = selection.gesture.anchor(terminal).ok().flatten();
        let anchor = anchor
            .and_then(|grid| {
                terminal
                    .point_from_grid_ref(&grid, PointSpace::Screen)
                    .ok()?
            })
            .map(|point| point.y as usize);
        // The gesture goes on tracking where the last click was.
        if fast || goes(anchor) {
            selection.gesture.reset(terminal);
        }
        if !trim::drop_rows(
            terminal,
            rows.start,
            rows.len(),
            self.cell_size,
            checked,
            moved,
            fast,
        )? {
            return Ok(false);
        }
        self.marks.get_mut().drop_rows(rows.clone());
        if selection_goes {
            self.clear_selection();
        }
        self.drop_lost();
        let before = self
            .dropped
            .iter_mut()
            .find(|(row, _)| tracked_row(row) == Some(rows.start));
        match before {
            Some((_, count)) => *count += rows.len(),
            None => {
                if let Some(row) = self.track_row(rows.start) {
                    self.dropped.push((row, rows.len()));
                }
            }
        }
        Ok(true)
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

    /// Scroll the view by `lines`, negative moving back into history. Rows
    /// not shown are not counted.
    pub fn scroll(&mut self, lines: isize) {
        let top = self.layout().scrolled(self.rows(), self.top(), lines);
        self.keep_top(top);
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

    /// Scroll so that a prompt is at the top of the view: the `count`th one
    /// above the top row when negative, below it when positive. Going
    /// forward past the last prompt scrolls back to the bottom; going back
    /// past the first stays at the first.
    ///
    /// A prompt is a row where the shell marked one starting (OSC 133),
    /// which termfiles' shell integration does. Without the marks there are
    /// none, and going back does nothing.
    pub fn scroll_to_prompt(&mut self, count: isize) {
        let rows = self.rows_to_prompt(count);
        self.scroll(rows);
    }

    /// How many rows of the view [`Self::scroll_to_prompt`] scrolls, with
    /// the sign [`Self::scroll`] takes: a folded output counts as one.
    pub fn rows_to_prompt(&self, count: isize) -> isize {
        let layout = self.layout();
        let rows = self.rows();
        let total = self.total_rows();
        let from = layout.view(rows, self.top()).above;
        let prompts: Vec<usize> = (0..total)
            .filter(|&y| self.starts_prompt(y))
            .map(|y| layout.line_of(y))
            .collect();
        let to = if count < 0 {
            let above = prompts.partition_point(|&line| line < from);
            match above.checked_sub(count.unsigned_abs()) {
                Some(index) => prompts[index],
                None => prompts.first().map_or(from, |&first| first.min(from)),
            }
        } else {
            let below = prompts.partition_point(|&line| line <= from);
            match (below + count.unsigned_abs()).checked_sub(1) {
                Some(index) => prompts.get(index).copied().unwrap_or(usize::MAX),
                None => from,
            }
        };
        // Too near the end for a whole view below it, the view is at the
        // bottom, and follows the output from there.
        let last = layout.view(rows, Top::Bottom).above;
        to.min(last) as isize - from as isize
    }

    /// Whether row `y`, counted from the top of the scrollback, is where a
    /// prompt starts: marked as one, and not going on with the prompt
    /// above. A prompt of several rows can have more than one row marked:
    /// nushell marks its right prompt (`OSC 133;P;k=r`), drawn on the row
    /// typed at, as a prompt of its own. A marked row goes on with the
    /// prompt above when the row above is one of that prompt's rows and
    /// nothing was typed on it; once something was, a command ran there,
    /// and this is the next prompt.
    ///
    /// Each row is looked up from the top, which is slow for a whole screen
    /// but fine for a search on a key.
    fn starts_prompt(&self, y: usize) -> bool {
        if self.prompt_row(y) != Some(RowSemanticPrompt::Prompt) {
            return false;
        }
        let Some(above) = y.checked_sub(1) else {
            return true;
        };
        self.prompt_row(above) == Some(RowSemanticPrompt::None) || self.typed_on(above)
    }

    /// Whether anything was typed on row `y`, as the shell marks it.
    fn typed_on(&self, y: usize) -> bool {
        let (Ok(y), Ok(cols)) = (u32::try_from(y), self.terminal.cols()) else {
            return false;
        };
        (0..cols).any(|x| self.content(x, y as usize) == Some(CellSemanticContent::Input))
    }

    /// What the shell marks a cell of the screen as.
    fn content(&self, x: u16, y: usize) -> Option<CellSemanticContent> {
        let y = u32::try_from(y).ok()?;
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate { x, y }))
            .and_then(|grid| grid.cell())
            .and_then(|cell| cell.semantic_content())
            .ok()
    }

    /// How row `y` is marked: as where a prompt starts, as a further row of
    /// one, or as neither.
    fn prompt_row(&self, y: usize) -> Option<RowSemanticPrompt> {
        let y = u32::try_from(y).ok()?;
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .and_then(|grid| grid.row())
            .and_then(|row| row.semantic_prompt())
            .ok()
    }

    /// Jump back to the live end of the buffer.
    pub fn scroll_to_bottom(&mut self) {
        if matches!(self.top, KeptTop::At { .. }) {
            self.top = KeptTop::Bottom;
            self.redraw = true;
        }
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

    /// Refresh `screen` from the emulator, if anything changed.
    ///
    /// Cheap when the terminal is clean: libghostty's dirty tracking turns this
    /// into a no-op, leaving `screen` exactly as it was, so an idle terminal
    /// costs nothing to keep drawing.
    ///
    /// The fields are destructured rather than reached through `self` because the
    /// snapshot borrows the render state for as long as it is read, and the
    /// borrow checker needs to see that `terminal`, `render_state`, and the
    /// scratch buffer are disjoint.
    pub fn update_screen(&mut self, screen: &mut Screen) {
        self.notice_prompts();
        self.drop_lost();
        self.notice_clear();
        let changed =
            std::mem::take(&mut self.selection.changed) | std::mem::take(&mut self.redraw);
        {
            let Self {
                terminal,
                render_state,
                text_buf,
                ..
            } = self;
            let snapshot = match render_state.update(terminal) {
                Ok(snapshot) => snapshot,
                Err(err) => {
                    log::warn!("render state update failed: {err}");
                    return;
                }
            };

            // `Full` on a failed dirty query is the safe direction: redraw rather
            // than leave a stale screen on display.
            if !changed && snapshot.dirty().unwrap_or(Dirty::Full) == Dirty::Clean {
                return;
            }

            if let Err(err) = rebuild(&snapshot, terminal, text_buf, screen) {
                log::warn!("failed to rebuild terminal screen: {err}");
            }
        }
        let layout = self.layout();
        let view = layout.view(usize::from(screen.rows), self.top());
        if !view.is_viewport(self.viewport_row()) {
            self.draw_view(&view, screen);
        }
        screen.scroll_above = view.above;
        screen.scroll_below = view.below;
        screen.folded = view
            .rows
            .iter()
            .enumerate()
            .filter(|(_, shown)| matches!(shown, Shown::Folded(_)))
            .map(|(row, _)| row as u16)
            .collect();
        screen.shows = view
            .rows
            .iter()
            .map(|shown| match shown {
                Shown::Row(y) => Some((*y, *y)),
                Shown::Folded(span) => Some((span.first, span.last)),
                Shown::Dropped(_) | Shown::Gap | Shown::Blank => None,
            })
            .collect();
        let palette = self.terminal.color_palette().ok();
        let palette = palette.as_ref().map(|palette| &palette.0);
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        let below = view.next.iter().map_while(|shown| match shown {
            Shown::Row(y) => Some(read_row(&self.terminal, palette, screen, *y)),
            Shown::Folded(span) => Some(folded_line(*span, cols, foreground, background)),
            Shown::Dropped(rows) => Some(dropped_line(*rows, cols, foreground, background)),
            Shown::Gap => Some(vec![Cell::default(); cols]),
            Shown::Blank => None,
        });
        screen.below = below.collect();
        self.place_blocks(&layout, &view, palette, screen);
        if let Some(cursor) = &mut screen.cursor {
            cursor.blinking = self.cursor_blink.is_on(self.blinks_by_default);
        }
    }

    /// Say in `screen` where the blocks and the windows in view are, and
    /// which command is kept at its top.
    fn place_blocks(
        &self,
        layout: &Layout,
        view: &View,
        palette: Option<&[RgbColor; 256]>,
        screen: &mut Screen,
    ) {
        let (first, end) = (view.above, view.above + view.rows.len() + view.next.len());
        let in_view = |line: usize| line as i32 - first as i32;
        screen.frames = layout
            .frames
            .iter()
            // One just above the view still has its bottom edge in it.
            .filter(|frame| frame.end >= first && frame.first <= end)
            .map(|frame| {
                let is_last = Some(frame) == layout.frames.last();
                // A shell run by a command marks prompts of its own after it.
                let running = { self.runs.running(frame.block.rows.first) }.filter(|_| is_last);
                Frame {
                    top: in_view(frame.first),
                    bottom: in_view(frame.end),
                    output: frame
                        .block
                        .output
                        .filter(|output| layout.fold_at(output.first).is_none())
                        .filter(|_| !self.reading_keys || Some(frame) != layout.frames.last())
                        .map(|output| FrameOutput {
                            first: output.first,
                            rows: output.rows(),
                            shown: layout
                                .window_at(output.first)
                                .map_or(output.rows(), |window| window.rows),
                        }),
                    block: frame.block.rows.first,
                    // One still being typed has not been run.
                    command: (frame.block.output.is_some() || !is_last || running.is_some())
                        && prompt_rows(&frame.block).any(|y| self.typed_on(y)),
                    uses: self.output_uses(layout, view, frame),
                    running,
                    run: self.runs.of(frame.block.rows.first),
                }
            })
            .collect();
        let windows = layout
            .windows
            .iter()
            .filter(|window| window.first + window.rows > first && window.first < end)
            .map(|window| {
                let (above, below) = window.hidden();
                OutputWindow {
                    output: window.span.first,
                    top: in_view(window.first),
                    rows: window.rows as u16,
                    above,
                    below,
                    next: if below > 0 {
                        read_row(&self.terminal, palette, screen, window.top + window.rows)
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect();
        screen.windows = windows;
        // Also as the last of the block goes, which pushes it off the top.
        screen.pinned = layout
            .frames
            .iter()
            .find(|frame| frame.first < first && frame.end >= first)
            .and_then(|frame| {
                let Span { first: start, last } = frame.block.rows;
                let end = frame.block.output.map_or(last + 1, |output| output.first);
                // The row the command is typed on, under what else the
                // prompt says.
                let command = (start..end)
                    .find(|&y| self.typed_on(y))
                    .filter(|&y| layout.line_of(y) < first)?;
                Some(read_row(&self.terminal, palette, screen, command))
            });
    }

    /// What can be done with the output of the block laid out as `frame`, if
    /// some of it is in view.
    fn output_uses(
        &self,
        layout: &Layout,
        view: &View,
        frame: &crate::layout::Frame,
    ) -> Option<OutputUses> {
        let output = frame.block.output?;
        let lines = view.above.max(frame.first)..(view.above + view.rows.len()).min(frame.end);
        let row = { lines }
            .map(|line| line - view.above)
            .find(|&row| view.rows[row].pressed().is_some_and(|y| output.contains(y)))?;
        // The empty row under the output of a command still running is none of
        // what it printed.
        let rows = output.rows() - usize::from(!self.has_text(output.last));
        let fold = if layout.fold_at(output.first).is_some() {
            Some(Foldable::Unfold)
        } else {
            (rows > 1).then_some(Foldable::Fold)
        };
        let allowed = self.blocks.and_then(|blocks| self.allowed_rows(blocks));
        let height = if fold == Some(Foldable::Unfold) {
            None
        } else if layout.window_at(output.first).is_some() {
            Some(OutputHeight::Limited)
        } else {
            let is_taller = allowed.is_some_and(|allowed| output.rows() > allowed);
            (is_taller && self.has_own_height(output.first)).then_some(OutputHeight::Full)
        };
        Some(OutputUses {
            row: row as u16,
            fold,
            height,
        })
    }

    /// Fill `screen` with `view` where it is not the viewport, which
    /// `screen` was filled with: the rows it shows are read a run at a
    /// time, scrolling the viewport to each and back to the bottom after.
    /// Each scroll takes a new snapshot, some microseconds.
    fn draw_view(&mut self, view: &View, screen: &mut Screen) {
        let viewport_top = self.viewport_row();
        // The cursor was placed as the viewport has it.
        let place = |row: usize| view.index_of(viewport_top + row).map(|index| index as u16);
        screen.cursor_cell = screen
            .cursor_cell
            .and_then(|(col, row)| Some((col, place(usize::from(row))?)));
        screen.cursor = screen.cursor.and_then(|mut cursor| {
            cursor.row = place(usize::from(cursor.row))?;
            Some(cursor)
        });
        screen.images.clear();
        screen.placements.clear();
        screen.selection.clear();
        for (first, count, at) in view.runs() {
            // Near the end the viewport stops short of `first`.
            self.terminal.scroll_viewport(ScrollViewport::Row(first));
            let shown_top = self.viewport_row().min(first);
            let Self {
                terminal,
                render_state,
                text_buf,
                ..
            } = self;
            let copied = render_state.update(terminal).and_then(|snapshot| {
                copy_rows(&snapshot, text_buf, screen, first - shown_top, count, at)?;
                collect_images(terminal, screen, Some((first - shown_top, count, at)))
            });
            if let Err(err) = copied {
                log::warn!("failed to read rows {first}.. of the view: {err}");
            }
        }
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        for (index, shown) in view.rows.iter().enumerate() {
            let line = match shown {
                Shown::Row(_) => continue,
                Shown::Folded(span) => folded_line(*span, cols, foreground, background),
                Shown::Dropped(rows) => dropped_line(*rows, cols, foreground, background),
                Shown::Gap | Shown::Blank => vec![Cell::default(); cols],
            };
            let start = index * cols;
            screen.cells[start..start + cols].clone_from_slice(&line);
        }
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
        // Taken in now, so the next update finds the viewport as it was.
        if let Err(err) = self.render_state.update(&self.terminal) {
            log::warn!("render state update failed: {err}");
        }
    }
}

/// A fold's line: how many rows it holds, dimmed.
fn folded_line(span: Span, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let text = format!("▸ {} lines folded", grouped(span.rows()));
    dimmed_line(&text, cols, foreground, background)
}

/// The line before an output some of whose rows were dropped.
fn dropped_line(rows: usize, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let text = format!("… {} lines dropped", grouped(rows));
    dimmed_line(&text, cols, foreground, background)
}

/// A number with a comma between each three digits.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A line termfiles puts among the rows itself.
fn dimmed_line(text: &str, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let dim = foreground.blend(background, 0.4);
    let mut line: Vec<Cell> = text
        .chars()
        .map(|char| Cell {
            text: char.to_string(),
            fg: Some(dim),
            width: 1,
            ..Cell::default()
        })
        .collect();
    line.resize(cols, Cell::default());
    line
}

/// The rows of a block's prompt and of what was typed there.
fn prompt_rows(block: &Block) -> std::ops::Range<usize> {
    let Span { first, last } = block.rows;
    first..block.output.map_or(last + 1, |output| output.first)
}

/// The row of the screen a tracked cell is on now; `None` once the emulator
/// has let go of it.
pub(crate) fn tracked_row(cell: &TrackedGridRef) -> Option<usize> {
    let point = cell.point(PointSpace::Screen).ok().flatten()?;
    Some(point.y as usize)
}

/// The rows a fold covers now.
fn fold_span(fold: &Fold) -> Option<Span> {
    Some(Span {
        first: tracked_row(&fold.first)?,
        last: tracked_row(&fold.last)?,
    })
}

/// Copy the snapshot's visible grid into `screen`.
///
/// A free function rather than a method so the snapshot's borrow of the render
/// state does not collide with a second borrow of `Vt`.
fn rebuild(
    snapshot: &Snapshot<'_, '_>,
    terminal: &Terminal<'_, '_>,
    text_buf: &mut String,
    screen: &mut Screen,
) -> VtResult<()> {
    let colors = snapshot.colors().ok();
    let (fg_default, bg_default, cursor_default) = match &colors {
        Some(colors) => (
            rgb8(colors.foreground),
            rgb8(colors.background),
            colors
                .cursor
                .map(rgb8)
                .unwrap_or_else(|| rgb8(colors.foreground)),
        ),
        None => (DEFAULT_FG, DEFAULT_BG, DEFAULT_CURSOR),
    };
    screen.background = bg_default;
    screen.foreground = fg_default;
    screen.cursor_color = cursor_default;

    let cols = snapshot.cols().unwrap_or(screen.cols).max(1);
    let rows = snapshot.rows().unwrap_or(screen.rows).max(1);
    if cols != screen.cols || rows != screen.rows {
        screen.cols = cols;
        screen.rows = rows;
        screen
            .cells
            .resize(cols as usize * rows as usize, Cell::default());
    }

    screen.selection.clear();
    copy_rows(snapshot, text_buf, screen, 0, usize::from(rows), 0)?;

    screen.cursor_cell = snapshot
        .cursor_viewport()
        .ok()
        .flatten()
        .map(|cursor| (cursor.x, cursor.y));
    screen.cursor = screen
        .cursor_cell
        .filter(|_| snapshot.cursor_visible().unwrap_or(false))
        .map(|(col, row)| Cursor {
            col,
            row,
            shape: cursor_shape(snapshot),
            // Not for the snapshot to say; see `Vt::update_screen`.
            blinking: false,
        });

    screen.images.clear();
    screen.placements.clear();
    if let Err(err) = collect_images(terminal, screen, None) {
        // A malformed image should not blank the text that shares the frame.
        log::warn!("failed to read kitty graphics: {err}");
        screen.images.clear();
        screen.placements.clear();
    }

    Ok(())
}

/// Copy `count` rows of the snapshot's grid, from its row `from`, into
/// `screen` from its row `at`, with what is selected in them.
fn copy_rows(
    snapshot: &Snapshot<'_, '_>,
    text_buf: &mut String,
    screen: &mut Screen,
    from: usize,
    count: usize,
    at: usize,
) -> VtResult<()> {
    let colors = snapshot.colors().ok();
    let palette = colors.as_ref().map(|colors| &colors.palette);
    let (fg_default, bg_default) = (screen.foreground, screen.background);
    let cols = screen.cols;
    let rows = usize::from(screen.rows);

    // Allocated per snapshot rather than kept on `Vt`: they are only needed while
    // a frame is being rebuilt, and holding them on the struct would keep a
    // second mutable borrow of the render state alive across the snapshot's.
    let mut rows_iter = RowIterator::new()?;
    let mut cells_iter = CellIterator::new()?;
    let mut row_iter = rows_iter.update(snapshot)?;

    let mut read = 0usize;
    'rows: while let Some(row) = row_iter.next() {
        let index = read;
        read += 1;
        if index < from {
            continue;
        }
        if index >= from + count {
            break;
        }
        let row_index = at + index - from;
        if row_index >= rows {
            break;
        }
        let row_start = row_index * cols as usize;
        let selected = row.selection().ok().flatten();
        let mut cell_iter = cells_iter.update(row)?;
        let mut col_index = 0usize;
        while let Some(cell) = cell_iter.next() {
            if col_index >= cols as usize {
                break 'rows;
            }
            let slot = &mut screen.cells[row_start + col_index];
            if let Err(err) = fill_cell(cell, slot, text_buf, palette, fg_default, bg_default) {
                // A single unreadable cell should not blank the whole frame.
                log::warn!("read cell ({row_index},{col_index}) failed: {err}");
                *slot = Cell::default();
            }
            col_index += 1;
        }
        if let Some(range) = selected {
            let row = row_index as u16;
            let is_wide = |col| screen.cell(row, col).is_some_and(|cell| cell.width == 2);
            // Either half of a wide character is all of it.
            let before = range.start_x.checked_sub(1).filter(|&col| is_wide(col));
            let last = range.end_x + u16::from(is_wide(range.end_x));
            screen.selection.push(SelectedSpan {
                row,
                start: before.unwrap_or(range.start_x),
                end: (last + 1).min(cols),
            });
        }
    }
    Ok(())
}

/// The shape the cursor has now. DECSCUSR can ask for no others, so one
/// libghostty adds is drawn as the block terminals start with.
fn cursor_shape(snapshot: &Snapshot<'_, '_>) -> CursorShape {
    match snapshot.cursor_visual_style() {
        Ok(CursorVisualStyle::Bar) => CursorShape::Bar,
        Ok(CursorVisualStyle::Underline) => CursorShape::Underline,
        _ => CursorShape::Block,
    }
}

/// Copy the Kitty graphics images and their placements out of the terminal.
///
/// Everything is snapped into plain data here: the handles borrow the terminal,
/// and the painter must not inherit that borrow (it runs in a different phase,
/// after the emulator may have been fed again).
///
/// Both the image data and the placement geometry are copied every dirty frame.
/// That looks wasteful — an image can be a megabyte — but images are re-read
/// only when libghostty says the screen is dirty, and a placement moves on every
/// scroll, so there is no cheap per-image staleness signal to key off without
/// caching that would itself have to be invalidated. The upload on the painter's
/// side is cached by image id instead, which is where the real per-frame cost
/// would be.
///
/// `run` is the rows of the viewport to take them from, for a view put together
/// from several: the first, how many, and the row of `screen` they go to. With
/// `None` the viewport is the view.
fn collect_images(
    terminal: &Terminal<'_, '_>,
    screen: &mut Screen,
    run: Option<(usize, usize, usize)>,
) -> VtResult<()> {
    let Ok(graphics) = terminal.kitty_graphics() else {
        // No storage on the active screen: nothing was ever transmitted.
        return Ok(());
    };
    // The rows of the viewport in question, how far they are moved, and
    // where they are cut off.
    let (first, end, moved, clip) = match run {
        Some((from, count, at)) => (
            from as i32,
            (from + count) as i32,
            at as i32 - from as i32,
            Some((at as u16, (at + count) as u16)),
        ),
        None => (0, i32::from(screen.rows), 0, None),
    };

    let mut iter = PlacementIterator::new()?;
    let mut placements = iter.update(&graphics)?;
    while let Some(placement) = placements.next() {
        let image_id = placement.image_id()?;
        let Some(image) = graphics.image(image_id) else {
            continue;
        };

        // Fully off-screen placements have no position; the rows that remain
        // visible are handled below by clipping against the viewport.
        let Ok(Some(pos)) = placement.viewport_pos(&image, terminal) else {
            continue;
        };
        let Ok(size) = placement.grid_size(&image, terminal) else {
            continue;
        };
        let z = placement.z()?;

        // The image is collected whether or not the placement is visible: an
        // image that has scrolled off is still in the storage, and the painter
        // keys its texture cache on this list. Filtering it out here would drop
        // and re-upload the texture as it scrolls back in.
        if !screen.images.iter().any(|existing| existing.id == image_id) {
            screen.images.push(Image {
                id: image_id,
                data: image.data()?.to_vec(),
                width: image.width()?,
                height: image.height()?,
                format: pixel_format(image.format()?),
                generation: image.generation()?,
            });
        }

        // The protocol allows a placement to extend past the viewport. Keep its
        // full grid size and true origin: the painter draws it at that size and
        // masks the overflow, so the visible cells stay aligned with the text.
        // A placement that is fully off-screen is the one case not worth a draw.
        if pos.col + size.cols as i32 <= 0
            || pos.row + size.rows as i32 <= first
            || pos.col >= i32::from(screen.cols)
            || pos.row >= end
        {
            continue;
        }

        screen.placements.push(Placement {
            image: image_id,
            col: pos.col,
            row: pos.row + moved,
            cols: size.cols,
            rows: size.rows,
            z,
            clip,
        });
    }

    // Deterministic draw order: the painter relies on this being sorted by z.
    screen.placements.sort_by_key(|placement| placement.z);
    Ok(())
}

/// Map libghostty's image format onto the crate's.
///
/// `Png` appears when the terminal kept the encoded payload instead of decoding
/// it — only when no decoder is installed, which [`Vt::new`] prevents — so it is
/// treated as RGBA, the format `render_image` would have produced. The wildcard
/// is required because the upstream enum is `#[non_exhaustive]`; an unknown
/// format is handled as RGBA, and `render_image` normalizes whatever arrives.
fn pixel_format(format: ImageFormat) -> PixelFormat {
    match format {
        ImageFormat::Rgb => PixelFormat::Rgb,
        ImageFormat::GrayAlpha => PixelFormat::GrayAlpha,
        ImageFormat::Gray => PixelFormat::Gray,
        _ => PixelFormat::Rgba,
    }
}

fn fill_cell(
    cell: &CellIteration<'_, '_>,
    slot: &mut Cell,
    text_buf: &mut String,
    palette: Option<&[RgbColor; 256]>,
    fg_default: Rgb8,
    bg_default: Rgb8,
) -> VtResult<()> {
    // The render-state cell exposes style and resolved colors, but not the
    // wide/spacer flag; that only lives on the raw cell.
    let wide = cell.raw_cell()?.wide()?;

    text_buf.clear();
    cell.graphemes_utf8(text_buf)?;

    let style = cell.style().unwrap_or_default();
    // libghostty resolves the effective color itself; the style's own color is
    // the fallback for cells where it hands back nothing.
    let fg = cell
        .fg_color()?
        .map(rgb8)
        .or_else(|| resolve(style.fg_color, palette))
        .or(Some(fg_default));
    let bg = cell
        .bg_color()?
        .map(rgb8)
        .or_else(|| resolve(style.bg_color, palette))
        // Keeping the terminal's own background as `None` lets the painter use
        // one backdrop rect instead of a quad per cell.
        .filter(|bg| *bg != bg_default);

    slot.text.clear();
    slot.text.push_str(text_buf);
    slot.fg = fg;
    slot.bg = bg;
    slot.width = width_of(wide);
    slot.attrs = attrs_of(&style);
    Ok(())
}

/// Row `y` of the screen, one of those just below the view, which are
/// drawn partly.
///
/// The render state only covers the visible rows, so this row is read cell
/// by cell through grid references. libghostty warns that this is too slow
/// for a whole screen, but two rows per rebuild are fine.
fn read_row(
    terminal: &Terminal<'_, '_>,
    palette: Option<&[RgbColor; 256]>,
    screen: &Screen,
    y: usize,
) -> Vec<Cell> {
    let mut row = Vec::with_capacity(usize::from(screen.cols));
    let Ok(y) = u32::try_from(y) else {
        return row;
    };
    let (fg_default, bg_default) = (screen.foreground, screen.background);
    let mut chars = ['\0'; 16];
    for x in 0..screen.cols {
        let mut slot = Cell::default();
        let grid = terminal.grid_ref(Point::Screen(PointCoordinate { x, y }));
        let filled = grid.and_then(|grid| {
            let wide = grid.cell()?.wide()?;
            let style = grid.style().unwrap_or_default();
            // A cluster longer than the buffer keeps its first codepoints.
            let len = grid.graphemes(&mut chars).unwrap_or(chars.len());
            slot.text = chars[..len].iter().collect();
            slot.fg = resolve(style.fg_color, palette).or(Some(fg_default));
            slot.bg = resolve(style.bg_color, palette).filter(|bg| *bg != bg_default);
            slot.width = width_of(wide);
            slot.attrs = attrs_of(&style);
            Ok(())
        });
        if let Err(err) = filled {
            log::warn!("read cell ({y},{x}) below the view failed: {err}");
            slot = Cell::default();
        }
        row.push(slot);
    }
    row
}

/// The columns a cell takes: a wide character's spacer takes none.
fn width_of(wide: CellWide) -> u8 {
    match wide {
        CellWide::Wide => 2,
        CellWide::SpacerTail | CellWide::SpacerHead => 0,
        CellWide::Narrow => 1,
    }
}

fn attrs_of(style: &libghostty_vt::style::Style) -> Attrs {
    Attrs {
        bold: style.bold,
        italic: style.italic,
        faint: style.faint,
        blink: style.blink,
        inverse: style.inverse,
        invisible: style.invisible,
        strikethrough: style.strikethrough,
        underline: style.underline != Underline::None,
    }
}

/// Resolve an emulator style color to concrete RGB.
fn resolve(color: StyleColor, palette: Option<&[RgbColor; 256]>) -> Option<Rgb8> {
    match color {
        StyleColor::None => None,
        StyleColor::Rgb(rgb) => Some(rgb8(rgb)),
        StyleColor::Palette(index) => palette
            .and_then(|palette| palette.get(index.0 as usize).copied())
            .map(rgb8),
    }
}

fn rgb8(color: RgbColor) -> Rgb8 {
    Rgb8::new(color.r, color.g, color.b)
}

fn rgb_color(color: Rgb8) -> RgbColor {
    RgbColor {
        r: color.r,
        g: color.g,
        b: color.b,
    }
}
