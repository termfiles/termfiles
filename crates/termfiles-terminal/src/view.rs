//! The GPUI element that paints a terminal snapshot.
//!
//! This module is the only one in the crate that draws. It reads [`Screen`] and
//! nothing else — not the emulator, not the PTY — so the cost of a frame is
//! exactly "one shaped line per visible row, plus one background quad per run of
//! non-default backgrounds".

use std::sync::{Arc, Mutex};

use gpui::{
    App, Bounds, Element, ElementId, Font, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, Pixels, Point, Rgba, SharedString, Style, StrikethroughStyle, TextRun,
    UnderlineStyle, Window, fill, point, px, relative, size,
};

use crate::metrics::{CellMetrics, TerminalStyle, build_font};
use crate::screen::{Attrs, Cell, Rgb8, Screen};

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

    fn push(&mut self, cell: &Cell, screen: &Screen) {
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
            underline: attrs.underline.then(|| UnderlineStyle {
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
    lines: Vec<ShapedRow>,
    cursor: Option<(Bounds<Pixels>, Hsla)>,
}

struct ShapedRow {
    line: gpui::ShapedLine,
    origin: Point<Pixels>,
}

/// Paints a [`Screen`] snapshot.
pub struct TerminalElement {
    screen: Arc<Mutex<Screen>>,
    style: TerminalStyle,
    metrics: CellMetrics,
    /// The pane to route text input to. `None` for a pane with no entity (a
    /// standalone element), which simply gets no IME.
    input: Option<InputTarget>,
}

/// What [`handle_ime`] needs: the pane entity and the focus handle whose
/// focusing turns text input on.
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
        }
    }

    /// Offer the window's text input (IME included) to `pane` while `focus`
    /// holds focus.
    pub fn with_input(mut self, pane: gpui::Entity<crate::pane::TerminalPane>, focus: gpui::FocusHandle) -> Self {
        self.input = Some(InputTarget { pane, focus });
        self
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
        None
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
        _cx: &mut App,
    ) -> PrepaintState {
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
                runs.push(cell, &screen);

                // One quad per run of identical backgrounds, not one per cell.
                let key = effective_bg(cell, &screen).map(Rgb8::to_hex);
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
            let quad = span_quad(bounds, metrics, cursor.row, cursor.col, cursor.col + 1);
            // A blinking cursor is deliberately painted solid: the painter has no
            // clock, and a one-frame blink looks worse than a steady block.
            // TODO: drive `cursor.blinking` from a timer once the pane has one.
            Some((quad, hsla(screen.cursor_color)))
        });

        PrepaintState {
            background: hsla(screen.background),
            backgrounds,
            lines,
            cursor,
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

        for row in prepaint.lines.drain(..) {
            if let Err(err) = row.line.paint(row.origin, self.metrics.line_height, window, cx) {
                log::warn!("failed to paint terminal row: {err}");
            }
        }

        let caret = prepaint.cursor.as_ref().map(|(quad, _)| *quad);
        if let Some((quad, color)) = prepaint.cursor.take() {
            window.paint_quad(fill(quad, color));
        }

        // Registering here is what turns text input on: gpui routes IME commits
        // and typed characters to whatever the frame's input handler is, and the
        // handler it holds is the one the last paint set. Without this the window
        // never asks the input method for anything, which is why typing Japanese
        // did nothing.
        if let Some(input) = self.input.clone() {
            crate::input_handler::handle_ime(window, &input.focus, input.pane.clone(), bounds, cx);

            // The IME's candidate window is anchored to the caret, and the caret
            // quad was computed in prepaint — this is the only place that has it.
            // Recording it on the pane lets `bounds_for_range` answer between
            // paints, when the platform asks.
            let moved = input
                .pane
                .update(cx, |pane, _| {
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
fn effective_bg(cell: &Cell, screen: &Screen) -> Option<Rgb8> {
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
