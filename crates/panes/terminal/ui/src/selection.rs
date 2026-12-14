//! The shape a selection is drawn in: one for all of it that hangs together,
//! over as many rows as it has, with its corners rounded.

use gpui::{Bounds, Path, PathBuilder, Pixels, Point, point, px};
use termfiles_terminal_protocol::SelectedSpan;

use crate::metrics::CellMetrics;

/// The shapes `spans` are drawn in, in a grid laid out in `bounds`.
///
/// Edges are put on whole pixels of the display by `snap`, so that they are
/// sharp.
pub(crate) fn shapes(
    spans: &[SelectedSpan],
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    radius: Pixels,
    snap: impl Fn(Pixels) -> Pixels,
) -> Vec<Path<Pixels>> {
    outlines(spans)
        .into_iter()
        .filter_map(|outline| {
            let corners: Vec<_> = outline
                .into_iter()
                .map(|(col, row)| {
                    point(
                        snap(bounds.origin.x + metrics.advance * f32::from(col)),
                        snap(bounds.origin.y + metrics.line_height * f32::from(row)),
                    )
                })
                .collect();
            rounded(&corners, radius)
        })
        .collect()
}

/// The corners of each shape, clockwise from its top left, as columns and
/// rows of the grid's lines.
///
/// Rows are one shape where they share a column. A selection of the end of
/// a row and the start of the next may share none, and is then two.
fn outlines(spans: &[SelectedSpan]) -> Vec<Vec<(u16, u16)>> {
    spans
        .chunk_by(|above, below| {
            above.row + 1 == below.row && above.start.max(below.start) < above.end.min(below.end)
        })
        .map(|rows| {
            let down = rows
                .iter()
                .flat_map(|span| [(span.end, span.row), (span.end, span.row + 1)]);
            let up = rows
                .iter()
                .rev()
                .flat_map(|span| [(span.start, span.row + 1), (span.start, span.row)]);
            let mut corners: Vec<(u16, u16)> = Vec::new();
            for corner in down.chain(up) {
                // Rows ending at the same column go straight on.
                if let [.., (before, _), (last, _)] = corners[..]
                    && before == last
                    && last == corner.0
                {
                    corners.pop();
                }
                if corners.last() != Some(&corner) {
                    corners.push(corner);
                }
            }
            corners.rotate_right(1);
            corners
        })
        .collect()
}

/// The shape with these corners, each rounded by `radius`, or by as much as
/// the shorter of its sides has room for.
fn rounded(corners: &[Point<Pixels>], radius: Pixels) -> Option<Path<Pixels>> {
    let mut path = PathBuilder::fill();
    for (ix, &corner) in corners.iter().enumerate() {
        let before = corners[(ix + corners.len() - 1) % corners.len()];
        let after = corners[(ix + 1) % corners.len()];
        // Sides go along an axis, so one of the two terms is zero.
        let length = |to: Point<Pixels>| (to.x - corner.x).abs() + (to.y - corner.y).abs();
        let (back, ahead) = (length(before), length(after));
        if back <= px(0.0) || ahead <= px(0.0) {
            return None;
        }
        let cut = radius.min(back / 2.0).min(ahead / 2.0);
        let toward = |to: Point<Pixels>, length: Pixels| corner + (to - corner) * (cut / length);
        let (from, to) = (toward(before, back), toward(after, ahead));
        if ix == 0 {
            path.move_to(from);
        } else {
            path.line_to(from);
        }
        path.curve_to(to, corner);
    }
    path.close();
    path.build()
        .inspect_err(|err| log::warn!("failed to shape the selection: {err}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outlines_of(spans: &[(u16, u16, u16)]) -> Vec<Vec<(u16, u16)>> {
        let spans: Vec<_> = spans
            .iter()
            .map(|&(row, start, end)| SelectedSpan { row, start, end })
            .collect();
        outlines(&spans)
    }

    #[test]
    fn one_row_is_a_rectangle() {
        assert_eq!(
            outlines_of(&[(2, 3, 8)]),
            [[(3, 2), (8, 2), (8, 3), (3, 3)]]
        );
        assert!(outlines_of(&[]).is_empty());
    }

    #[test]
    fn rows_that_share_a_column_are_one_shape() {
        assert_eq!(
            outlines_of(&[(0, 6, 20), (1, 0, 20), (2, 0, 20), (3, 0, 4)]),
            [[
                (6, 0),
                (20, 0),
                (20, 3),
                (4, 3),
                (4, 4),
                (0, 4),
                (0, 1),
                (6, 1),
            ]]
        );
    }

    /// Corner to corner is not together.
    #[test]
    fn rows_that_share_none_are_apart() {
        for end in [3, 6] {
            assert_eq!(
                outlines_of(&[(0, 6, 20), (1, 0, end)]),
                [
                    [(6, 0), (20, 0), (20, 1), (6, 1)],
                    [(0, 1), (end, 1), (end, 2), (0, 2)]
                ]
            );
        }
    }

    /// More radius than there is room for is as much as there is room for:
    /// the shape stays within its corners.
    #[test]
    fn rounding_stays_within_the_shape() {
        let span = SelectedSpan {
            row: 0,
            start: 1,
            end: 2,
        };
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(18.0),
        };
        let bounds = Bounds::default();
        for radius in [0.0, 4.0, 100.0] {
            let shapes = shapes(&[span], bounds, metrics, px(radius), |length| length);
            let [shape] = &shapes[..] else {
                panic!("one shape, not {}", shapes.len());
            };
            assert_eq!(shape.bounds.origin, point(px(8.0), px(0.0)), "{radius}");
            assert_eq!(shape.bounds.size.width, px(8.0), "{radius}");
            assert_eq!(shape.bounds.size.height, px(18.0), "{radius}");
        }
    }
}
