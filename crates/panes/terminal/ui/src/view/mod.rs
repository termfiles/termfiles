//! The GPUI element that paints a terminal snapshot.
//!
//! The element is here, and the order it paints in. What it lays out for that
//! is in a module each: `rows` for the text, its backgrounds and the
//! selection, `frames` for what is around the blocks of commands, and
//! `cursor` for the cursor and the text being composed.
//!
//! This module is the only one in the crate that draws, with the textures
//! `images` makes of a screen's images. It reads [`Screen`] and
//! nothing else — not the emulator, not the PTY — so the cost of a frame is
//! exactly "one shaped line per visible row, plus one background quad per run of
//! non-default backgrounds".

mod cursor;
mod frames;
mod rows;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, IntoElement,
    LayoutId, PaintQuad, Pixels, Point, Rgba, Style, Window, fill, point, px, relative, size,
};

use crate::blocks;
use crate::images;
use crate::metrics::{CellMetrics, TerminalStyle};
use crate::motion::RowMove;
use termfiles_terminal_protocol::{HyperlinkSpan, OutputWindow, Rgb8, Screen};

use cursor::{PaintedComposing, PaintedCursor};
use frames::{PaintedPinned, PaintedRun};
use rows::{ShapedRow, cut_at};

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
    /// What is under each thing found, and what it is cut off at.
    matches: Vec<(gpui::PaintQuad, Option<Bounds<Pixels>>)>,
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
    /// See [`Self::with_saving`].
    saving: bool,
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
            saving: false,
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

    /// Say beside a running command that its output is being saved.
    pub fn with_saving(mut self, saving: bool) -> Self {
        self.saving = saving;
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

    /// How far up this window's rows are drawn for a smooth scroll of it.
    fn offset_in(&self, window: &OutputWindow) -> Pixels {
        match self.output_offset {
            Some((output, offset)) if output == window.output && window.below > 0 => offset,
            _ => px(0.0),
        }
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
        let matches = self.lay_matches(grid, &screen, visible, slides, window);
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
            matches,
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
            for (quad, clip) in prepaint.matches.drain(..) {
                let clip = clip.map(|bounds| gpui::ContentMask { bounds });
                window.with_content_mask(clip, |window| window.paint_quad(quad));
            }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
