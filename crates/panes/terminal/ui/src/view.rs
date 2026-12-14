//! The GPUI element that paints a terminal snapshot.
//!
//! This module is the only one in the crate that draws. It reads [`Screen`] and
//! nothing else — not the emulator, not the PTY — so the cost of a frame is
//! exactly "one shaped line per visible row, plus one background quad per run of
//! non-default backgrounds".

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, Bounds, Element, ElementId, Font, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, Pixels, Point, Rgba, SharedString, StrikethroughStyle, Style, TextAlign,
    TextRun, UnderlineStyle, Window, fill, point, px, relative, size,
};

use crate::composing::Composed;
use crate::metrics::{CellMetrics, TerminalStyle, build_font};
use termfiles_terminal_protocol::{
    Attrs, Cell, Cursor, CursorShape, HyperlinkSpan, PixelFormat, Rgb8, Screen, SelectedSpan,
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
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    selection: Vec<gpui::Path<Pixels>>,
    lines: Vec<ShapedRow>,
    cursor: Option<PaintedCursor>,
    /// The cell the IME puts its candidates by, whatever the cursor's
    /// shape, and even if it is hidden.
    caret: Option<Bounds<Pixels>>,
    composing: Option<PaintedComposing>,
    /// Images to draw, in draw order, with the grid quad each one covers.
    images: Vec<(Bounds<Pixels>, Arc<gpui::RenderImage>)>,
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
}

impl ShapedRow {
    fn paint(&self, metrics: CellMetrics, window: &mut Window, cx: &mut App) {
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
        }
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

    /// Underline these cells: the link the pointer is on.
    pub fn with_hyperlink(mut self, spans: Vec<HyperlinkSpan>) -> Self {
        self.hyperlink = spans;
        self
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
            (quad, ShapedRow { line, origin })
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

    /// Turn the snapshot's Kitty graphics images into paintable textures.
    ///
    /// Uploading is the expensive half (a full-window preview is megabytes), and
    /// the snapshot re-copies the pixels every dirty frame, so the textures are
    /// cached in element state and rebuilt only when libghostty's per-image
    /// generation stamp says the pixels changed. Placement geometry, by
    /// contrast, is cheap and moves on every scroll, so it is recomputed against
    /// the cache each frame.
    ///
    /// `global_id` is required for element state; a standalone element (no id)
    /// simply re-uploads, which keeps this usable outside a window's tree.
    fn upload_images(
        &self,
        bounds: Bounds<Pixels>,
        metrics: CellMetrics,
        screen: &Screen,
        global_id: Option<&GlobalElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> Vec<(Bounds<Pixels>, Arc<gpui::RenderImage>)> {
        if screen.images.is_empty() {
            // Drop the cache with the images: a pane that cleared its graphics
            // must not keep the textures alive.
            if let Some(global_id) = global_id {
                window.with_element_state::<ImageCache, _>(global_id, |_, _| {
                    ((), ImageCache::default())
                });
            }
            return Vec::new();
        }

        let textures = move |cache: &mut ImageCache| {
            cache.sync(&screen.images);
            screen
                .placements
                .iter()
                .filter_map(|placement| {
                    let texture = cache.textures.get(&placement.image)?.clone();
                    Some((image_quad(bounds, metrics, placement), texture))
                })
                .collect()
        };

        match global_id {
            Some(global_id) => window.with_element_state::<ImageCache, _>(global_id, |cache, _| {
                let mut cache = cache.unwrap_or_default();
                let images = textures(&mut cache);
                (images, cache)
            }),
            None => textures(&mut ImageCache::default()),
        }
    }
}

/// Uploaded textures, kept across frames so a static image uploads once.
#[derive(Default)]
struct ImageCache {
    /// Keyed by image id; the value is the generation the texture was built
    /// from, so a retransmitted image (same id, new pixels) is re-uploaded.
    generations: std::collections::HashMap<u32, u64>,
    textures: std::collections::HashMap<u32, Arc<gpui::RenderImage>>,
}

impl ImageCache {
    /// Bring the textures in line with `images`, uploading only what changed.
    fn sync(&mut self, images: &[termfiles_terminal_protocol::Image]) {
        self.textures
            .retain(|id, _| images.iter().any(|image| image.id == *id));
        self.generations
            .retain(|id, _| self.textures.contains_key(id));

        for image in images {
            if self.generations.get(&image.id) == Some(&image.generation) {
                continue;
            }
            self.textures
                .insert(image.id, Arc::new(render_image(image)));
            self.generations.insert(image.id, image.generation);
        }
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
        // A stable id, so the image cache below can live in element state. The
        // name only has to be unique among its siblings.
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
        // An input method does not say that it has given up what was being
        // composed when the pane or the window loses focus.
        if let Some(input) = &self.input
            && !(input.focus.is_focused(window) && window.is_window_active())
        {
            input.pane.update(cx, |pane, cx| pane.set_composing("", cx));
        }

        // Held only for this pass; the pane writes the screen between frames, so
        // there is no contention on the UI thread.
        let screen = self.screen.lock().unwrap_or_else(|err| err.into_inner());
        let metrics = self.metrics;
        let text_system = window.text_system().clone();

        // Rows and columns that fit the painted area. The pane resizes the
        // emulator to match, so a short grid here just means fewer rows are drawn
        // until that resize lands.
        let visible_rows = ((bounds.size.height / metrics.line_height).floor() as u32)
            .min(u32::from(screen.rows)) as u16;
        let visible_cols = ((bounds.size.width / metrics.advance).floor() as u32)
            .min(u32::from(screen.cols)) as u16;

        let mut backgrounds = Vec::new();
        let mut lines = Vec::with_capacity(visible_rows as usize);
        let mut runs = RunBuilder::new(&self.style);
        let mut line_text = String::with_capacity(visible_cols as usize * 2);

        for row in 0..visible_rows {
            runs.clear();
            line_text.clear();
            let row_cells = screen.row(row);
            // Background span being accumulated in this row.
            let mut span: Option<(u16, u32)> = None;

            for col in 0..visible_cols {
                let Some(cell) = row_cells.get(col as usize) else {
                    break;
                };
                // A wide glyph is one grapheme spanning two columns; its trailing
                // spacer cell must contribute neither text nor a column.
                if cell.is_wide_spacer() {
                    continue;
                }
                line_text.push_str(cell.text_or_space());
                let linked = self.hyperlink.iter().any(|span| span.contains(row, col));
                runs.push(cell, linked, &screen);

                // One quad per run of identical backgrounds, not one per cell.
                let key = painted_background(cell, &screen).map(Rgb8::to_hex);
                match (span, key) {
                    (None, Some(key)) => span = Some((col, key)),
                    (Some((start, key)), next) if next != Some(key) => {
                        backgrounds.push(background_quad(bounds, metrics, row, start, col, key));
                        span = next.map(|next| (col, next));
                    }
                    _ => {}
                }
            }

            if let Some((start, key)) = span {
                backgrounds.push(background_quad(
                    bounds,
                    metrics,
                    row,
                    start,
                    visible_cols,
                    key,
                ));
            }

            if line_text.is_empty() {
                continue;
            }
            lines.push(ShapedRow {
                line: text_system.shape_line(
                    // `new` copies; `from` would need a `&'static str` and the
                    // row buffer is reused for the next row.
                    SharedString::new(line_text.as_str()),
                    self.style.font_size,
                    &runs.runs,
                    None,
                ),
                origin: point(
                    bounds.origin.x,
                    bounds.origin.y + metrics.line_height * f32::from(row),
                ),
            });
        }

        let cursor = screen.cursor.and_then(|cursor| {
            if cursor.row >= visible_rows || cursor.col >= visible_cols {
                return None;
            }
            Some(PaintedCursor {
                quad: cursor_quad(
                    bounds,
                    metrics,
                    self.style.font_size,
                    cursor,
                    &screen,
                    |length| window.pixel_snap(length),
                ),
                color: hsla(screen.cursor_color),
                blinking: (cursor.blinking && !self.style.cursor_blink.is_zero())
                    .then_some(((cursor.col, cursor.row), self.style.cursor_blink)),
            })
        });

        let visible = (visible_cols, visible_rows);
        let (composing, caret) = match self.lay_composing(bounds, &screen, visible, window, cx) {
            Some((composing, caret)) => (Some(composing), Some(caret)),
            None => {
                let cell = screen
                    .cursor_cell
                    .filter(|(col, row)| *col < visible_cols && *row < visible_rows);
                let quad = |(col, row)| span_quad(bounds, metrics, row, col, col + 1);
                (None, cell.map(quad))
            }
        };

        let selected: Vec<_> = screen
            .selection
            .iter()
            .filter(|span| span.row < visible_rows && span.start < visible_cols)
            .map(|span| SelectedSpan {
                end: span.end.min(visible_cols),
                ..*span
            })
            .collect();
        let selection = crate::selection::shapes(
            &selected,
            bounds,
            metrics,
            self.style.selection_radius,
            |length| window.pixel_snap(length),
        );

        // Kitty graphics. The upload is the expensive part, so it is cached in
        // element state across frames and rebuilt only when the emulator's
        // content stamp changes. Placements are already sorted by z, so drawing
        // them in this order gives the right layering.
        let images = self.upload_images(bounds, metrics, &screen, _id, window, cx);

        PrepaintState {
            background: hsla(screen.background),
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
        window.paint_quad(fill(bounds, prepaint.background));

        for (quad, color) in prepaint.backgrounds.drain(..) {
            window.paint_quad(fill(quad, color));
        }

        // Over the backgrounds, so that it is seen on one a program set, and
        // under the text, which keeps its own color.
        for shape in prepaint.selection.drain(..) {
            window.paint_path(shape, self.style.selection);
        }

        for row in prepaint.lines.drain(..) {
            row.paint(self.metrics, window, cx);
        }

        // Images last: they are above-text placements, and the below-text case
        // (z < 0) is rare enough that the one ordering keeps the paintable
        // simple — text under an image is what `icat` produces.
        //
        // Clipped to the element: a placement whose top has scrolled off is
        // drawn at its true (possibly negative) origin, so the visible part stays
        // aligned with the text; anything past the pane edge is masked away
        // rather than shrinking the image to the visible slice.
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for (quad, image) in prepaint.images.drain(..) {
                // `bounds` and `image_bounds` are both `quad`: gpui-pre's
                // `paint_image` takes the source rectangle as `bounds` (the part
                // of the image to draw) and the destination as `image_bounds`.
                // Source = destination means "the whole image, here", which is
                // what the crates.io `gpui` 0.2.2 call meant; the content mask
                // still trims a placement that hangs past the pane.
                if let Err(err) =
                    window.paint_image(quad, quad, gpui::Corners::all(px(0.0)), image, 0, false)
                {
                    log::warn!("failed to paint terminal image: {err}");
                }
            }
        });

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

fn background_quad(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    row: u16,
    col_start: u16,
    col_end: u16,
    color: u32,
) -> (Bounds<Pixels>, Hsla) {
    (
        span_quad(bounds, metrics, row, col_start, col_end),
        gpui::rgb(color).into(),
    )
}

/// The window rectangle a placement covers.
///
/// A straight multiply of the placement's grid origin and size — no viewport
/// clipping here. `col`/`row` can be negative (the image's top scrolled off) and
/// the rectangle is expected to extend past the pane; the painter masks it, which
/// keeps the visible cells aligned with the text instead of rescaling the image
/// into the remainder.
fn image_quad(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    placement: &termfiles_terminal_protocol::Placement,
) -> Bounds<Pixels> {
    Bounds::new(
        point(
            bounds.origin.x + metrics.advance * placement.col as f32,
            bounds.origin.y + metrics.line_height * placement.row as f32,
        ),
        size(
            metrics.advance * placement.cols.max(1) as f32,
            metrics.line_height * placement.rows.max(1) as f32,
        ),
    )
}

/// Build a GPUI texture from a decoded image.
///
/// GPUI samples BGRA (`img.rs` swaps the same two channels when it loads a file),
/// and the pixel data is not always RGBA: libghostty passes a raw `f=24`/`f=32`
/// payload through in the format it arrived in, and `icat` sends an opaque image
/// as raw RGB. So this expands to BGRA rather than assuming four bytes per pixel —
/// feeding a 3-byte format to `ImageBuffer::<Rgba<u8>>` used to panic here.
pub(crate) fn render_image(image: &termfiles_terminal_protocol::Image) -> gpui::RenderImage {
    let pixel_count = image.width as usize * image.height as usize;
    let mut pixels = Vec::with_capacity(pixel_count * 4);

    match image.format {
        PixelFormat::Rgba => {
            // BGRA: swap red and blue, keep alpha.
            for &[red, green, blue, alpha] in image.data.as_chunks::<4>().0 {
                pixels.extend_from_slice(&[blue, green, red, alpha]);
            }
        }
        PixelFormat::Rgb => {
            for &[red, green, blue] in image.data.as_chunks::<3>().0 {
                pixels.extend_from_slice(&[blue, green, red, 0xff]);
            }
        }
        PixelFormat::GrayAlpha => {
            for &[gray, alpha] in image.data.as_chunks::<2>().0 {
                pixels.extend_from_slice(&[gray, gray, gray, alpha]);
            }
        }
        PixelFormat::Gray => {
            for &gray in &image.data {
                pixels.extend_from_slice(&[gray, gray, gray, 0xff]);
            }
        }
    }

    // A short or long buffer would mean the format and the data disagree; pad or
    // truncate so the texture is the size the placement asked for either way.
    pixels.resize(pixel_count * 4, 0);
    pixels.truncate(pixel_count * 4);

    let buffer =
        image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(image.width, image.height, pixels)
            .expect("the buffer is resized to width * height * 4 above");
    // `RenderImage` is a list of frames; every image protocol here is a single
    // still, so the one frame is passed as a one-element array.
    gpui::RenderImage::new([image::Frame::new(buffer)])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three-byte format `icat` sends for an opaque image must come out as
    /// four bytes per pixel, in BGRA order, with opaque alpha.
    ///
    /// This is the regression that reached a real terminal: a raw `f=24` payload
    /// is three bytes per pixel, and the previous renderer fed it straight to
    /// `ImageBuffer::<Rgba<u8>>`, which is a panic, not a wrong colour.
    #[test]
    fn a_raw_rgb_image_is_expanded_to_bgra() {
        // Left pixel red, right pixel white.
        let image = termfiles_terminal_protocol::Image {
            id: 1,
            data: vec![255, 0, 0, 255, 255, 255],
            width: 2,
            height: 1,
            format: PixelFormat::Rgb,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        let size = rendered.size(0);
        assert_eq!((size.width.0, size.height.0), (2, 1));
        assert_eq!(bytes.len(), 2 * 4, "RGBA output is four bytes per pixel");
        // Red becomes (0, 0, 255, 255) in BGRA; white stays white.
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
        assert_eq!(&bytes[4..], &[255, 255, 255, 255]);
    }

    /// Grayscale arrives single-channel and must be replicated to BGRA.
    #[test]
    fn a_gray_image_is_expanded_to_bgra() {
        let image = termfiles_terminal_protocol::Image {
            id: 1,
            data: vec![128, 200],
            width: 2,
            height: 1,
            format: PixelFormat::Gray,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes.len(), 8);
        assert_eq!(&bytes[..4], &[128, 128, 128, 255]);
        assert_eq!(&bytes[4..], &[200, 200, 200, 255]);
    }

    /// RGBA is reordered but its alpha is preserved.
    #[test]
    fn an_rgba_image_is_reordered_to_bgra() {
        let image = termfiles_terminal_protocol::Image {
            id: 1,
            data: vec![10, 20, 30, 40],
            width: 1,
            height: 1,
            format: PixelFormat::Rgba,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes, &[30, 20, 10, 40]);
    }

    /// Whatever the format, the buffer handed to the texture is exactly the size
    /// the placement asked for, so a mismatched payload cannot panic.
    #[test]
    fn a_short_payload_is_padded_to_the_asked_for_size() {
        let image = termfiles_terminal_protocol::Image {
            id: 1,
            // Half a pixel: the format and the data disagree.
            data: vec![1, 2, 3],
            width: 2,
            height: 1,
            format: PixelFormat::Rgb,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes.len(), 8);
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
