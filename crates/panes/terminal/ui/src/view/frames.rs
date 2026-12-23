//! What is drawn around the rows for the blocks of commands: their frames, how
//! each command ended, the bars and the fades of outputs only some is shown
//! of, and the command kept at the top. Where each of them goes is worked out
//! in [`crate::blocks`].

use std::time::Duration;

use gpui::{Bounds, FontWeight, Hsla, PaintQuad, Pixels, TextRun, Window, fill, point, px, size};
use termfiles_terminal_protocol::{Frame, Screen};

use super::rows::{RowToLay, RunBuilder, ShapedRow};
use super::{TerminalElement, hsla};
use crate::blocks;
use crate::metrics::build_font;

/// How a command ended, or runs, over the bottom edge of its block's frame.
pub(super) struct PaintedRun {
    /// Under the text, in the frame and out of it.
    pub(super) inside: PaintQuad,
    pub(super) outside: PaintQuad,
    /// Before the text while the command runs.
    pub(super) dots: Vec<PaintQuad>,
    pub(super) line: ShapedRow,
}

/// The size of the text of how a command ended, of the terminal's, how opaque it
/// is where the status is not known, and the space at its sides.
const RUN_SIZE: f32 = 0.8;
const RUN: f32 = 0.5;
const RUN_PADDING: Pixels = px(6.0);

/// The command kept at the top of the view, over the first row, laid out.
pub(super) struct PaintedPinned {
    pub(super) quad: Bounds<Pixels>,
    pub(super) fill: Hsla,
    pub(super) backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    pub(super) lines: Vec<ShapedRow>,
}

impl TerminalElement {
    /// The blocks' frames. While a fold moves the rows, the edges move with
    /// them: a frame's bottom with the block after it, as its own last row
    /// may be one that is going.
    pub(super) fn lay_frames(&self, grid: Bounds<Pixels>, screen: &Screen) -> Vec<PaintQuad> {
        if self.only_moving {
            return Vec::new();
        }
        let frames = screen.frames.iter().enumerate().map(|(index, frame)| {
            blocks::frame(
                grid,
                self.metrics,
                self.frame_rows(screen, index),
                hsla(screen.foreground),
                self.tint(frame),
                self.hovered == Some(index),
            )
        });
        frames.collect()
    }

    /// The color of a block, by how its command goes, if it has one other than
    /// the foreground.
    fn tint(&self, frame: &Frame) -> Option<Hsla> {
        self.tint_of_command(frame).or(self.style.other)
    }

    /// The color for how the command of a block goes: none while that has only
    /// just started, or if the shell did not say how it ended.
    fn tint_of_command(&self, frame: &Frame) -> Option<Hsla> {
        if !frame.command {
            return None;
        }
        if frame.running.is_some() {
            let shown = self.run_for(frame).is_some_and(blocks::shows_running);
            return shown.then_some(self.style.running);
        }
        Some(match frame.run?.status? {
            0 => self.style.succeeded,
            _ => self.style.failed,
        })
    }

    /// How long the command of a block has run, if it still does.
    fn run_for(&self, frame: &Frame) -> Option<Duration> {
        Some(self.now?.saturating_duration_since(frame.running?))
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

    /// How the commands ended, or how long one has run, in the bottom edges of
    /// their blocks: there it is in the way of no text, a prompt's right side
    /// included.
    pub(super) fn lay_runs(
        &self,
        grid: Bounds<Pixels>,
        screen: &Screen,
        window: &Window,
    ) -> Vec<PaintedRun> {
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
                let passed = match frame.running {
                    Some(_) => Some(self.run_for(frame)?),
                    None => None,
                };
                let (status, took) = match passed {
                    Some(passed) => {
                        let saving = if self.saving { "saving  " } else { "" };
                        (saving.to_string(), blocks::running_label(passed)?)
                    }
                    None => blocks::run_label(frame.run?),
                };
                let color = match self.tint(frame) {
                    Some(tint) => tint.alpha(1.0),
                    None => hsla(screen.foreground).opacity(RUN),
                };
                let text = status + &took;
                let run = TextRun {
                    len: text.len(),
                    font: build_font(self.style.font_family.clone(), FontWeight::NORMAL, false),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.into(),
                    self.style.font_size * RUN_SIZE,
                    &[run],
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

    /// Where the outputs only some is shown of fade out. While rows move, they
    /// go with the output's first. So do the rows under the command kept at
    /// the top, where it is drawn.
    pub(super) fn lay_fades(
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
    pub(super) fn lay_bars(&self, grid: Bounds<Pixels>, screen: &Screen) -> Vec<PaintQuad> {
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
    pub(super) fn lay_lane_bar(
        &self,
        bounds: Bounds<Pixels>,
        screen: &Screen,
    ) -> Option<PaintQuad> {
        if self.only_moving {
            return None;
        }
        let offset = blocks::scrolled_by(self.offset, self.metrics, screen);
        let bar = blocks::lane_bar(bounds, self.metrics, screen, offset)?;
        Some(bar.quad(hsla(screen.foreground), self.lane_hovered))
    }

    /// The command kept at the top of the view.
    pub(super) fn lay_pinned(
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use termfiles_terminal_protocol::Run;

    use crate::metrics::{CellMetrics, TerminalStyle};

    /// The edge around a command says by its color whether it runs, once it
    /// has for a moment, and whether it succeeded or failed.
    #[test]
    fn the_edge_around_a_command_says_how_it_goes() {
        let started = Instant::now();
        let ended = |status| {
            let took = Duration::from_millis(5);
            (None, Some(Run { took, status }))
        };
        let commands = [
            ended(None),
            ended(Some(0)),
            ended(Some(1)),
            (Some(started), None),
        ];
        let mut screen = Screen::new(10, 12);
        screen.frames = { commands.into_iter().zip([0, 3, 6, 9]) }
            .map(|((running, run), top)| Frame {
                top,
                bottom: top + 2,
                output: None,
                block: 0,
                command: true,
                uses: None,
                running,
                run,
            })
            .collect();
        let grid = Bounds::new(point(px(0.0), px(0.0)), size(px(80.0), px(240.0)));
        let metrics = CellMetrics {
            advance: px(8.0),
            line_height: px(20.0),
        };
        let edges_in = |style: &TerminalStyle, millis, hovered| -> Vec<Hsla> {
            let shared = Arc::new(Mutex::new(screen.clone()));
            let element = TerminalElement::new(shared, style.clone(), metrics)
                .with_now(Some(started + Duration::from_millis(millis)))
                .with_hovered(hovered);
            let frames = element.lay_frames(grid, &screen).into_iter();
            frames.map(|quad| quad.border_color).collect()
        };
        let style = TerminalStyle::default();
        let edges = |millis, hovered| edges_in(&style, millis, hovered);

        let at_first = edges(100, None);
        assert_eq!(at_first[3], at_first[0], "it may be over at once");
        let later = edges(400, None);
        assert_eq!(later[0], at_first[0], "the status is not known");
        assert_eq!(later[1..], [style.succeeded, style.failed, style.running]);
        for (index, plain) in later.iter().enumerate() {
            let hovered = edges(400, Some(index))[index];
            assert!(hovered.a > plain.a, "{index} stands out");
        }

        // The rest can have a color too.
        let other = hsla(screen.foreground).alpha(0.7);
        let colored = TerminalStyle {
            other: Some(other),
            ..style.clone()
        };
        let at_first = edges_in(&colored, 100, None);
        assert_eq!([at_first[0], at_first[3]], [other, other]);
        assert_eq!(edges_in(&colored, 400, None)[1..], later[1..]);
    }
}
