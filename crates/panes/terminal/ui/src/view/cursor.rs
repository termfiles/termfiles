//! The cursor in its shape, and the text being composed in an input method,
//! which is drawn in its place.

use std::time::Duration;

use gpui::{
    App, Bounds, FontWeight, Hsla, Pixels, TextRun, UnderlineStyle, Window, point, px, size,
};
use termfiles_terminal_protocol::{Cursor, CursorShape, Screen};

use super::rows::{ShapedRow, Slide};
use super::{TerminalElement, hsla, span_quad};
use crate::composing::Composed;
use crate::metrics::{CellMetrics, build_font};

/// The cursor, laid out.
pub(super) struct PaintedCursor {
    /// What is filled, in its shape.
    pub(super) quad: Bounds<Pixels>,
    pub(super) color: Hsla,
    /// The column and row it is in, and how long its turns are, if it is
    /// one that blinks.
    pub(super) blinking: Option<((u16, u16), Duration)>,
}

/// Text being composed, laid out. It is drawn over the screen, with a cursor
/// of its own at its end in place of the terminal's.
pub(super) struct PaintedComposing {
    pub(super) rows: Vec<(Bounds<Pixels>, ShapedRow)>,
    pub(super) background: Hsla,
    pub(super) cursor: (Bounds<Pixels>, Hsla),
}

impl TerminalElement {
    /// The terminal's cursor, if it is shown and on screen.
    pub(super) fn lay_cursor(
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
    pub(super) fn caret(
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

    /// The text being composed, laid out from the cursor on, and the cell
    /// for the IME to put its candidates by: where its last row starts, so
    /// that they cover none of it.
    pub(super) fn lay_composing(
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
