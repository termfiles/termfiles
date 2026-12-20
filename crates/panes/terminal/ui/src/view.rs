//! The GPUI element that paints a terminal snapshot.
//!
//! This module is the only one in the crate that draws, with the textures
//! `images` makes of a screen's images. It reads [`Screen`] and
//! nothing else — not the emulator, not the PTY — so the cost of a frame is
//! exactly "one shaped line per visible row, plus one background quad per run of
//! non-default backgrounds".

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Element, ElementId, Font, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, PaintQuad, Pixels, Point, Rgba, StrikethroughStyle, Style, TextAlign,
    TextRun, UnderlineStyle, Window, fill, point, px, relative, size,
};

use crate::blocks;
use crate::composing::Composed;
use crate::images;
use crate::metrics::{CellMetrics, TerminalStyle, build_font};
use crate::motion::RowMove;
use termfiles_terminal_protocol::{
    Attrs, Cell, Cursor, CursorShape, Frame, HyperlinkSpan, OutputWindow, Rgb8, Screen,
    SelectedSpan,
};

/// Accumulates one run per styling change while a row is scanned, so a row of
/// plain text shapes as a single run.
struct RunBuilder {
    runs: Vec<TextRun>,
    font_normal: Font,
    font_bold: Font,
    font_italic: Font,
    font_bold_italic: Font,
}

impl RunBuilder {
    fn new(style: &TerminalStyle) -> Self {
        let family = style.font_family.clone();
        Self {
            runs: Vec::new(),
            font_normal: build_font(family.clone(), FontWeight::NORMAL, false),
            font_bold: build_font(family.clone(), FontWeight::BOLD, false),
            font_italic: build_font(family.clone(), FontWeight::NORMAL, true),
            font_bold_italic: build_font(family, FontWeight::BOLD, true),
        }
    }

    fn clear(&mut self) {
        self.runs.clear();
    }

    /// Add `cell`, underlined if the child says so or it is of the `linked`
    /// cells.
    fn push(&mut self, cell: &Cell, linked: bool, screen: &Screen) {
        // `len` is the utf8 byte count of the text shaped for this cell;
        // `text_or_space` is what the painter appended, so the two agree.
        let len = cell.text_or_space().len();
        let attrs = cell.attrs;
        let mut fg = cell.fg.unwrap_or(screen.foreground);
        let mut bg = cell.bg;
        if attrs.inverse {
            fg = bg.unwrap_or(screen.background);
            bg = Some(cell.fg.unwrap_or(screen.foreground));
        }
        if attrs.faint {
            fg = fg.blend(screen.background, 0.55);
        }

        let run = TextRun {
            len,
            font: self.font(attrs),
            color: hsla(fg),
            background_color: bg.map(hsla),
            underline: (attrs.underline || linked).then(|| UnderlineStyle {
                thickness: px(1.0),
                color: Some(hsla(fg)),
                wavy: false,
            }),
            strikethrough: attrs.strikethrough.then(|| StrikethroughStyle {
                thickness: px(1.0),
                color: Some(hsla(fg)),
            }),
        };

        if let Some(last) = self.runs.last_mut()
            && last.color == run.color
            && last.background_color == run.background_color
            && last.underline.is_some() == run.underline.is_some()
            && last.strikethrough.is_some() == run.strikethrough.is_some()
            && font_eq(&last.font, &run.font)
        {
            last.len += run.len;
            return;
        }
        self.runs.push(run);
    }

    fn font(&self, attrs: Attrs) -> Font {
        match (attrs.bold, attrs.italic) {
            (true, true) => self.font_bold_italic.clone(),
            (true, false) => self.font_bold.clone(),
            (false, true) => self.font_italic.clone(),
            (false, false) => self.font_normal.clone(),
        }
    }
}

fn font_eq(a: &Font, b: &Font) -> bool {
    a.family == b.family && a.weight == b.weight && a.style == b.style
}

fn hsla(color: Rgb8) -> Hsla {
    Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: 1.0,
    }
    .into()
}

/// What `prepaint` hands to `paint`.
///
/// `pub` because it appears in the `Element` impl's associated types, which are
/// part of a public trait.
pub struct PrepaintState {
    background: Hsla,
    /// The blocks' frames, under everything.
    frames: Vec<PaintQuad>,
    /// How their commands ended, or run, in the frames' bottom edges.
    runs: Vec<PaintedRun>,
    /// Over the rows of the outputs only some is shown of, where they are
    /// cut off, and over those under the command kept at the top.
    fades: Vec<PaintQuad>,
    /// The bars of the outputs scrolled, over the rows.
    bars: Vec<PaintQuad>,
    /// The terminal's own bar, outside the frames.
    lane_bar: Option<PaintQuad>,
    pinned: Option<PaintedPinned>,
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    /// Each shape of the selection, and what it is cut off at.
    selection: Vec<(gpui::Path<Pixels>, Option<Bounds<Pixels>>)>,
    lines: Vec<ShapedRow>,
    cursor: Option<PaintedCursor>,
    /// The cell the IME puts its candidates by, whatever the cursor's
    /// shape, and even if it is hidden.
    caret: Option<Bounds<Pixels>>,
    composing: Option<PaintedComposing>,
    /// Images to draw, in draw order.
    images: Vec<PaintedImage>,
}

struct PaintedImage {
    /// The grid quad it covers, and the part of it to draw.
    quad: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    texture: Arc<gpui::RenderImage>,
}

/// How a command ended, or runs, over the bottom edge of its block's frame.
struct PaintedRun {
    /// Under the text, in the frame and out of it.
    inside: PaintQuad,
    outside: PaintQuad,
    /// Before the text while the command runs.
    dots: Vec<PaintQuad>,
    line: ShapedRow,
}

/// The size of the text of how a command ended, of the terminal's, how opaque it
/// is, and the space at its sides.
const RUN_SIZE: f32 = 0.8;
const RUN: f32 = 0.5;
/// How opaque the brightest of the dots is.
const DOTS: f32 = 0.5;
const RUN_PADDING: Pixels = px(6.0);

/// The color of a status that says a command failed: a red to be read on a
/// light background and on a dark one.
const FAILED: Hsla = Hsla {
    h: 0.0,
    s: 0.65,
    l: 0.58,
    a: 1.0,
};

/// The command kept at the top of the view, over the first row, laid out.
struct PaintedPinned {
    quad: Bounds<Pixels>,
    fill: Hsla,
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    lines: Vec<ShapedRow>,
}

/// A row to lay out.
struct RowToLay<'a> {
    /// Where it is, in rows from the top of the view.
    at: i32,
    /// Its row in the view, if it is one, for the link to underline.
    row: Option<u16>,
    cells: &'a [Cell],
    /// How far it is drawn from its place, and how opaque.
    shift: Pixels,
    alpha: f32,
    clip: Option<Bounds<Pixels>>,
}

/// The rows of an output of which only some is shown: cut off at its edges,
/// and drawn higher when it is scrolled on its own, part of a row further.
///
/// Also when it is not: a glyph can be taller than its row, as a font's lines
/// for tables are to meet the next row's, and would stick out of the edge, past
/// what fades the row out.
struct Slide<'a> {
    rows: std::ops::Range<i32>,
    offset: Pixels,
    clip: Bounds<Pixels>,
    next: &'a [Cell],
}

/// The cursor, laid out.
struct PaintedCursor {
    /// What is filled, in its shape.
    quad: Bounds<Pixels>,
    color: Hsla,
    /// The column and row it is in, and how long its turns are, if it is
    /// one that blinks.
    blinking: Option<((u16, u16), Duration)>,
}

/// Text being composed, laid out. It is drawn over the screen, with a cursor
/// of its own at its end in place of the terminal's.
struct PaintedComposing {
    rows: Vec<(Bounds<Pixels>, ShapedRow)>,
    background: Hsla,
    cursor: (Bounds<Pixels>, Hsla),
}

struct ShapedRow {
    line: gpui::ShapedLine,
    origin: Point<Pixels>,
    clip: Option<Bounds<Pixels>>,
}

impl ShapedRow {
    fn paint(&self, metrics: CellMetrics, window: &mut Window, cx: &mut App) {
        let mask = self.clip.map(|bounds| gpui::ContentMask { bounds });
        window.with_content_mask(mask, |window| self.paint_line(metrics, window, cx));
    }

    fn paint_line(&self, metrics: CellMetrics, window: &mut Window, cx: &mut App) {
        // `TextAlign::Left` + `None`: the caller positions every run, so the
        // align/baseline-width arguments gpui-pre's `paint` grew are unused.
        if let Err(err) = self.line.paint(
            self.origin,
            metrics.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        ) {
            log::warn!("failed to paint terminal row: {err}");
        }
    }
}

/// What to cut drawing off at for it to end where a quad of these `bounds`
/// does. gpui rounds a quad's edges to the nearest pixel, but what something
/// is cut off at outward, so a row cut off there would stick out a pixel from
/// under what fades it out. `snap` is [`Window::pixel_snap`].
fn cut_at(bounds: Bounds<Pixels>, snap: impl Fn(Pixels) -> Pixels) -> Bounds<Pixels> {
    // A little inside the pixel's edge, for an error in the last digit not to
    // round it outward after all.
    let inside = px(0.01);
    Bounds::from_corners(
        point(snap(bounds.left()) + inside, snap(bounds.top()) + inside),
        point(
            snap(bounds.right()) - inside,
            snap(bounds.bottom()) - inside,
        ),
    )
}

/// Paints a [`Screen`] snapshot.
pub struct TerminalElement {
    screen: Arc<Mutex<Screen>>,
    style: TerminalStyle,
    metrics: CellMetrics,
    /// The pane to route text input to. `None` for a pane with no entity (a
    /// standalone element), which simply gets no IME.
    input: Option<InputTarget>,
    /// The cells of the link to underline, if one is pointed out.
    hyperlink: Vec<HyperlinkSpan>,
    /// How far up the rows are drawn, for smooth scrolling. The row below
    /// the view fills the gap this leaves at the bottom.
    offset: Pixels,
    /// Rows drawn away from their places, while a fold moves them: each
    /// row's move, if it has one.
    moving: Vec<Option<RowMove>>,
    /// Whether only the rows that move are drawn, each over its own strip
    /// of background, and nothing else: the rows a fold takes away, over
    /// the view as it is now.
    only_moving: bool,
    /// The output scrolled on its own, by [`OutputWindow::output`], and how
    /// far up its rows are drawn for it, as `offset` is for the view's.
    ///
    /// [`OutputWindow::output`]: termfiles_terminal_protocol::OutputWindow
    output_offset: Option<(usize, Pixels)>,
    /// Which of [`Screen::frames`] the pointer is in.
    hovered: Option<usize>,
    lane_hovered: bool,
    /// The time it is drawn at, if it says how long a command has run.
    now: Option<Instant>,
}

/// What [`handle_ime`](crate::input_handler::handle_ime) needs: the pane
/// entity and the focus handle whose focusing turns text input on.
#[derive(Clone)]
pub struct InputTarget {
    pub pane: gpui::Entity<crate::pane::TerminalPane>,
    pub focus: gpui::FocusHandle,
}

impl TerminalElement {
    pub fn new(screen: Arc<Mutex<Screen>>, style: TerminalStyle, metrics: CellMetrics) -> Self {
        Self {
            screen,
            style,
            metrics,
            input: None,
            hyperlink: Vec::new(),
            offset: px(0.0),
            moving: Vec::new(),
            only_moving: false,
            output_offset: None,
            hovered: None,
            lane_hovered: false,
            now: None,
        }
    }

    /// Draw the rows of an output that scrolls on its own this much higher
    /// (less than a row), the output told by its first row in the screen.
    pub fn with_output_offset(mut self, output: usize, offset: Pixels) -> Self {
        self.output_offset = Some((output, offset));
        self
    }

    /// Draw this one of the blocks' frames as the one the pointer is in.
    pub fn with_hovered(mut self, frame: Option<usize>) -> Self {
        self.hovered = frame;
        self
    }

    /// Say beside a running command how long it has run by `now`. What draws
    /// the element is to draw it again for that to go on.
    pub fn with_now(mut self, now: Option<Instant>) -> Self {
        self.now = now;
        self
    }

    /// Draw the bar in the lane as with the pointer there.
    pub fn with_lane_hovered(mut self, hovered: bool) -> Self {
        self.lane_hovered = hovered;
        self
    }

    /// Offer the window's text input (IME included) to `pane` while `focus`
    /// holds focus.
    pub fn with_input(
        mut self,
        pane: gpui::Entity<crate::pane::TerminalPane>,
        focus: gpui::FocusHandle,
    ) -> Self {
        self.input = Some(InputTarget { pane, focus });
        self
    }

    /// Draw the rows `offset` higher (less than a row), for smooth
    /// scrolling. Ignored when there are no rows below the view to fill
    /// the gap at the bottom.
    pub fn with_offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }

    /// Draw each row where its move puts it, as opaque as it says: the
    /// view as it is while a fold moves its rows there. A row past the end
    /// of `rows` is drawn in place.
    pub fn with_moving(mut self, rows: Vec<RowMove>) -> Self {
        self.moving = rows.into_iter().map(Some).collect();
        self.only_moving = false;
        self
    }

    /// Draw only the rows with a move, where it puts them, each over a
    /// strip of the background; nothing else (no cursor, no selection, no
    /// image). The rows of a view going, over the view coming.
    pub fn with_going(mut self, rows: Vec<Option<RowMove>>) -> Self {
        self.moving = rows;
        self.only_moving = true;
        self
    }

    /// The move of `row`, if it is drawn away from its place.
    fn row_move(&self, row: u16) -> Option<RowMove> {
        self.moving.get(usize::from(row)).copied().flatten()
    }

    /// How far `row` is drawn from its place, and how opaque.
    fn row_shift(&self, row: u16) -> (Pixels, f32) {
        self.row_move(row).map_or((px(0.0), 1.0), |moved| {
            (
                self.metrics.line_height * (moved.at - f32::from(row)),
                moved.alpha,
            )
        })
    }

    /// Underline these cells: the link the pointer is on.
    pub fn with_hyperlink(mut self, spans: Vec<HyperlinkSpan>) -> Self {
        self.hyperlink = spans;
        self
    }

    /// Drops what is being composed once the pane or the window loses focus:
    /// an input method does not say that it has given it up.
    fn end_composing_unless_focused(&self, window: &Window, cx: &mut App) {
        if let Some(input) = &self.input
            && !(input.focus.is_focused(window) && window.is_window_active())
        {
            input.pane.update(cx, |pane, cx| pane.set_composing("", cx));
        }
    }

    /// The outputs in view of which only some is shown. While rows move, their
    /// edges go with their first row and their last. `snap` is
    /// [`Window::pixel_snap`].
    fn slides<'a>(
        &self,
        grid: Bounds<Pixels>,
        screen: &'a Screen,
        snap: impl Fn(Pixels) -> Pixels,
    ) -> Vec<Slide<'a>> {
        if self.only_moving {
            return Vec::new();
        }
        let line = self.metrics.line_height;
        let place = |row: i32| {
            let moved = u16::try_from(row).ok().and_then(|row| self.row_move(row));
            grid.top() + line * moved.map_or(row as f32, |moved| moved.at)
        };
        let slides = screen.windows.iter().map(|window| {
            let rows = blocks::rows_of(window);
            let shown = Bounds::from_corners(
                point(grid.left(), place(rows.start)),
                point(grid.right(), place(rows.end - 1) + line),
            );
            Slide {
                rows,
                offset: self.offset_in(window).clamp(px(0.0), line),
                clip: cut_at(blocks::across(shown), &snap),
                next: &window.next,
            }
        });
        slides.collect()
    }

    /// How far `row` is drawn from its place, how opaque, and what it is cut
    /// off at.
    fn row_drawn(&self, row: u16, slides: &[Slide<'_>]) -> (Pixels, f32, Option<Bounds<Pixels>>) {
        let (shift, alpha) = self.row_shift(row);
        let slide = slides
            .iter()
            .find(|slide| slide.rows.contains(&i32::from(row)));
        match slide {
            Some(slide) => (shift - slide.offset, alpha, Some(slide.clip)),
            None => (shift, alpha, None),
        }
    }

    /// The text of each of the first `drawn` rows, and the backgrounds
    /// behind it.
    fn lay_rows(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        visible_cols: u16,
        drawn: u16,
        slides: &[Slide<'_>],
        window: &Window,
    ) -> (Vec<(Bounds<Pixels>, Hsla)>, Vec<ShapedRow>) {
        let mut backgrounds = Vec::new();
        let mut lines = Vec::with_capacity(usize::from(drawn));
        let mut runs = RunBuilder::new(&self.style);
        let foreground = hsla(screen.foreground);
        for row in 0..drawn {
            if self.only_moving && self.row_move(row).is_none() {
                continue;
            }
            let (shift, alpha, clip) = self.row_drawn(row, slides);
            if self.only_moving {
                let mut strip = span_quad(bounds, self.metrics, row, 0, visible_cols);
                strip.origin.y += shift;
                backgrounds.push((strip, hsla(screen.background).opacity(alpha)));
                let framed = |frame: &Frame| frame.contains(row.into());
                if screen.frames.iter().any(framed) {
                    let fill = blocks::fill_of(foreground, false);
                    backgrounds.push((strip, fill.opacity(alpha)));
                }
            }
            let row = RowToLay {
                at: row.into(),
                row: Some(row),
                cells: screen.drawn_row(row),
                shift,
                alpha,
                clip,
            };
            self.lay_row(
                bounds,
                screen,
                row,
                visible_cols,
                &mut runs,
                &mut backgrounds,
                &mut lines,
                window,
            );
        }
        // The row coming into view at the bottom of each scrolled into a row.
        for slide in slides.iter().filter(|slide| slide.offset > px(0.0)) {
            let row = RowToLay {
                at: slide.rows.end,
                row: None,
                cells: slide.next,
                shift: -slide.offset,
                alpha: 1.0,
                clip: Some(slide.clip),
            };
            self.lay_row(
                bounds,
                screen,
                row,
                visible_cols,
                &mut runs,
                &mut backgrounds,
                &mut lines,
                window,
            );
        }
        (backgrounds, lines)
    }

    /// A row's text, shaped in runs of one style, and the backgrounds behind
    /// it, one quad per run of cells that share one.
    #[expect(clippy::too_many_arguments)]
    fn lay_row(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        row: RowToLay<'_>,
        visible_cols: u16,
        runs: &mut RunBuilder,
        backgrounds: &mut Vec<(Bounds<Pixels>, Hsla)>,
        lines: &mut Vec<ShapedRow>,
        window: &Window,
    ) {
        let metrics = self.metrics;
        let origin = point(
            bounds.origin.x,
            bounds.origin.y + metrics.line_height * row.at as f32 + row.shift,
        );
        let placed = Bounds::new(origin, bounds.size);
        let mut line_text = String::with_capacity(usize::from(visible_cols) * 2);
        runs.clear();
        let mut background = |start: u16, end: u16, color: Rgb8| {
            let mut quad = span_quad(placed, metrics, 0, start, end);
            if let Some(clip) = row.clip {
                quad = quad.intersect(&clip);
            }
            backgrounds.push((quad, hsla(color).opacity(row.alpha)));
        };
        // Background span being accumulated in this row.
        let mut span: Option<(u16, Rgb8)> = None;

        for (col, cell) in (0..visible_cols).zip(row.cells) {
            // A wide glyph is one grapheme spanning two columns; its trailing
            // spacer cell must contribute neither text nor a column.
            if cell.is_wide_spacer() {
                continue;
            }
            line_text.push_str(cell.text_or_space());
            let linked = row
                .row
                .is_some_and(|row| self.hyperlink.iter().any(|span| span.contains(row, col)));
            runs.push(cell, linked, screen);

            // One quad per run of identical backgrounds, not one per cell.
            let color = painted_background(cell, screen);
            match (span, color) {
                (None, Some(color)) => span = Some((col, color)),
                (Some((start, color)), next) if next != Some(color) => {
                    background(start, col, color);
                    span = next.map(|next| (col, next));
                }
                _ => {}
            }
        }
        if let Some((start, color)) = span {
            background(start, visible_cols, color);
        }
        if line_text.is_empty() {
            return;
        }
        let alpha = row.alpha;
        if alpha < 1.0 {
            for run in &mut runs.runs {
                run.color = run.color.opacity(alpha);
                run.background_color = run.background_color.map(|color| color.opacity(alpha));
                if let Some(underline) = &mut run.underline {
                    underline.color = underline.color.map(|color| color.opacity(alpha));
                }
                if let Some(strikethrough) = &mut run.strikethrough {
                    strikethrough.color = strikethrough.color.map(|color| color.opacity(alpha));
                }
            }
        }
        lines.push(ShapedRow {
            line: window.text_system().shape_line(
                line_text.into(),
                self.style.font_size,
                &runs.runs,
                None,
            ),
            origin,
            clip: row.clip,
        });
    }

    /// The blocks' frames. While a fold moves the rows, the edges move with
    /// them: a frame's bottom with the block after it, as its own last row
    /// may be one that is going.
    fn lay_frames(&self, grid: Bounds<Pixels>, screen: &Screen) -> Vec<PaintQuad> {
        if self.only_moving {
            return Vec::new();
        }
        let frames = (0..screen.frames.len()).map(|index| {
            blocks::frame(
                grid,
                self.metrics,
                self.frame_rows(screen, index),
                hsla(screen.foreground),
                self.hovered == Some(index),
            )
        });
        frames.collect()
    }

    /// The rows a frame is drawn around.
    fn frame_rows(&self, screen: &Screen, index: usize) -> (f32, f32) {
        let moved = |row: i32| {
            let row = u16::try_from(row).ok()?;
            self.row_move(row).map(|moved| moved.at)
        };
        let frame = &screen.frames[index];
        let top = moved(frame.top).unwrap_or(frame.top as f32);
        let bottom = screen
            .frames
            .get(index + 1)
            .and_then(|next| Some(moved(next.top)? - 1.0))
            .unwrap_or(frame.bottom as f32);
        (top, bottom)
    }

    /// How the commands ended, or how long one has run, in the bottom edges of their blocks: there it
    /// is in the way of no text, a prompt's right side included.
    fn lay_runs(&self, grid: Bounds<Pixels>, screen: &Screen, window: &Window) -> Vec<PaintedRun> {
        if self.only_moving {
            return Vec::new();
        }
        let runs = screen
            .frames
            .iter()
            .enumerate()
            .filter_map(|(index, frame)| {
                if !frame.command {
                    return None;
                }
                let failed = frame.run.and_then(|run| run.status).unwrap_or(0) != 0;
                let passed = match frame.running {
                    Some(since) => Some(self.now?.saturating_duration_since(since)),
                    None => None,
                };
                let (status, took) = match passed {
                    Some(passed) => (String::new(), blocks::running_label(passed)?),
                    None => blocks::run_label(frame.run?),
                };
                let faint = hsla(screen.foreground).opacity(RUN);
                let of_status = if failed { FAILED } else { faint };
                let part = |text: &str, color| TextRun {
                    len: text.len(),
                    font: build_font(self.style.font_family.clone(), FontWeight::NORMAL, false),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let mut parts = vec![part(&status, of_status), part(&took, faint)];
                parts.retain(|part| part.len > 0);
                let line = window.text_system().shape_line(
                    (status + &took).into(),
                    self.style.font_size * RUN_SIZE,
                    &parts,
                    None,
                );
                let (_, bottom) = self.frame_rows(screen, index);
                // As high as the text's capitals, about, and of as many whole
                // pixels as keep the dots alike.
                let dots = window.pixel_snap(self.style.font_size * RUN_SIZE * 0.1) * 8.0;
                let before = match passed {
                    Some(_) => dots + RUN_PADDING,
                    None => px(0.0),
                };
                let width = before + line.width + RUN_PADDING * 2.0;
                let quad = blocks::in_edge(grid, self.metrics, bottom, width)?;
                // It interrupts the edge, as the color on either side of it.
                let half = size(quad.size.width, quad.size.height / 2.0);
                let origin = point(
                    quad.left() + RUN_PADDING + before,
                    quad.center().y - self.metrics.line_height / 2.0,
                );
                let dots = passed.map(|passed| {
                    let corner = point(
                        window.pixel_snap(quad.left() + RUN_PADDING),
                        window.pixel_snap(quad.center().y - dots / 2.0),
                    );
                    let color = hsla(screen.foreground).opacity(DOTS);
                    blocks::turning_dots(corner, dots, passed, color).collect()
                });
                Some(PaintedRun {
                    inside: fill(
                        Bounds::new(quad.origin, half),
                        self.behind_block(screen, index),
                    ),
                    outside: fill(
                        Bounds::new(point(quad.left(), quad.center().y), half),
                        hsla(screen.background),
                    ),
                    dots: dots.unwrap_or_default(),
                    line: ShapedRow {
                        line,
                        origin,
                        clip: None,
                    },
                })
            });
        runs.collect()
    }

    /// How far up this window's rows are drawn for a smooth scroll of it.
    fn offset_in(&self, window: &OutputWindow) -> Pixels {
        match self.output_offset {
            Some((output, offset)) if output == window.output && window.below > 0 => offset,
            _ => px(0.0),
        }
    }

    /// Where the outputs only some is shown of fade out. While rows move, they
    /// go with the output's first. So do the rows under the command kept at
    /// the top, where it is drawn.
    fn lay_fades(
        &self,
        bounds: Bounds<Pixels>,
        grid: Bounds<Pixels>,
        screen: &Screen,
    ) -> Vec<PaintQuad> {
        if self.only_moving {
            return Vec::new();
        }
        let pinned = self.pinned_at(bounds, grid, screen);
        let under_pinned = pinned.and_then(|pinned| {
            let background = self.behind_block(screen, 0);
            blocks::pinned_fade(pinned, grid.origin, self.metrics, screen, background)
        });
        let fades = screen.windows.iter().flat_map(|window| {
            let mut grid = grid;
            let moved = u16::try_from(window.top)
                .ok()
                .and_then(|row| self.row_move(row));
            if let Some(moved) = moved {
                grid.origin.y += self.metrics.line_height * (moved.at - window.top as f32);
            }
            let mut frames = screen.frames.iter();
            let block = frames.position(|frame| frame.contains(window.top));
            let background = block.map_or_else(
                || hsla(screen.background),
                |block| self.behind_block(screen, block),
            );
            let offset = self.offset_in(window);
            let kept = pinned.map(|pinned| pinned.bottom());
            blocks::fades(grid, self.metrics, window, offset, kept, background)
        });
        fades.chain(under_pinned).collect()
    }

    /// The color the rows of a block are on, by its place in
    /// [`Screen::frames`].
    fn behind_block(&self, screen: &Screen, block: usize) -> Hsla {
        let fill = blocks::fill_of(hsla(screen.foreground), self.hovered == Some(block));
        hsla(screen.background).blend(fill)
    }

    /// Where the command kept at the top of the view is drawn. Not while rows
    /// move.
    fn pinned_at(
        &self,
        bounds: Bounds<Pixels>,
        grid: Bounds<Pixels>,
        screen: &Screen,
    ) -> Option<Bounds<Pixels>> {
        if !self.moving.is_empty() {
            return None;
        }
        blocks::pinned(bounds, grid.origin, self.metrics, screen)
    }

    /// The bars of the outputs only some is shown of. Not while rows move:
    /// the bar's place is where they are going.
    fn lay_bars(&self, grid: Bounds<Pixels>, screen: &Screen) -> Vec<PaintQuad> {
        if !self.moving.is_empty() {
            return Vec::new();
        }
        let hovered = self.hovered.and_then(|index| screen.frames.get(index));
        let bars = screen.windows.iter().filter_map(|window| {
            let offset = self.offset_in(window);
            let hovered = hovered.is_some_and(|frame| frame.contains(window.top));
            let color = hsla(screen.foreground);
            let bar = blocks::output_bar(grid, self.metrics, window, offset)?;
            Some(bar.quad(color, hovered))
        });
        bars.collect()
    }

    /// The terminal's own bar, in the lane.
    fn lay_lane_bar(&self, bounds: Bounds<Pixels>, screen: &Screen) -> Option<PaintQuad> {
        if self.only_moving {
            return None;
        }
        let offset = blocks::scrolled_by(self.offset, self.metrics, screen);
        let bar = blocks::lane_bar(bounds, self.metrics, screen, offset)?;
        Some(bar.quad(hsla(screen.foreground), self.lane_hovered))
    }

    /// The command kept at the top of the view.
    fn lay_pinned(
        &self,
        bounds: Bounds<Pixels>,
        grid: Bounds<Pixels>,
        screen: &Screen,
        visible_cols: u16,
        window: &Window,
    ) -> Option<PaintedPinned> {
        let quad = self.pinned_at(bounds, grid, screen)?;
        let row = RowToLay {
            at: 0,
            row: None,
            cells: screen.pinned.as_ref()?,
            shift: px(0.0),
            alpha: 1.0,
            clip: None,
        };
        let (mut backgrounds, mut lines) = (Vec::new(), Vec::new());
        self.lay_row(
            quad,
            screen,
            row,
            visible_cols,
            &mut RunBuilder::new(&self.style),
            &mut backgrounds,
            &mut lines,
            window,
        );
        Some(PaintedPinned {
            quad: blocks::across(quad),
            // As the rest of its block, for nothing to part the two.
            fill: self.behind_block(screen, 0),
            backgrounds,
            lines,
        })
    }

    /// The terminal's cursor, if it is shown and on screen.
    fn lay_cursor(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        (visible_cols, visible_rows): (u16, u16),
        slides: &[Slide<'_>],
        window: &Window,
    ) -> Option<PaintedCursor> {
        let cursor = screen.cursor?;
        if self.only_moving || cursor.row >= visible_rows || cursor.col >= visible_cols {
            return None;
        }
        let (shift, alpha, clip) = self.row_drawn(cursor.row, slides);
        let mut quad = cursor_quad(
            bounds,
            self.metrics,
            self.style.font_size,
            cursor,
            screen,
            |length| window.pixel_snap(length),
        );
        quad.origin.y += shift;
        if let Some(clip) = clip {
            quad = quad.intersect(&clip);
        }
        Some(PaintedCursor {
            quad,
            color: hsla(screen.cursor_color).opacity(alpha),
            blinking: (cursor.blinking && !self.style.cursor_blink.is_zero())
                .then_some(((cursor.col, cursor.row), self.style.cursor_blink)),
        })
    }

    /// The cell for the IME to put its candidates by while nothing is being
    /// composed: the cursor's, whatever its shape, and even if it is hidden.
    fn caret(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        (visible_cols, visible_rows): (u16, u16),
    ) -> Option<Bounds<Pixels>> {
        let (col, row) = screen
            .cursor_cell
            .filter(|(col, row)| *col < visible_cols && *row < visible_rows)?;
        Some(span_quad(bounds, self.metrics, row, col, col + 1))
    }

    /// The selection's shapes, cut to the visible grid.
    fn lay_selection(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        (visible_cols, visible_rows): (u16, u16),
        slides: &[Slide<'_>],
        window: &Window,
    ) -> Vec<(gpui::Path<Pixels>, Option<Bounds<Pixels>>)> {
        if self.only_moving {
            return Vec::new();
        }
        let selected: Vec<_> = screen
            .selection
            .iter()
            .filter(|span| span.row < visible_rows && span.start < visible_cols)
            .map(|span| SelectedSpan {
                end: span.end.min(visible_cols),
                ..*span
            })
            .collect();
        let shapes = |spans: &[SelectedSpan], bounds: Bounds<Pixels>| {
            crate::selection::shapes(
                spans,
                bounds,
                self.metrics,
                self.style.selection_radius,
                |length| window.pixel_snap(length),
            )
        };
        if self.moving.is_empty() && slides.iter().all(|slide| slide.offset == px(0.0)) {
            let whole = shapes(&selected, bounds).into_iter();
            return whole.map(|shape| (shape, None)).collect();
        }
        // Rows moving apart: each row's part on its own, where it is drawn.
        selected
            .iter()
            .flat_map(|span| {
                let (shift, _, clip) = self.row_drawn(span.row, slides);
                let mut moved = bounds;
                moved.origin.y += shift;
                shapes(std::slice::from_ref(span), moved)
                    .into_iter()
                    .map(move |shape| (shape, clip))
            })
            .collect()
    }

    /// The text being composed, laid out from the cursor on, and the cell
    /// for the IME to put its candidates by: where its last row starts, so
    /// that they cover none of it.
    fn lay_composing(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        (cols, rows): (u16, u16),
        window: &Window,
        cx: &App,
    ) -> Option<(PaintedComposing, Bounds<Pixels>)> {
        let input = self.input.as_ref()?;
        let at = screen
            .cursor_cell
            .filter(|(col, row)| *col < cols && *row < rows)?;
        let composed = Composed::lay(input.pane.read(cx).composing(), at, cols, rows)?;
        let metrics = self.metrics;
        let last = composed.rows.last()?;
        let caret = span_quad(bounds, metrics, last.row, last.start, last.start + 1);
        let cursor = bar_quad(
            span_quad(bounds, metrics, last.row, last.end, last.end),
            self.style.font_size,
            |length| window.pixel_snap(length),
        );
        let color = hsla(screen.foreground);
        let laid = composed.rows.into_iter().map(|row| {
            let quad = span_quad(bounds, metrics, row.row, row.start, row.end);
            let run = TextRun {
                len: row.text.len(),
                font: build_font(self.style.font_family.clone(), FontWeight::NORMAL, false),
                color,
                background_color: None,
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(color),
                    wavy: false,
                }),
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                row.text.into(),
                self.style.font_size,
                &[run],
                None,
            );
            let origin = quad.origin;
            let row = ShapedRow {
                line,
                origin,
                clip: None,
            };
            (quad, row)
        });
        let composing = PaintedComposing {
            rows: laid.collect(),
            background: hsla(screen.background),
            cursor: (cursor, hsla(screen.cursor_color)),
        };
        Some((composing, caret))
    }

    /// Convert a window-relative position into a grid cell.
    ///
    /// Mouse reporting and text selection both need this; neither should
    /// re-derive it from the metrics.
    pub fn cell_at(
        bounds: Bounds<Pixels>,
        metrics: CellMetrics,
        position: Point<Pixels>,
    ) -> Option<(u16, u16)> {
        let local = bounds.localize(&position)?;
        if local.x < px(0.0) || local.y < px(0.0) {
            return None;
        }
        let col = (local.x / metrics.advance).floor() as i64;
        let row = (local.y / metrics.line_height).floor() as i64;
        if col < 0 || row < 0 {
            return None;
        }
        Some((col as u16, row as u16))
    }
}

impl IntoElement for TerminalElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = Style;
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        // A stable id, so the image cache (see `crate::images`) can live in
        // element state. The name only has to be unique among its siblings.
        Some(ElementId::Name("terminal-grid".into()))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        // The terminal fills whatever space its parent gives it; the parent owns
        // the sizing decision.
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style.clone(), [], cx), style)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _style: &mut Style,
        window: &mut Window,
        cx: &mut App,
    ) -> PrepaintState {
        self.end_composing_unless_focused(window, cx);

        // Held only for this pass; the pane writes the screen between frames, so
        // there is no contention on the UI thread.
        let screen = self.screen.lock().unwrap_or_else(|err| err.into_inner());
        let visible = visible_grid(bounds, self.metrics, &screen);
        // Everything is laid out from the grid's top left corner, moved up
        // by the offset.
        let shift = blocks::scrolled_by(self.offset, self.metrics, &screen);
        let grid = Bounds::new(point(bounds.origin.x, bounds.origin.y - shift), bounds.size);
        let drawn = drawn_rows(bounds, self.metrics, shift, &screen);

        let slides = self.slides(grid, &screen, |length| window.pixel_snap(length));
        let slides = slides.as_slice();
        let (backgrounds, lines) = self.lay_rows(grid, &screen, visible.0, drawn, slides, window);
        let cursor = self.lay_cursor(grid, &screen, visible, slides, window);
        let (composing, caret) = match self.lay_composing(grid, &screen, visible, window, cx) {
            Some((composing, caret)) => (Some(composing), Some(caret)),
            None => (None, self.caret(grid, &screen, visible)),
        };
        let selection = self.lay_selection(grid, &screen, visible, slides, window);

        // Kitty graphics. The upload is the expensive part, so it is cached in
        // element state across frames and rebuilt only when the emulator's
        // content stamp changes. Placements are already sorted by z, so drawing
        // them in this order gives the right layering.
        let images = if self.only_moving {
            Vec::new()
        } else {
            images::upload(grid, self.metrics, &screen, _id, window)
                .into_iter()
                .map(|(placement, mut quad, texture)| {
                    let mut clip = bounds;
                    if let Some((first, end)) = placement.clip {
                        let line = self.metrics.line_height;
                        let rows = Bounds::new(
                            point(grid.left(), grid.top() + line * f32::from(first)),
                            size(grid.size.width, line * f32::from(end - first)),
                        );
                        clip = clip.intersect(&cut_at(rows, |length| window.pixel_snap(length)));
                        // The part in a scrolled output goes with its rows.
                        if let Some(slide) = slides
                            .iter()
                            .find(|slide| slide.rows.contains(&i32::from(first)))
                        {
                            quad.origin.y -= slide.offset;
                        }
                    }
                    PaintedImage {
                        quad,
                        clip,
                        texture,
                    }
                })
                .collect()
        };

        PrepaintState {
            background: hsla(screen.background),
            frames: self.lay_frames(grid, &screen),
            runs: self.lay_runs(grid, &screen, window),
            fades: self.lay_fades(bounds, grid, &screen),
            bars: self.lay_bars(grid, &screen),
            lane_bar: self.lay_lane_bar(bounds, &screen),
            pinned: self.lay_pinned(bounds, grid, &screen, visible.0, window),
            backgrounds,
            selection,
            lines,
            cursor,
            caret,
            composing,
            images,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _style: &mut Style,
        prepaint: &mut PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Painted first and covering the whole element, so the strip left over
        // when the width is not an exact number of cells still looks right.
        if !self.only_moving {
            window.paint_quad(fill(bounds, prepaint.background));
        }

        // The frames reach past the text on both sides.
        let across = Some(gpui::ContentMask {
            bounds: blocks::across(bounds)
                .dilate(px(1.0))
                .intersect(&Bounds::from_corners(
                    point(px(f32::MIN), bounds.top()),
                    point(px(f32::MAX), bounds.bottom()),
                )),
        });
        if let Some(bar) = prepaint.lane_bar.take() {
            window.paint_quad(bar);
        }
        window.with_content_mask(across, |window| {
            for frame in prepaint.frames.drain(..) {
                window.paint_quad(frame);
            }
            for run in prepaint.runs.drain(..) {
                window.paint_quad(run.inside);
                window.paint_quad(run.outside);
                for dot in run.dots {
                    window.paint_quad(dot);
                }
                run.line.paint(self.metrics, window, cx);
            }
        });

        // Clipped to the element: with smooth scrolling, the top row and the
        // row below the view stick out past its top and bottom edges. And to
        // what is below the command kept at the top: gpui orders a line of text
        // by the line's own bounds, so the part of a glyph that sticks out
        // above them would be drawn over the command's row.
        let mut mask = gpui::ContentMask { bounds };
        if let Some(pinned) = &prepaint.pinned {
            let below = Bounds::from_corners(
                point(bounds.left(), pinned.quad.bottom()),
                bounds.bottom_right(),
            );
            mask.bounds = cut_at(below, |length| window.pixel_snap(length)).intersect(&bounds);
        }
        let mask = Some(mask);
        window.with_content_mask(mask, |window| {
            for (quad, color) in prepaint.backgrounds.drain(..) {
                window.paint_quad(fill(quad, color));
            }

            // Over the backgrounds, so that it is seen on one a program set,
            // and under the text, which keeps its own color.
            for (shape, clip) in prepaint.selection.drain(..) {
                let clip = clip.map(|bounds| gpui::ContentMask { bounds });
                window.with_content_mask(clip, |window| {
                    window.paint_path(shape, self.style.selection);
                });
            }

            for row in prepaint.lines.drain(..) {
                row.paint(self.metrics, window, cx);
            }
        });

        // Images last: they are above-text placements, and the below-text case
        // (z < 0) is rare enough that the one ordering keeps the paintable
        // simple — text under an image is what `icat` produces.
        //
        // Clipped to the element: a placement whose top has scrolled off is
        // drawn at its true (possibly negative) origin, so the visible part stays
        // aligned with the text; anything past the pane edge is masked away
        // rather than shrinking the image to the visible slice.
        for PaintedImage {
            quad,
            clip,
            texture,
        } in prepaint.images.drain(..)
        {
            let mask = Some(gpui::ContentMask { bounds: clip });
            window.with_content_mask(mask, |window| {
                // `bounds` and `image_bounds` are both `quad`: gpui-pre's
                // `paint_image` takes the source rectangle as `bounds` (the part
                // of the image to draw) and the destination as `image_bounds`.
                // Source = destination means "the whole image, here", which is
                // what the crates.io `gpui` 0.2.2 call meant; the content mask
                // still trims a placement that hangs past the pane.
                if let Err(err) =
                    window.paint_image(quad, quad, gpui::Corners::all(px(0.0)), texture, 0, false)
                {
                    log::warn!("failed to paint terminal image: {err}");
                }
            });
        }

        let caret = prepaint.caret;
        // Only the focused pane's cursor blinks, and only in the active
        // window: anywhere else it stays, and no timer runs.
        let blinking = prepaint.cursor.as_ref().and_then(|cursor| cursor.blinking);
        let drawn = self.input.as_ref().is_none_or(|input| {
            let focused = input.focus.is_focused(window) && window.is_window_active();
            input.pane.update(cx, |pane, cx| {
                pane.draws_cursor(blinking.filter(|_| focused), cx)
            })
        });
        window.with_content_mask(mask, |window| {
            if let Some(composing) = prepaint.composing.take() {
                for (quad, row) in composing.rows {
                    window.paint_quad(fill(quad, composing.background));
                    row.paint(self.metrics, window, cx);
                }
                let (quad, color) = composing.cursor;
                window.paint_quad(fill(quad, color));
            } else if let Some(cursor) = prepaint.cursor.take().filter(|_| drawn) {
                window.paint_quad(fill(cursor.quad, cursor.color));
            }
        });

        window.with_content_mask(across, |window| {
            for fade in prepaint.fades.drain(..) {
                window.paint_quad(fade);
            }
            for bar in prepaint.bars.drain(..) {
                window.paint_quad(bar);
            }
            if let Some(pinned) = prepaint.pinned.take() {
                window.paint_quad(fill(pinned.quad, pinned.fill));
                for (quad, color) in pinned.backgrounds {
                    window.paint_quad(fill(quad, color));
                }
                for line in pinned.lines {
                    line.paint(self.metrics, window, cx);
                }
            }
        });

        // Registering here is what turns text input on: gpui routes IME commits
        // and typed characters to whatever the frame's input handler is, and the
        // handler it holds is the one the last paint set. Without this the window
        // never asks the input method for anything, which is why typing Japanese
        // did nothing.
        if let Some(input) = self.input.clone() {
            crate::input_handler::handle_ime(window, &input.focus, input.pane.clone(), bounds, cx);

            // The IME's candidate window is anchored to the caret, and the caret's
            // cell was computed in prepaint — this is the only place that has it.
            // Recording it on the pane lets `bounds_for_range` answer between
            // paints, when the platform asks.
            let moved = input.pane.update(cx, |pane, _| {
                let moved = pane.ime_caret() != caret;
                pane.set_ime_caret(caret);
                moved
            });

            // The platform only pushes the caret rectangle when the IME is
            // enabled or when there is composing text — a plain cursor move does
            // not tell it anything, so the mode indicator keeps pointing at
            // wherever the caret was when input was last started. This is the
            // window's own "the caret moved" signal; without it the position
            // freezes until the next IME session.
            if moved {
                window.invalidate_character_coordinates();
            }
        }
    }
}

/// The columns and rows that fit the painted area. The pane resizes the
/// emulator to match, so a short grid here just means fewer rows are drawn
/// until that resize lands.
fn visible_grid(bounds: Bounds<Pixels>, metrics: CellMetrics, screen: &Screen) -> (u16, u16) {
    let rows = ((bounds.size.height / metrics.line_height).floor() as u32)
        .min(u32::from(screen.rows)) as u16;
    let cols =
        ((bounds.size.width / metrics.advance).floor() as u32).min(u32::from(screen.cols)) as u16;
    (cols, rows)
}

/// How many rows are drawn: every one with a part in `bounds` when the view
/// is drawn `shift` higher, the rows below the view included, as far as
/// there are any. Without them the view stops at its last row, leaving the
/// part of a row below it empty.
fn drawn_rows(bounds: Bounds<Pixels>, metrics: CellMetrics, shift: Pixels, screen: &Screen) -> u16 {
    let line_height = metrics.line_height.max(px(1.0));
    let reached = ((bounds.size.height + shift) / line_height).ceil().max(0.0) as usize;
    let rows = usize::from(screen.rows) + screen.below.len();
    reached.min(rows) as u16
}

/// The background a cell will actually paint, taking inverse video into account.
fn painted_background(cell: &Cell, screen: &Screen) -> Option<Rgb8> {
    if cell.attrs.inverse {
        Some(cell.fg.unwrap_or(screen.foreground))
    } else {
        cell.bg
    }
}

fn span_quad(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    row: u16,
    col_start: u16,
    col_end: u16,
) -> Bounds<Pixels> {
    let origin = point(
        bounds.origin.x + metrics.advance * f32::from(col_start),
        bounds.origin.y + metrics.line_height * f32::from(row),
    );
    Bounds::new(
        origin,
        size(
            metrics.advance * f32::from(col_end.saturating_sub(col_start)),
            metrics.line_height,
        ),
    )
}

/// How thick a cursor that is a line is.
fn cursor_thickness(font_size: Pixels, snap: impl Fn(Pixels) -> Pixels) -> Pixels {
    snap((font_size / 8.0).round().max(px(2.0)))
}

/// A cursor that is a line along the left edge of `cells`.
fn bar_quad(
    cells: Bounds<Pixels>,
    font_size: Pixels,
    snap: impl Fn(Pixels) -> Pixels,
) -> Bounds<Pixels> {
    let origin = point(snap(cells.origin.x), cells.origin.y);
    let width = cursor_thickness(font_size, snap);
    Bounds::new(origin, size(width, cells.size.height))
}

/// What the cursor fills. A line is drawn by the whole of a wide character,
/// on whichever of its two columns the cursor is: along its left edge, or
/// under both columns.
///
/// `snap` rounds a length to whole pixels of the display. A line is as thick
/// wherever it is only if its thickness is rounded by itself: gpui rounds
/// each edge, and where the display is scaled by a fraction, two edges as far
/// apart can come out a pixel nearer or further.
fn cursor_quad(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    font_size: Pixels,
    cursor: Cursor,
    screen: &Screen,
    snap: impl Fn(Pixels) -> Pixels,
) -> Bounds<Pixels> {
    let Cursor { col, row, .. } = cursor;
    let is_wide = |col| screen.cell(row, col).is_some_and(|cell| cell.width == 2);
    let (start, end) = match col.checked_sub(1) {
        Some(head) if is_wide(head) => (head, col + 1),
        _ if is_wide(col) => (col, col + 2),
        _ => (col, col + 1),
    };
    let mut quad = span_quad(bounds, metrics, row, start, end);
    match cursor.shape {
        CursorShape::Block => span_quad(bounds, metrics, row, col, col + 1),
        CursorShape::Bar => bar_quad(quad, font_size, snap),
        CursorShape::Underline => {
            let thickness = cursor_thickness(font_size, &snap);
            quad.origin.y = snap(quad.bottom()) - thickness;
            quad.size.height = thickness;
            quad
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rounded outward, as gpui does what drawing is cut off at, the edges
    /// are on the pixels a quad's are rounded to.
    #[test]
    fn what_is_cut_off_ends_where_a_quad_does() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let snap = |length: Pixels| px((f32::from(length) * scale).round() / scale);
            for step in 0..200 {
                let (top, bottom) = (px(step as f32 * 0.37), px(300.0 + step as f32 * 0.73));
                let cut = cut_at(
                    Bounds::from_corners(point(top, top), point(bottom, bottom)),
                    snap,
                );
                let pixel = |length: Pixels| (f32::from(length) * scale).round();
                assert_eq!((f32::from(cut.top()) * scale).floor(), pixel(top));
                assert_eq!((f32::from(cut.bottom()) * scale).ceil(), pixel(bottom));
            }
        }
    }

    /// A row of an output of which only some is shown is cut off at the
    /// output's edges, scrolled or not, and no other row is cut off.
    #[test]
    fn rows_are_cut_off_at_their_outputs_edges() {
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(20.0),
        };
        let mut screen = Screen::new(10, 5);
        screen.windows = vec![OutputWindow {
            output: 7,
            top: 1,
            rows: 3,
            above: 4,
            below: 2,
            next: Vec::new(),
        }];
        let grid = Bounds::new(point(px(0.0), px(0.0)), size(px(80.0), px(100.0)));
        let shared = Arc::new(Mutex::new(screen.clone()));
        let element = TerminalElement::new(shared, TerminalStyle::default(), metrics);
        let drawn = |element: &TerminalElement, row| {
            let slides = element.slides(grid, &screen, |length| length);
            let (shift, _, clip) = element.row_drawn(row, &slides);
            let clip = clip.map(|clip| {
                (
                    f32::from(clip.top()).floor(),
                    f32::from(clip.bottom()).ceil(),
                )
            });
            (f32::from(shift), clip)
        };
        let edges = Some((20.0, 80.0));
        assert_eq!(drawn(&element, 0), (0.0, None));
        assert_eq!(drawn(&element, 1), (0.0, edges));
        assert_eq!(drawn(&element, 3), (0.0, edges));
        assert_eq!(drawn(&element, 4), (0.0, None));
        let element = element.with_output_offset(7, px(5.0));
        assert_eq!(drawn(&element, 1), (-5.0, edges));
    }

    /// A pane five and a half rows high shows part of a sixth row, and of
    /// a seventh once the view is drawn higher by more than half a row;
    /// but no row past the end.
    #[test]
    fn every_row_with_a_part_in_the_pane_is_drawn() {
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(20.0),
        };
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(80.0), px(110.0)));
        let mut screen = Screen::new(10, 5);
        assert_eq!(
            drawn_rows(bounds, metrics, px(0.0), &screen),
            5,
            "no rows below"
        );
        screen.below = vec![Vec::new(), Vec::new()];
        assert_eq!(drawn_rows(bounds, metrics, px(0.0), &screen), 6);
        assert_eq!(drawn_rows(bounds, metrics, px(10.0), &screen), 6);
        assert_eq!(drawn_rows(bounds, metrics, px(11.0), &screen), 7);
        screen.below.pop();
        assert_eq!(drawn_rows(bounds, metrics, px(11.0), &screen), 6);
    }

    /// What a cursor of `shape` fills in a column of the row `あa`: its
    /// left edge, its right edge and its top.
    fn filled(shape: CursorShape, col: u16) -> (f32, f32, f32) {
        let mut screen = Screen::new(3, 1);
        for (cell, (text, width)) in screen.cells.iter_mut().zip([("あ", 2), ("", 0), ("a", 1)]) {
            cell.text = text.into();
            cell.width = width;
        }
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(18.0),
        };
        let cursor = Cursor {
            col,
            row: 0,
            shape,
            blinking: false,
        };
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(24.0), px(18.0)));
        let quad = cursor_quad(bounds, metrics, px(13.0), cursor, &screen, |length| length);
        assert_eq!(quad.bottom(), px(18.0), "down to the bottom of the cell");
        (quad.left().into(), quad.right().into(), quad.top().into())
    }

    #[test]
    fn a_cursor_is_drawn_in_its_shape() {
        assert_eq!(filled(CursorShape::Block, 2), (16.0, 24.0, 0.0));
        assert_eq!(filled(CursorShape::Bar, 2), (16.0, 18.0, 0.0));
        assert_eq!(filled(CursorShape::Underline, 2), (16.0, 24.0, 16.0));
    }

    /// A line through the middle of a wide character would read as being
    /// between two.
    #[test]
    fn a_line_cursor_is_drawn_by_the_whole_of_a_wide_character() {
        for col in [0, 1] {
            assert_eq!(filled(CursorShape::Bar, col), (0.0, 2.0, 0.0));
            assert_eq!(filled(CursorShape::Underline, col), (0.0, 16.0, 16.0));
        }
    }

    /// On a display scaled by a fraction, 2 px is not a whole number of its
    /// pixels, and nor is where a cell starts.
    #[test]
    fn a_line_cursor_is_as_thick_wherever_it_is() {
        let screen = Screen::new(40, 40);
        let metrics = CellMetrics {
            advance: px(7.8),
            line_height: px(18.2),
        };
        let bounds = Bounds::new(point(px(6.0), px(30.3)), size(px(400.0), px(800.0)));
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            // As gpui rounds each edge of what it fills.
            let device = |length: Pixels| (f32::from(length) * scale).round();
            let snap = |length| px(device(length) / scale);
            let expected = device(px(2.0));
            for at in 0..40 {
                let quad = |shape| {
                    let cursor = Cursor {
                        col: at,
                        row: at,
                        shape,
                        blinking: false,
                    };
                    cursor_quad(bounds, metrics, px(13.0), cursor, &screen, snap)
                };
                let bar = quad(CursorShape::Bar);
                let width = device(bar.right()) - device(bar.left());
                assert_eq!(width, expected, "bar {at}, {scale}");
                let line = quad(CursorShape::Underline);
                let height = device(line.bottom()) - device(line.top());
                assert_eq!(height, expected, "underline {at}, {scale}");
            }
        }
    }
}
