//! The frames around commands and their output, the bar saying how far a
//! tall output is scrolled, how it fades out where it is cut off, and the
//! command kept over its output at the top of the view: where each goes, and
//! their colors.
//!
//! All of it is drawn in the terminal's own colors, its foreground faintly
//! over its background, so that it suits any theme.

use std::ops::Range;

use gpui::{
    BorderStyle, Bounds, Hsla, PaintQuad, Pixels, Point, fill, linear_color_stop, linear_gradient,
    point, px, quad, size,
};
use termfiles_terminal_protocol::{Frame, OutputWindow, Screen};

use crate::metrics::CellMetrics;

/// How far a frame reaches past the text, to the left and the right. What
/// shows blocks leaves [`INSET`] there.
pub const OUTSET: Pixels = px(8.0);

/// The space a pane leaves at the left and the right of its text for the
/// frames: their reach, and a little between them and the pane's edge.
pub const INSET: Pixels = px(12.0);

/// The lane a pane leaves right of the frames, beyond [`INSET`]: the wheel
/// over it scrolls the terminal, also where a tall output fills the pane and
/// would take the wheel itself.
pub const LANE: Pixels = px(16.0);

/// How far a frame reaches above its first row and below its last, of a
/// row's height: into the empty rows between blocks, leaving a gap there.
const REACH: f32 = 0.3;

const RADIUS: Pixels = px(6.0);

/// How wide the bar of a scrolled output is, and how short at the least.
const BAR_WIDTH: Pixels = px(3.0);
const BAR_LENGTH: Pixels = px(16.0);

/// How many rows a tall output fades out over where more of it is hidden,
/// and how much of the background covers it at its very edge.
const FADE_ROWS: f32 = 3.0;
const FADE: f32 = 0.9;

/// Which way a fade goes from the background to the rows, as a gradient's
/// angle.
const DOWN: f32 = 180.0;
const UP: f32 = 0.0;

/// How opaque the foreground is in each part.
const FILL: f32 = 0.035;
const FILL_HOVERED: f32 = 0.07;
const EDGE: f32 = 0.12;
const EDGE_HOVERED: f32 = 0.3;
const BAR: f32 = 0.2;
const BAR_HOVERED: f32 = 0.45;

/// How far up the rows are drawn for a smooth scroll `offset` into a row:
/// not at all at the bottom, where there is nothing to bring into view.
pub fn scrolled_by(offset: Pixels, metrics: CellMetrics, screen: &Screen) -> Pixels {
    if screen.scroll_below == 0 {
        px(0.0)
    } else {
        offset.clamp(px(0.0), metrics.line_height)
    }
}

/// The frame that the point `y` down the pane is in, of [`Screen::frames`].
/// `grid` is where the rows are drawn from.
pub fn frame_at(
    grid: Point<Pixels>,
    metrics: CellMetrics,
    screen: &Screen,
    y: Pixels,
) -> Option<usize> {
    screen.frames.iter().position(|frame| {
        let (top, bottom) = edges(grid, metrics, frame.top as f32, frame.bottom as f32);
        (top..bottom).contains(&y)
    })
}

/// The block whose bottom edge the point `y` down the pane is at, of
/// [`Screen::frames`]: below its last row and above the middle of the gap
/// after it, so that no text is in the way.
pub fn edge_at(
    grid: Point<Pixels>,
    metrics: CellMetrics,
    screen: &Screen,
    y: Pixels,
) -> Option<usize> {
    let line = metrics.line_height;
    screen.frames.iter().position(|frame| {
        let bottom = grid.y + line * frame.bottom as f32;
        (bottom..bottom + line / 2.0).contains(&y)
    })
}

/// Whether the point `x` across the pane is beside the frames, and not in
/// one. `area` is the pane's text area.
pub fn is_beside(area: Bounds<Pixels>, x: Pixels) -> bool {
    !(area.left() - OUTSET..area.right() + OUTSET).contains(&x)
}

/// The top and bottom of a frame around the rows from `top` to `bottom`.
fn edges(grid: Point<Pixels>, metrics: CellMetrics, top: f32, bottom: f32) -> (Pixels, Pixels) {
    let line = metrics.line_height;
    let reach = line * REACH;
    (grid.y + line * top - reach, grid.y + line * bottom + reach)
}

/// A frame around `rows` of the grid drawn from `grid`, `width` wide.
pub(crate) fn frame(
    grid: Bounds<Pixels>,
    metrics: CellMetrics,
    (top, bottom): (f32, f32),
    foreground: Hsla,
    hovered: bool,
) -> PaintQuad {
    let (top, bottom) = edges(grid.origin, metrics, top, bottom);
    let bounds = Bounds::from_corners(
        point(grid.left() - OUTSET, top),
        point(grid.right() + OUTSET, bottom.max(top)),
    );
    let (fill, edge) = if hovered {
        (FILL_HOVERED, EDGE_HOVERED)
    } else {
        (FILL, EDGE)
    };
    quad(
        bounds,
        RADIUS,
        foreground.opacity(fill),
        px(1.0),
        foreground.opacity(edge),
        BorderStyle::Solid,
    )
}

/// What a frame fills its rows with, over the background: for what is
/// drawn over a frame and is to look like a part of it.
pub fn fill_of(foreground: Hsla, hovered: bool) -> Hsla {
    foreground.opacity(if hovered { FILL_HOVERED } else { FILL })
}

/// Where in a frame something over its rows goes: as wide as the frame,
/// without its edges.
pub(crate) fn across(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let outset = OUTSET - px(1.0);
    Bounds::new(
        point(bounds.left() - outset, bounds.top()),
        size(bounds.size.width + outset * 2.0, bounds.size.height),
    )
}

/// The rows of the view a window takes.
pub(crate) fn rows_of(window: &OutputWindow) -> Range<i32> {
    window.top..window.top + i32::from(window.rows)
}

/// A bar saying which part of something taller than its place is shown, and
/// by which it is scrolled.
#[derive(Clone, Copy, Debug)]
pub struct Bar {
    /// Where the bar moves, as wide as it is.
    track: Bounds<Pixels>,
    /// How long it is, and how far down the track.
    length: Pixels,
    at: Pixels,
    /// How many rows are not shown, above and below.
    hidden: f32,
}

impl Bar {
    /// As long, of `track`, as `rows` are of themselves and the `hidden`
    /// ones, and as far down as `above` of the hidden are above. `None` with
    /// none hidden.
    fn new(track: Bounds<Pixels>, rows: u16, above: f32, hidden: usize) -> Option<Self> {
        if hidden == 0 {
            return None;
        }
        let (rows, hidden) = (f32::from(rows), hidden as f32);
        let height = track.size.height;
        let length = (height * (rows / (rows + hidden)))
            .max(BAR_LENGTH)
            .min(height);
        Some(Self {
            track,
            length,
            at: (height - length) * (above / hidden).clamp(0.0, 1.0),
            hidden,
        })
    }

    pub fn track(&self) -> Bounds<Pixels> {
        self.track
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            point(self.track.left(), self.track.top() + self.at),
            size(self.track.size.width, self.length),
        )
    }

    /// How many rows are above what is shown once the bar's top is dragged
    /// to `top`. At either end of the track it is a row more than there are,
    /// so that rounding does not leave it short of the end.
    pub fn above_at(&self, top: Pixels) -> f32 {
        let room = self.track.size.height - self.length;
        let down = top - self.track.top();
        if down <= px(0.0) {
            -1.0
        } else if down >= room {
            self.hidden + 1.0
        } else {
            self.hidden * (down / room)
        }
    }

    pub(crate) fn quad(&self, foreground: Hsla, hovered: bool) -> PaintQuad {
        let color = foreground.opacity(if hovered { BAR_HOVERED } else { BAR });
        fill(self.bounds(), color).corner_radii(BAR_WIDTH / 2.0)
    }
}

/// The bar of a window, at the right of its frame, when it is drawn `offset`
/// further down its output.
pub fn output_bar(
    grid: Bounds<Pixels>,
    metrics: CellMetrics,
    window: &OutputWindow,
    offset: Pixels,
) -> Option<Bar> {
    let track = Bounds::new(
        point(
            grid.right() + OUTSET - BAR_WIDTH - px(2.0),
            grid.top() + metrics.line_height * window.top as f32,
        ),
        size(BAR_WIDTH, metrics.line_height * f32::from(window.rows)),
    );
    let above = window.above as f32 + offset / metrics.line_height;
    Bar::new(track, window.rows, above, window.above + window.below)
}

/// How many of `rows` fade out at an edge: some between two edges are always
/// as they are.
fn fade_rows(rows: f32) -> f32 {
    FADE_ROWS.min(rows / 3.0)
}

/// Rows fading out over `bounds` into `background`, which covers `most` of
/// them where it starts.
fn fade(bounds: Bounds<Pixels>, angle: f32, most: f32, background: Hsla) -> PaintQuad {
    let gradient = linear_gradient(
        angle,
        linear_color_stop(background.opacity(most), 0.0),
        linear_color_stop(background.opacity(0.0), 1.0),
    );
    fill(bounds, gradient)
}

/// Where a window drawn `offset` further down its output fades out into
/// `background`, the color its rows are on: at its top with rows hidden above,
/// and at its bottom with some below. The last row to come into view brings
/// its edge out as it comes.
///
/// `kept` is the bottom of the command kept at the top of the view, if one is.
/// A window's top under it does not fade, as [`pinned_fade`] is there.
pub(crate) fn fades(
    grid: Bounds<Pixels>,
    metrics: CellMetrics,
    window: &OutputWindow,
    offset: Pixels,
    kept: Option<Pixels>,
    background: Hsla,
) -> impl Iterator<Item = PaintQuad> {
    let line = metrics.line_height;
    let rows = f32::from(window.rows);
    let height = line * fade_rows(rows);
    let across = across(grid);
    let top = grid.top() + line * window.top as f32;
    let bottom = top + line * rows;
    let scrolled = offset / line;
    let above = if kept.is_some_and(|kept| top <= kept) {
        0.0
    } else {
        window.above as f32 + scrolled
    };
    let edges = [
        (above, top, DOWN),
        (window.below as f32 - scrolled, bottom - height, UP),
    ];
    edges
        .into_iter()
        .filter(|(hidden, _, _)| *hidden > 0.0)
        .map(move |(hidden, top, angle)| {
            let bounds = Bounds::new(point(across.left(), top), size(across.size.width, height));
            fade(bounds, angle, FADE * hidden.min(1.0), background)
        })
}

/// The bar of the whole terminal, in the lane, when the view is drawn
/// `offset` further down. `None` with no blocks, which the lane is for.
pub fn lane_bar(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    screen: &Screen,
    offset: Pixels,
) -> Option<Bar> {
    if screen.frames.is_empty() {
        return None;
    }
    let middle = bounds.right() + (OUTSET + INSET + LANE) / 2.0;
    let track = Bounds::new(
        point(middle - BAR_WIDTH / 2.0, bounds.top()),
        size(BAR_WIDTH, bounds.size.height),
    );
    let above = screen.scroll_above as f32 + offset / metrics.line_height;
    let hidden = screen.scroll_above + screen.scroll_below;
    Bar::new(track, screen.rows, above, hidden)
}

/// How far down the pane a block's buttons go: over its first row, or at the
/// top of the view while that is above it, where its command is kept.
/// `bounds` and `grid` as in [`pinned`].
pub fn buttons_top(
    bounds: Bounds<Pixels>,
    grid: Point<Pixels>,
    metrics: CellMetrics,
    frame: &Frame,
) -> Pixels {
    let (_, bottom) = edges(grid, metrics, frame.top as f32, frame.bottom as f32);
    let first = grid.y + metrics.line_height * frame.top as f32;
    first.max(bounds.top()).min(bottom - metrics.line_height)
}

/// Where the command kept at the top of the view goes: at its very top, or
/// pushed up by the end of its frame coming there. `None` with none kept.
/// `bounds` is the pane's text area, and `grid` where its rows are drawn from.
pub fn pinned(
    bounds: Bounds<Pixels>,
    grid: Point<Pixels>,
    metrics: CellMetrics,
    screen: &Screen,
) -> Option<Bounds<Pixels>> {
    screen.pinned.as_ref()?;
    let frame = screen.frames.first()?;
    let (_, bottom) = edges(grid, metrics, frame.top as f32, frame.bottom as f32);
    let top = bounds.top().min(bottom - metrics.line_height);
    Some(Bounds::new(
        point(bounds.left(), top),
        size(bounds.size.width, metrics.line_height),
    ))
}

/// Where the rows under the command kept at the top, at `pinned`, fade out
/// into `background`, the color they are on: the rows of its block that went
/// under it are hidden there. Shorter as the last of the block goes.
/// `None` with no row left under it.
pub(crate) fn pinned_fade(
    pinned: Bounds<Pixels>,
    grid: Point<Pixels>,
    metrics: CellMetrics,
    screen: &Screen,
    background: Hsla,
) -> Option<PaintQuad> {
    let line = metrics.line_height;
    let end = grid.y + line * screen.frames.first()?.bottom as f32;
    let left = (end - pinned.bottom()) / line;
    if left <= 0.0 {
        return None;
    }
    let across = across(pinned);
    let bounds = Bounds::new(
        point(across.left(), across.bottom()),
        size(across.size.width, line * fade_rows(left)),
    );
    Some(fade(bounds, DOWN, FADE, background))
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: CellMetrics = CellMetrics {
        advance: px(8.0),
        line_height: px(20.0),
    };

    fn area() -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(0.0)), size(px(80.0), px(100.0)))
    }

    fn screen(frames: &[(i32, i32)]) -> Screen {
        let mut screen = Screen::new(10, 5);
        screen.frames = frames
            .iter()
            .map(|&(top, bottom)| Frame {
                top,
                bottom,
                output: None,
                block: 0,
                command: false,
                uses: None,
            })
            .collect();
        screen
    }

    #[test]
    fn a_point_is_in_the_frame_around_it_or_between_two() {
        let screen = screen(&[(0, 2), (3, 5)]);
        let at = |y| frame_at(area().origin, METRICS, &screen, px(y));
        assert_eq!(at(30.0), Some(0));
        assert_eq!(at(45.0), Some(0), "the frame's reach below its last row");
        assert_eq!(at(50.0), None, "the gap");
        assert_eq!(at(55.0), Some(1));
    }

    /// Its bottom edge is below the text of a block, and goes no farther than
    /// halfway to the next.
    #[test]
    fn the_edge_of_a_block_is_under_its_last_row() {
        let screen = screen(&[(0, 2), (3, 5)]);
        let at = |y| edge_at(area().origin, METRICS, &screen, px(y));
        assert_eq!(at(39.0), None, "its last row");
        assert_eq!((at(40.0), at(49.0)), (Some(0), Some(0)));
        assert_eq!(at(50.0), None, "nearer to the next");
        assert_eq!(at(101.0), Some(1));
    }

    /// The bar goes from the top of the window to its bottom as the output
    /// is scrolled from end to end.
    #[test]
    fn the_bar_is_as_far_down_as_the_output_is_scrolled() {
        let at = |above: usize, offset| {
            let window = OutputWindow {
                output: 0,
                top: 1,
                rows: 4,
                above,
                below: 4 - above,
                next: Vec::new(),
            };
            let bar = output_bar(area(), METRICS, &window, px(offset));
            let bounds = bar.expect("a bar").bounds();
            (f32::from(bounds.top()), f32::from(bounds.bottom()))
        };
        assert_eq!(at(0, 0.0), (20.0, 60.0));
        assert_eq!(at(1, 10.0), (35.0, 75.0));
        assert_eq!(at(4, 0.0), (60.0, 100.0));
    }

    /// It fades at the top, at both edges and at the bottom as it is scrolled
    /// from end to end, and nowhere when it is all shown.
    #[test]
    fn an_output_fades_where_more_is_hidden() {
        let fades_with = |kept, above, below, offset| {
            let window = OutputWindow {
                output: 0,
                top: 1,
                rows: 3,
                above,
                below,
                next: Vec::new(),
            };
            fades(area(), METRICS, &window, px(offset), kept, gpui::black())
                .map(|fade| {
                    (
                        f32::from(fade.bounds.top()),
                        f32::from(fade.bounds.bottom()),
                    )
                })
                .collect::<Vec<_>>()
        };
        let at = |above, below, offset| fades_with(None, above, below, offset);
        let (top, bottom) = ((20.0, 40.0), (60.0, 80.0));
        assert_eq!(at(4, 0, 0.0), [top]);
        assert_eq!(at(2, 2, 0.0), [top, bottom]);
        assert_eq!(at(0, 4, 0.0), [bottom]);
        assert_eq!(at(0, 4, 5.0), [top, bottom], "part of a row is hidden");
        assert_eq!(at(0, 0, 0.0), []);
        let kept = Some(px(20.0));
        assert_eq!(fades_with(kept, 2, 2, 0.0), [bottom], "under a command");
    }

    /// The terminal's bar is in the lane, outside the frames, and as far down
    /// as the view is scrolled.
    #[test]
    fn the_lane_has_a_bar_for_the_whole_terminal() {
        let mut screen = screen(&[(0, 4)]);
        let bar =
            |screen: &Screen| lane_bar(area(), METRICS, screen, px(0.0)).map(|bar| bar.bounds());
        assert_eq!(bar(&screen), None, "nothing to scroll to");
        (screen.scroll_above, screen.scroll_below) = (5, 0);
        let bounds = bar(&screen).expect("a bar");
        assert_eq!((bounds.top(), bounds.bottom()), (px(50.0), px(100.0)));
        assert!(is_beside(area(), bounds.left()) && is_beside(area(), bounds.right()));
        assert!(bounds.right() < area().right() + INSET + LANE);
        assert!(!is_beside(area(), area().left()));
        screen.frames.clear();
        assert_eq!(bar(&screen), None, "a plain terminal");
    }

    /// Dragged down half of its way, half of what is hidden is above.
    #[test]
    fn a_bar_says_how_far_a_drag_of_it_scrolls() {
        let bar = Bar::new(area(), 5, 0.0, 5).expect("a bar");
        assert_eq!(bar.bounds().size.height, px(50.0));
        let above = |top| bar.above_at(px(top));
        assert_eq!(above(25.0), 2.5);
        assert_eq!((above(0.0), above(-40.0)), (-1.0, -1.0), "past the top");
        assert_eq!((above(50.0), above(90.0)), (6.0, 6.0), "past the bottom");
    }

    #[test]
    fn the_command_kept_is_pushed_up_by_the_end_of_its_frame() {
        let mut long = screen(&[(-3, 4)]);
        assert_eq!(pinned(area(), area().origin, METRICS, &long), None);
        long.pinned = Some(Vec::new());
        let top = |screen: &Screen, shift: f32| {
            let grid = point(px(0.0), px(-shift));
            pinned(area(), grid, METRICS, screen).map(|at| f32::from(at.top()))
        };
        assert_eq!(top(&long, 10.0), Some(0.0));
        let mut ending = screen(&[(-3, 1)]);
        ending.pinned = Some(Vec::new());
        assert_eq!(top(&ending, 0.0), Some(0.0));
        assert_eq!(top(&ending, 16.0), Some(-10.0));
    }

    /// The fade under the command kept starts right at it, and gets shorter
    /// with what is left of the block.
    #[test]
    fn rows_fade_out_under_the_command_kept() {
        let at = |bottom: i32| {
            let mut screen = screen(&[(-3, bottom)]);
            screen.pinned = Some(Vec::new());
            let kept = pinned(area(), area().origin, METRICS, &screen)?;
            let fade = pinned_fade(kept, area().origin, METRICS, &screen, gpui::black())?;
            let bounds = fade.bounds;
            Some((f32::from(bounds.top()), f32::from(bounds.bottom())))
        };
        assert_eq!(at(30), Some((20.0, 80.0)));
        assert_eq!(at(4), Some((20.0, 40.0)));
        assert_eq!(at(1), None, "no row under it");
    }
}
