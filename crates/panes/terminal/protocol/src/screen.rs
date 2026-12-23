//! The plain-data screen snapshot.
//!
//! Nothing in this module knows about GPUI or libghostty. The VT layer fills a
//! [`Screen`] from its render state, and the painter reads one. That boundary is
//! what keeps the rendering code independent of the specific emulator, and it is
//! where an eventual `Default`/`Style` implementation plugs in.

use std::time::{Duration, Instant};

use crate::{Foldable, OutputHeight};

/// 8-bit-per-channel color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb8 {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// `0xRRGGBB`, the form GPUI's `rgb()` wants.
    pub const fn to_hex(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Mix toward `other`. `t` of 0 keeps `self`, 1 returns `other`.
    ///
    /// Used to render the SGR "faint" attribute, which has no representation in
    /// the terminal protocol beyond "draw this dimmer".
    pub fn blend(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - t) + f32::from(b) * t) as u8;
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }
}

/// Per-cell text attributes, flattened from SGR.
///
/// The emulator reports colors as "unset, palette index, or direct RGB". The
/// snapshot resolves palette indices against the terminal's palette up front, so
/// the painter only ever deals with `Option<Rgb8>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attrs {
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub underline: bool,
}

impl Attrs {
    pub const DEFAULT: Self = Self {
        bold: false,
        italic: false,
        faint: false,
        blink: false,
        inverse: false,
        invisible: false,
        strikethrough: false,
        underline: false,
    };

    pub fn is_plain(self) -> bool {
        self == Self::DEFAULT
    }
}

/// One grapheme cluster plus its resolved appearance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    /// The cell's text. Empty for blank parts of the grid; a space is one space.
    pub text: String,
    pub fg: Option<Rgb8>,
    pub bg: Option<Rgb8>,
    pub attrs: Attrs,
    /// Width in columns: 2 for wide characters, 0 for the spacer that follows one.
    pub width: u8,
}

impl Cell {
    /// Whether this cell is a continuation of the wide glyph to its left, and so
    /// must not be drawn on its own.
    pub fn is_wide_spacer(&self) -> bool {
        self.width == 0
    }

    /// The text to shape for this cell. A cell the child never wrote into holds
    /// no text at all, which still occupies a column and so paints as a space.
    pub fn text_or_space(&self) -> &str {
        if self.text.is_empty() {
            " "
        } else {
            &self.text
        }
    }
}

/// A decoded image, ready to be uploaded as a texture.
///
/// Kitty graphics is the only image protocol in play: libghostty parses the
/// escape sequences and reports the pixels. See the terminal core's `vt` for the hand-off and
/// its UI's `view` for the upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub id: u32,
    /// The pixels, in [`Image::format`], top row first.
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// How `data` is laid out.
    ///
    /// Not always RGBA: libghostty reports a decoded PNG as RGBA8 but passes a
    /// raw `f=24`/`f=32` payload through in the format it arrived in — and `icat`
    /// sends opaque images as raw RGB — so the painter has to convert.
    pub format: PixelFormat,
    /// Content stamp: libghostty increments this process-wide whenever the
    /// pixels for this id change (including a retransmission of identical
    /// bytes). The painter keys its texture cache on it, so a static image is
    /// uploaded once rather than once per frame.
    pub generation: u64,
}

/// How an [`Image`]'s bytes are laid out.
///
/// The variants are the ones libghostty can hand back: 8-bit RGBA from a decoded
/// PNG or an `f=32` payload, 8-bit RGB from `f=24`, and the single-channel forms.
/// `Rgb` is the one that matters in practice, because `icat` picks `f=24` for an
/// image with no transparency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb,
    Rgba,
    /// Two channels, gray then alpha.
    GrayAlpha,
    Gray,
}

impl PixelFormat {
    /// Bytes each pixel occupies.
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Rgb => 3,
            PixelFormat::Rgba => 4,
            PixelFormat::GrayAlpha => 2,
            PixelFormat::Gray => 1,
        }
    }
}

/// One image placed on the grid.
///
/// `col`/`row` are viewport cells and may be negative: a placement whose top has
/// scrolled off keeps its true origin so the rows still on screen stay aligned
/// with the text. `cols`/`rows` are the placement's full grid size — the painter
/// draws at that size and masks the overflow, because `paint_image` has no source
/// rectangle and shrinking the quad would squash the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub image: u32,
    pub col: i32,
    pub row: i32,
    pub cols: u32,
    pub rows: u32,
    /// The z-layer, so a placement can be drawn below or above the text.
    pub z: i32,
    /// The rows of the view it is drawn in, the first and the one past the
    /// last, where it stops short of its own: an image in an output only
    /// some is shown of, or cut across by a fold, has a part to each run of
    /// rows shown. `None` to draw all of it.
    pub clip: Option<(u16, u16)>,
}

/// The rows of a command's block, its prompt and its output, to draw a
/// frame around.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Its first row in the view and the one past its last, either of which
    /// may be out of it.
    pub top: i32,
    pub bottom: i32,
    /// Its output, if how much of that is shown can be changed: there is some,
    /// it is not folded, and no program reading keys itself is drawing it.
    pub output: Option<FrameOutput>,
    /// Its first row, in the screen with its scrollback: which block it is.
    pub block: usize,
    /// Whether a command was run in it, to be answered with by
    /// `Command::CommandOf`.
    pub command: bool,
    /// What can be done with its output.
    pub uses: Option<OutputUses>,
    /// When its command started, if it is running.
    pub running: Option<Instant>,
    /// How its command ran, once it has ended.
    pub run: Option<Run>,
}

/// How a command ran that has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub took: Duration,
    /// The status it ended with, if the shell said it.
    pub status: Option<i32>,
}

/// What can be done with a block's output, some of which is in view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputUses {
    /// A row of the view it is on, for the commands that take one.
    pub row: u16,
    /// What `Command::ToggleFold` does there, if anything.
    pub fold: Option<Foldable>,
    /// What there is for `Command::ToggleOutputHeight` to change.
    pub height: Option<OutputHeight>,
}

/// How much of a block's output is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameOutput {
    /// Its first row, in the screen with its scrollback: which output it is,
    /// as [`OutputWindow::output`] says.
    pub first: usize,
    /// How many rows it has, and how many of them are shown.
    pub rows: usize,
    pub shown: usize,
}

impl Frame {
    /// Whether `row` of the view is one of its rows.
    pub fn contains(&self, row: i32) -> bool {
        (self.top..self.bottom).contains(&row)
    }
}

/// An output taller than is allowed, of which some rows are shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputWindow {
    /// The output's first row, in the screen with its scrollback: which
    /// output this is.
    pub output: usize,
    /// The first row of the view it takes, which may be out of it, and how
    /// many.
    pub top: i32,
    pub rows: u16,
    /// How many rows of the output there are above those shown, and below.
    pub above: usize,
    pub below: usize,
    /// The row after the last shown, drawn partly as it scrolls smoothly.
    pub next: Vec<Cell>,
}

/// A viewport-shaped snapshot of the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    /// Row-major, `rows * cols` entries.
    pub cells: Vec<Cell>,
    pub background: Rgb8,
    pub foreground: Rgb8,
    /// Color for the caret. An application choice rather than terminal state, so
    /// it is not overwritten by the emulator when it reports its own colors.
    pub cursor_color: Rgb8,
    /// The cursor to draw; `None` while the program hides it, or it is
    /// scrolled out of view.
    pub cursor: Option<Cursor>,
    /// The column and row of the cursor, hidden or not, if it is in view:
    /// where what is typed goes. A program that draws a cursor of its own
    /// hides this one, yet leaves it there.
    pub cursor_cell: Option<(u16, u16)>,
    /// What is selected, a span to each row with any of it, top to bottom.
    pub selection: Vec<SelectedSpan>,
    /// What a search has found in view, from top to bottom.
    pub matches: Vec<MatchSpan>,
    /// Kitty graphics images, keyed by their protocol id.
    pub images: Vec<Image>,
    /// Where those images go on the grid.
    pub placements: Vec<Placement>,
    /// The rows just below the view, which are drawn partly: a smooth
    /// scroll draws the view up to a row higher, and the pane's height may
    /// leave part of a row below the last whole one. Two at most; empty at
    /// the bottom of the scrollback, where there are none.
    pub below: Vec<Vec<Cell>>,
    /// How many rows there are above the view and below it: how far it
    /// can scroll up and down. Rows hidden in folds are not counted.
    pub scroll_above: usize,
    pub scroll_below: usize,
    /// The rows showing a folded command's output as one line.
    pub folded: Vec<u16>,
    /// Which rows of the screen with its scrollback, counted from its top,
    /// each row of the view shows: the one row, or a folded output's first
    /// and last. `None` for a row past the end. A UI tells by it where each
    /// row went when a fold changes the view.
    pub shows: Vec<Option<(usize, usize)>>,
    /// The blocks in view, top to bottom.
    pub frames: Vec<Frame>,
    /// The outputs in view that only some is shown of, top to bottom.
    pub windows: Vec<OutputWindow>,
    /// The command whose output the top of the view is in, when the command
    /// itself is above it: the row to keep drawn over the first.
    pub pinned: Option<Vec<Cell>>,
}

impl Default for Screen {
    fn default() -> Self {
        Self::new(1, 1)
    }
}

/// What the caret looks like. A child picks one with DECSCUSR
/// (`CSI Ps SP q`); until it does, and once it gives that up, it is the
/// default one (`Command::SetDefaultCursor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    /// The whole cell.
    #[default]
    Block,
    /// A line along the left edge of the cell.
    Bar,
    /// A line along the bottom of the cell.
    Underline,
}

/// Caret position and shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub shape: CursorShape,
    /// Whether it blinks, in the pane with focus, if its UI has cursors
    /// blink at all.
    pub blinking: bool,
}

/// The cells selected in one row: whole characters, so never half of a
/// wide one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedSpan {
    pub row: u16,
    /// The first column selected, and the one past the last.
    pub start: u16,
    pub end: u16,
}

/// The cells in one row of something found: one that wraps has a span in each
/// row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchSpan {
    pub row: u16,
    /// Its first column, and the one past its last.
    pub start: u16,
    pub end: u16,
    /// Whether it is the match gone to.
    pub is_current: bool,
}

impl Screen {
    /// An empty screen of the given size.
    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            cells: vec![Cell::default(); cols as usize * rows as usize],
            background: Rgb8::new(0x10, 0x13, 0x18),
            foreground: Rgb8::new(0xd7, 0xde, 0xe9),
            cursor_color: Rgb8::new(0x62, 0xa0, 0xea),
            cursor: None,
            cursor_cell: None,
            selection: Vec::new(),
            matches: Vec::new(),
            images: Vec::new(),
            placements: Vec::new(),
            below: Vec::new(),
            scroll_above: 0,
            scroll_below: 0,
            folded: Vec::new(),
            shows: Vec::new(),
            frames: Vec::new(),
            windows: Vec::new(),
            pinned: None,
        }
    }

    pub fn cell(&self, row: u16, col: u16) -> Option<&Cell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.cells
            .get(row as usize * self.cols as usize + col as usize)
    }

    pub fn row(&self, row: u16) -> &[Cell] {
        let start = row as usize * self.cols as usize;
        let end = (start + self.cols as usize).min(self.cells.len());
        self.cells.get(start..end).unwrap_or(&[])
    }

    /// A row of the view, or one of [`Self::below`] for a row after the
    /// last.
    pub fn drawn_row(&self, row: u16) -> &[Cell] {
        match usize::from(row).checked_sub(usize::from(self.rows)) {
            Some(below) => self.below.get(below).map_or(&[], Vec::as_slice),
            None => self.row(row),
        }
    }
}
