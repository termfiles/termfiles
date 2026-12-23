//! The rows of the grid: their text, shaped in runs of one style, the
//! backgrounds behind it, what is found in it, and the selection. With them, where a row is drawn
//! while it scrolls or moves, and what it is cut off at.

use gpui::{
    App, Bounds, Font, FontWeight, Hsla, PaintQuad, Pixels, Point, StrikethroughStyle, TextAlign,
    TextRun, UnderlineStyle, Window, fill, point, px,
};
use termfiles_terminal_protocol::{Attrs, Cell, Frame, Rgb8, Screen, SelectedSpan};

use super::{TerminalElement, hsla, span_quad};
use crate::blocks;
use crate::metrics::{CellMetrics, TerminalStyle, build_font};

/// The corners of what is drawn under something found, which may be a single
/// narrow character.
const FOUND_RADIUS: Pixels = px(2.0);

/// Accumulates one run per styling change while a row is scanned, so a row of
/// plain text shapes as a single run.
pub(super) struct RunBuilder {
    runs: Vec<TextRun>,
    font_normal: Font,
    font_bold: Font,
    font_italic: Font,
    font_bold_italic: Font,
}

impl RunBuilder {
    pub(super) fn new(style: &TerminalStyle) -> Self {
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

/// A row to lay out.
pub(super) struct RowToLay<'a> {
    /// Where it is, in rows from the top of the view.
    pub(super) at: i32,
    /// Its row in the view, if it is one, for the link to underline.
    pub(super) row: Option<u16>,
    pub(super) cells: &'a [Cell],
    /// How far it is drawn from its place, and how opaque.
    pub(super) shift: Pixels,
    pub(super) alpha: f32,
    pub(super) clip: Option<Bounds<Pixels>>,
}

/// The rows of an output of which only some is shown: cut off at its edges,
/// and drawn higher when it is scrolled on its own, part of a row further.
///
/// Also when it is not: a glyph can be taller than its row, as a font's lines
/// for tables are to meet the next row's, and would stick out of the edge, past
/// what fades the row out.
pub(super) struct Slide<'a> {
    pub(super) rows: std::ops::Range<i32>,
    pub(super) offset: Pixels,
    pub(super) clip: Bounds<Pixels>,
    pub(super) next: &'a [Cell],
}

pub(super) struct ShapedRow {
    pub(super) line: gpui::ShapedLine,
    pub(super) origin: Point<Pixels>,
    pub(super) clip: Option<Bounds<Pixels>>,
}

impl ShapedRow {
    pub(super) fn paint(&self, metrics: CellMetrics, window: &mut Window, cx: &mut App) {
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
pub(super) fn cut_at(bounds: Bounds<Pixels>, snap: impl Fn(Pixels) -> Pixels) -> Bounds<Pixels> {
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

impl TerminalElement {
    /// The outputs in view of which only some is shown. While rows move, their
    /// edges go with their first row and their last. `snap` is
    /// [`Window::pixel_snap`].
    pub(super) fn slides<'a>(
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
    pub(super) fn row_drawn(
        &self,
        row: u16,
        slides: &[Slide<'_>],
    ) -> (Pixels, f32, Option<Bounds<Pixels>>) {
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
    pub(super) fn lay_rows(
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
    pub(super) fn lay_row(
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

    /// What is drawn under what a search has found, and what each is cut off at.
    pub(super) fn lay_matches(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
        (visible_cols, visible_rows): (u16, u16),
        slides: &[Slide<'_>],
        window: &Window,
    ) -> Vec<(PaintQuad, Option<Bounds<Pixels>>)> {
        if self.only_moving {
            return Vec::new();
        }
        let in_view = screen
            .matches
            .iter()
            .filter(|found| found.row < visible_rows && found.start < visible_cols);
        in_view
            .map(|found| {
                let (shift, _, clip) = self.row_drawn(found.row, slides);
                let corner = |col: u16, row: u16| {
                    point(
                        window.pixel_snap(bounds.left() + self.metrics.advance * f32::from(col)),
                        window.pixel_snap(
                            bounds.top() + shift + self.metrics.line_height * f32::from(row),
                        ),
                    )
                };
                let cells = Bounds::from_corners(
                    corner(found.start, found.row),
                    corner(found.end.min(visible_cols), found.row + 1),
                );
                let color = if found.is_current {
                    self.style.found_current
                } else {
                    self.style.found
                };
                (fill(cells, color).corner_radii(FOUND_RADIUS), clip)
            })
            .collect()
    }

    /// The selection's shapes, cut to the visible grid.
    pub(super) fn lay_selection(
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
}

/// The background a cell will actually paint, taking inverse video into account.
fn painted_background(cell: &Cell, screen: &Screen) -> Option<Rgb8> {
    if cell.attrs.inverse {
        Some(cell.fg.unwrap_or(screen.foreground))
    } else {
        cell.bg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use gpui::size;
    use termfiles_terminal_protocol::OutputWindow;

    use crate::metrics::TerminalStyle;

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
}
