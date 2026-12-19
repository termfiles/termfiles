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
use std::time::{Duration, Instant};

use termfiles_terminal_protocol::{
    Attrs, Cell, Cursor, CursorShape, Foldable, Hyperlink, Image, MouseInput, PixelFormat,
    Placement, PointerPos, Rgb8, Screen, SelectedSpan, Size,
};

use crate::cursor_blink::CursorBlink;
use crate::fold::{Folds, Shown, Span, Top, View};
use crate::mouse::MouseReporter;
use crate::png::PngDecoder;

/// How much scrollback the emulator keeps.
const SCROLLBACK_ROWS: usize = 10_000;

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
    /// The view last drawn: which row of the screen each of its rows shows.
    /// What the pointer is over is found through it.
    view: View,
    /// The row of the screen at the top of the emulator's viewport when the
    /// view was last drawn.
    viewport_top: usize,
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
}

impl Vt {
    /// Create a terminal with no attached process.
    pub fn new(cols: u16, rows: u16) -> anyhow::Result<Self> {
        let cols = cols.max(1);
        let rows = rows.max(1);

        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: SCROLLBACK_ROWS,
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
            },
            mouse: MouseReporter::new()?,
            terminal,
            render_state: RenderState::new()?,
            cursor_blink: CursorBlink::default(),
            blinks_by_default: false,
            text_buf: String::new(),
            redraw: false,
            view: View::unfolded(0, usize::from(rows), usize::from(rows)),
            viewport_top: 0,
            folds: Vec::new(),
        })
    }

    /// The grid reference for a cell of the view, clamped onto the grid. A
    /// folded line stands for its first row, and a blank row past the end
    /// for the last row shown.
    fn grid_ref_at<'t>(
        terminal: &'t Terminal<'static, 'static>,
        view: &View,
        pos: PointerPos,
    ) -> Option<GridRef<'t>> {
        let cols = terminal.cols().unwrap_or(1).max(1);
        let row = |shown: &Shown| match shown {
            Shown::Row(y) => Some(*y),
            Shown::Folded(span) => Some(span.first),
            Shown::Blank => None,
        };
        let shown = view.rows.get(usize::from(pos.row));
        let y = shown
            .and_then(row)
            .or_else(|| view.rows.iter().rev().find_map(row))?;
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
                terminal.set_selection(selected.as_ref())?;
                Ok(selected.is_some())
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
                Some(selected) => terminal.set_selection(Some(&selected)).map(|_| true),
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
            terminal.set_selection(selected.as_ref())?;
            Ok(selected.is_some())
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
        let Self {
            mouse,
            terminal,
            view,
            viewport_top,
            folds,
            ..
        } = self;
        if !folds.is_empty() && !view.is_viewport(*viewport_top) {
            let rows = usize::from(size.rows);
            let Some(row) = view
                .rows
                .get(usize::from(input.pos.row))
                .and_then(|shown| shown.row())
                .and_then(|y| y.checked_sub(*viewport_top))
                .filter(|&row| row < rows)
            else {
                return Vec::new();
            };
            let moved = row as f32 - f32::from(input.pos.row);
            input.pos.y += moved * f32::from(size.cell_height);
            input.pos.row = row as u16;
        }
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
        let y = match self.pointed().rows.get(usize::from(row))? {
            Shown::Row(y) => *y,
            Shown::Folded(span) => span.first,
            Shown::Blank => return None,
        };
        let selection = self.output_at(y)?;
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
            Shown::Blank => None,
        }
    }

    /// Fold the output of the command at this row of the view, or unfold
    /// the fold shown there.
    pub fn toggle_fold(&mut self, row: u16) {
        match self.pointed().rows.get(usize::from(row)).copied() {
            Some(Shown::Folded(span)) => self.unfold(span),
            Some(Shown::Row(y)) => self.fold_output_at(y),
            Some(Shown::Blank) | None => {}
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
        let folds = self.spans();
        let overlaps =
            (span.first..=span.last).any(|y| folds.starting_at(y).is_some() || !folds.shows(y));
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
            .retain(|fold| fold_rows(fold).is_none_or(|(first, _)| first != span.first));
        self.redraw = true;
    }

    /// The folds as rows of the screen. Those whose rows the emulator has
    /// let go of are dropped. On the alternate screen, which a full-screen
    /// program draws on and which has no scrollback, nothing is folded.
    fn spans(&self) -> Folds {
        if self.folds.is_empty()
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            return Folds::default();
        }
        let spans = self
            .folds
            .iter()
            .filter_map(fold_rows)
            .map(|(first, last)| Span { first, last })
            .collect();
        Folds::new(spans)
    }

    /// Drop the folds the emulator has let go of the rows of, as it trims
    /// the scrollback or clears it.
    fn drop_lost_folds(&mut self) {
        let before = self.folds.len();
        self.folds
            .retain(|fold| fold_rows(fold).is_some_and(|(first, last)| last > first));
        self.redraw |= self.folds.len() != before;
    }

    /// The view the pointer is over: the one last drawn while anything is
    /// folded, and otherwise the viewport as it is now, which is cheaper to
    /// find than the whole view and right even before anything is drawn.
    fn pointed(&self) -> View {
        if !self.folds.is_empty() {
            return self.view.clone();
        }
        let top = self.viewport_row();
        let rows = self.rows();
        View::unfolded(top, rows, top + rows)
    }

    /// The row of the screen at the top of the emulator's viewport; cheap,
    /// unlike [`Self::viewport`].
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

    /// Where the emulator's viewport is, the row of the screen at its top,
    /// and how many rows the screen has with its scrollback.
    fn viewport(&self) -> Option<(Top, usize, usize)> {
        let bar = self.terminal.scrollbar().ok()?;
        let top = if bar.offset.saturating_add(bar.len) >= bar.total {
            Top::Bottom
        } else {
            Top::Row(bar.offset as usize)
        };
        Some((top, bar.offset as usize, bar.total as usize))
    }

    fn rows(&self) -> usize {
        usize::from(self.terminal.rows().unwrap_or(1).max(1))
    }

    /// Put the emulator's viewport at `top`.
    fn go(&mut self, top: Top) {
        self.terminal.scroll_viewport(match top {
            Top::Bottom => ScrollViewport::Bottom,
            Top::Row(y) => ScrollViewport::Row(y),
        });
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
        self.terminal.vt_write(bytes);
        self.redraw |= self.cursor_blink.read(bytes);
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
    }

    /// Number of scrollback rows above the viewport.
    pub fn scrollback_rows(&self) -> usize {
        self.terminal.scrollback_rows().unwrap_or(0)
    }

    /// Scroll the view by `lines`, negative moving back into history. Rows
    /// hidden in folds are not counted.
    pub fn scroll(&mut self, lines: isize) {
        let folds = self.spans();
        if folds.is_empty() {
            self.terminal.scroll_viewport(ScrollViewport::Delta(lines));
            return;
        }
        if let Some((top, _, total)) = self.viewport() {
            let top = folds.scrolled(total, self.rows(), top, lines);
            self.go(top);
        }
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
        if let Some((_, to, _)) = self.prompt_jump(count) {
            self.go(to);
        }
    }

    /// How many rows of the view [`Self::scroll_to_prompt`] would scroll,
    /// with the sign [`Self::scroll`] takes: a folded output counts as one.
    pub fn rows_to_prompt(&self, count: isize) -> isize {
        let Some((from, to, total)) = self.prompt_jump(count) else {
            return 0;
        };
        let folds = self.spans();
        let rows = self.rows();
        let above = |top| folds.view(total, rows, top).above as isize;
        above(to) - above(from)
    }

    /// Where the view is, where scrolling to a prompt would put it, and how
    /// many rows the screen has with its scrollback.
    fn prompt_jump(&self, count: isize) -> Option<(Top, Top, usize)> {
        let (from, viewport_top, total) = self.viewport()?;
        // The view's top row, which with folds is not always the viewport's.
        let mut top = match self.pointed().rows.first() {
            Some(Shown::Row(y)) => *y,
            Some(Shown::Folded(span)) => span.first,
            _ => viewport_top,
        };
        for _ in 0..count.unsigned_abs() {
            let found = if count < 0 {
                (0..top).rev().find(|&y| self.starts_prompt(y))
            } else {
                (top + 1..total).find(|&y| self.starts_prompt(y))
            };
            match found {
                Some(y) => top = y,
                None if count > 0 => return Some((from, Top::Bottom, total)),
                None => break,
            }
        }
        // Too near the end for a whole view below it, the view is at the
        // bottom, and follows the output from there.
        let folds = self.spans();
        let view = folds.view(total, self.rows(), Top::Row(top));
        let to = if view.below == 0 {
            Top::Bottom
        } else {
            Top::Row(top)
        };
        Some((from, to, total))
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
        (0..cols).any(|x| {
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .and_then(|grid| grid.cell())
                .and_then(|cell| cell.semantic_content())
                .is_ok_and(|content| content == CellSemanticContent::Input)
        })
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
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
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
        self.drop_lost_folds();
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
        // Read only on a rebuild (every scroll causes one): libghostty warns
        // that the scrollbar can be slow to compute when scrolled back.
        let Some((top, viewport_top, total)) = self.viewport() else {
            return;
        };
        let folds = self.spans();
        let view = folds.view(total, usize::from(screen.rows), top);
        if !view.is_viewport(viewport_top) {
            self.draw_folded(&folds, &view, top, viewport_top, screen);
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
                Shown::Blank => None,
            })
            .collect();
        let palette = self.terminal.color_palette().ok();
        let palette = palette.as_ref().map(|palette| &palette.0);
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        let below = view.next.iter().map_while(|shown| match shown {
            Shown::Row(y) => Some(read_row(&self.terminal, palette, screen, *y)),
            Shown::Folded(span) => Some(folded_line(*span, cols, foreground, background)),
            Shown::Blank => None,
        });
        screen.below = below.collect();
        if let Some(cursor) = &mut screen.cursor {
            cursor.blinking = self.cursor_blink.is_on(self.blinks_by_default);
        }
        self.view = view;
        self.viewport_top = viewport_top;
    }

    /// Fill `screen` with `view` where it is not the viewport, which
    /// `screen` was filled with: the rows it shows are read a run at a
    /// time, scrolling the viewport to each and back to `top` after.
    ///
    /// Each scroll costs the emulator a whole new snapshot, so this is only
    /// done while a fold is in view or near it.
    fn draw_folded(
        &mut self,
        folds: &Folds,
        view: &View,
        top: Top,
        viewport_top: usize,
        screen: &mut Screen,
    ) {
        let rows = usize::from(screen.rows);
        // The cursor and the images were placed as the viewport has them.
        let place = |row: usize| view.index_of(viewport_top + row).map(|index| index as u16);
        screen.cursor_cell = screen
            .cursor_cell
            .and_then(|(col, row)| Some((col, place(usize::from(row))?)));
        screen.cursor = screen.cursor.and_then(|mut cursor| {
            cursor.row = place(usize::from(cursor.row))?;
            Some(cursor)
        });
        screen.placements.retain_mut(|placement| {
            let y = viewport_top as i64 + i64::from(placement.row);
            let Some(counted) = usize::try_from(y)
                .map(|y| folds.counted_if_shown(y))
                .unwrap_or(Some(0))
            else {
                return false;
            };
            let counted = if y < 0 { y } else { counted as i64 };
            placement.row = (counted - view.above as i64) as i32;
            placement.row < rows as i32 && placement.row + placement.rows as i32 > 0
        });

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
                copy_rows(&snapshot, text_buf, screen, first - shown_top, count, at)
            });
            if let Err(err) = copied {
                log::warn!("failed to read rows {first}.. for a folded view: {err}");
            }
        }
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        for (index, shown) in view.rows.iter().enumerate() {
            let line = match shown {
                Shown::Row(_) => continue,
                Shown::Folded(span) => folded_line(*span, cols, foreground, background),
                Shown::Blank => vec![Cell::default(); cols],
            };
            let start = index * cols;
            screen.cells[start..start + cols].clone_from_slice(&line);
        }
        self.go(top);
        // Taken in now, so the next update finds the viewport as it was.
        if let Err(err) = self.render_state.update(&self.terminal) {
            log::warn!("render state update failed: {err}");
        }
    }
}

/// A fold's line: how many rows it holds, dimmed.
fn folded_line(span: Span, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let dim = foreground.blend(background, 0.4);
    let text = format!("▸ {} lines folded", span.lines());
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

/// The rows a fold covers, as the emulator has its ends now; `None` once
/// it has let go of either.
fn fold_rows(fold: &Fold) -> Option<(usize, usize)> {
    let row = |end: &TrackedGridRef| {
        end.point(PointSpace::Screen)
            .ok()
            .flatten()
            .map(|point| point.y as usize)
    };
    Some((row(&fold.first)?, row(&fold.last)?))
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

    if let Err(err) = collect_images(terminal, screen) {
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
fn collect_images(terminal: &Terminal<'_, '_>, screen: &mut Screen) -> VtResult<()> {
    let graphics = match terminal.kitty_graphics() {
        Ok(graphics) => graphics,
        // No storage on the active screen: nothing was ever transmitted.
        Err(_) => {
            screen.images.clear();
            screen.placements.clear();
            return Ok(());
        }
    };

    screen.images.clear();
    screen.placements.clear();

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
            || pos.row + size.rows as i32 <= 0
            || pos.col >= i32::from(screen.cols)
            || pos.row >= i32::from(screen.rows)
        {
            continue;
        }

        screen.placements.push(Placement {
            image: image_id,
            col: pos.col,
            row: pos.row,
            cols: size.cols,
            rows: size.rows,
            z,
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
