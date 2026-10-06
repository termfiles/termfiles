//! The plain-data screen snapshot.
//!
//! Nothing in this module knows about GPUI or libghostty. The VT layer fills a
//! [`Screen`] from its render state, and the painter reads one. That boundary is
//! what keeps the rendering code independent of the specific emulator, and it is
//! where an eventual `Default`/`Style` implementation plugs in.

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
        if self.text.is_empty() { " " } else { &self.text }
    }
}

/// A decoded image, ready to be uploaded as a texture.
///
/// Kitty graphics is the only image protocol in play: libghostty parses the
/// escape sequences and decodes PNG payloads into RGBA for us, so the painter
/// receives plain bytes and never sees a protocol. See [`crate::vt`] for the
/// hand-off and [`crate::view`] for the upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub id: u32,
    /// RGBA8, `width * height * 4` bytes, top row first.
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Content stamp: libghostty increments this process-wide whenever the
    /// pixels for this id change (including a retransmission of identical
    /// bytes). The painter keys its texture cache on it, so a static image is
    /// uploaded once rather than once per frame.
    pub generation: u64,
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
    pub cursor: Option<Cursor>,
    /// Kitty graphics images, keyed by their protocol id.
    pub images: Vec<Image>,
    /// Where those images go on the grid.
    pub placements: Vec<Placement>,
}

impl Default for Screen {
    fn default() -> Self {
        Self::new(1, 1)
    }
}

/// Caret position and shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    /// Whether the terminal asked for a blinking cursor.
    pub blinking: bool,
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
            images: Vec::new(),
            placements: Vec::new(),
        }
    }

    pub fn cell(&self, row: u16, col: u16) -> Option<&Cell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.cells.get(row as usize * self.cols as usize + col as usize)
    }

    pub fn row(&self, row: u16) -> &[Cell] {
        let start = row as usize * self.cols as usize;
        let end = (start + self.cols as usize).min(self.cells.len());
        self.cells.get(start..end).unwrap_or(&[])
    }
}
