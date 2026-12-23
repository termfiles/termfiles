//! Filling a [`Screen`] with what is in view, and saying in it where the
//! blocks are.

use libghostty_vt::render::Dirty;
use libghostty_vt::style::RgbColor;
use libghostty_vt::terminal::ScrollViewport;
use termfiles_terminal_protocol::{
    Cell, Foldable, Frame, FrameOutput, OutputHeight, OutputUses, OutputWindow, Rgb8, Screen,
};

use super::Vt;
use super::cells::{collect_images, copy_rows, read_row, rebuild};
use super::commands::prompt_rows;
use crate::layout::{Layout, Shown, Span, View};

/// A fold's line: how many rows it holds, dimmed.
fn folded_line(span: Span, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let text = format!("▸ {} lines folded", grouped(span.rows()));
    dimmed_line(&text, cols, foreground, background)
}

/// The line before an output some of whose rows were dropped.
fn dropped_line(rows: usize, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let text = format!("… {} lines dropped", grouped(rows));
    dimmed_line(&text, cols, foreground, background)
}

/// A number with a comma between each three digits.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A line termfiles puts among the rows itself.
fn dimmed_line(text: &str, cols: usize, foreground: Rgb8, background: Rgb8) -> Vec<Cell> {
    let dim = foreground.blend(background, 0.4);
    let mut line: Vec<Cell> = text
        .chars()
        .map(|char| Cell {
            text: char.to_string(),
            fg: Some(dim),
            width: 1,
            ..Cell::default()
        })
        .collect();
    line.resize(cols, Cell::default());
    line
}

impl Vt {
    /// Refresh `screen` from the emulator, if anything changed.
    ///
    /// Cheap when the terminal is clean: libghostty's dirty tracking turns this
    /// into a no-op, leaving `screen` exactly as it was, so an idle terminal
    /// costs nothing to keep drawing.
    ///
    /// The fields are destructured rather than reached through `self` because the
    /// snapshot borrows the render state for as long as it is read, and the
    /// borrow checker needs to see that `terminal`, `render_state`, and the
    /// scratch buffer are disjoint.
    pub fn update_screen(&mut self, screen: &mut Screen) {
        self.notice_prompts();
        self.drop_lost();
        self.notice_clear();
        let changed = self.selection.take_changed() | std::mem::take(&mut self.redraw);
        {
            let Self {
                terminal,
                render_state,
                text_buf,
                ..
            } = self;
            let snapshot = match render_state.update(terminal) {
                Ok(snapshot) => snapshot,
                Err(err) => {
                    log::warn!("render state update failed: {err}");
                    return;
                }
            };

            // `Full` on a failed dirty query is the safe direction: redraw rather
            // than leave a stale screen on display.
            if !changed && snapshot.dirty().unwrap_or(Dirty::Full) == Dirty::Clean {
                return;
            }

            if let Err(err) = rebuild(&snapshot, terminal, text_buf, screen) {
                log::warn!("failed to rebuild terminal screen: {err}");
            }
        }
        self.read_searched();
        let layout = self.layout();
        let view = layout.view(usize::from(screen.rows), self.top());
        if !view.is_viewport(self.viewport_row()) {
            self.draw_view(&view, screen);
        }
        self.place_matches(&view, screen);
        screen.scroll_above = view.above;
        screen.scroll_below = view.below;
        screen.folded = view
            .rows
            .iter()
            .enumerate()
            .filter(|(_, shown)| matches!(shown, Shown::Folded(_)))
            .map(|(row, _)| row as u16)
            .collect();
        screen.shows = view
            .rows
            .iter()
            .map(|shown| match shown {
                Shown::Row(y) => Some((*y, *y)),
                Shown::Folded(span) => Some((span.first, span.last)),
                Shown::Dropped(_) | Shown::Gap | Shown::Blank => None,
            })
            .collect();
        let palette = self.terminal.color_palette().ok();
        let palette = palette.as_ref().map(|palette| &palette.0);
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        let below = view.next.iter().map_while(|shown| match shown {
            Shown::Row(y) => Some(read_row(&self.terminal, palette, screen, *y)),
            Shown::Folded(span) => Some(folded_line(*span, cols, foreground, background)),
            Shown::Dropped(rows) => Some(dropped_line(*rows, cols, foreground, background)),
            Shown::Gap => Some(vec![Cell::default(); cols]),
            Shown::Blank => None,
        });
        screen.below = below.collect();
        self.place_blocks(&layout, &view, palette, screen);
        if let Some(cursor) = &mut screen.cursor {
            cursor.blinking = self.cursor_blink.is_on(self.blinks_by_default);
        }
    }

    /// Say in `screen` where the blocks and the windows in view are, and
    /// which command is kept at its top.
    fn place_blocks(
        &self,
        layout: &Layout,
        view: &View,
        palette: Option<&[RgbColor; 256]>,
        screen: &mut Screen,
    ) {
        let (first, end) = (view.above, view.above + view.rows.len() + view.next.len());
        let in_view = |line: usize| line as i32 - first as i32;
        screen.frames = layout
            .frames
            .iter()
            // One just above the view still has its bottom edge in it.
            .filter(|frame| frame.end >= first && frame.first <= end)
            .map(|frame| {
                let is_last = Some(frame) == layout.frames.last();
                // A shell run by a command marks prompts of its own after it.
                let running = { self.runs.running(frame.block.rows.first) }.filter(|_| is_last);
                Frame {
                    top: in_view(frame.first),
                    bottom: in_view(frame.end),
                    output: frame
                        .block
                        .output
                        .filter(|output| layout.fold_at(output.first).is_none())
                        .filter(|_| !self.reading_keys || Some(frame) != layout.frames.last())
                        .map(|output| FrameOutput {
                            first: output.first,
                            rows: output.rows(),
                            shown: layout
                                .window_at(output.first)
                                .map_or(output.rows(), |window| window.rows),
                        }),
                    block: frame.block.rows.first,
                    // One still being typed has not been run.
                    command: (frame.block.output.is_some() || !is_last || running.is_some())
                        && prompt_rows(&frame.block).any(|y| self.typed_on(y)),
                    uses: self.output_uses(layout, view, frame),
                    running,
                    run: self.runs.of(frame.block.rows.first),
                }
            })
            .collect();
        let windows = layout
            .windows
            .iter()
            .filter(|window| window.first + window.rows > first && window.first < end)
            .map(|window| {
                let (above, below) = window.hidden();
                OutputWindow {
                    output: window.span.first,
                    top: in_view(window.first),
                    rows: window.rows as u16,
                    above,
                    below,
                    next: if below > 0 {
                        read_row(&self.terminal, palette, screen, window.top + window.rows)
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect();
        screen.windows = windows;
        // Also as the last of the block goes, which pushes it off the top.
        screen.pinned = layout
            .frames
            .iter()
            .find(|frame| frame.first < first && frame.end >= first)
            .and_then(|frame| {
                let Span { first: start, last } = frame.block.rows;
                let end = frame.block.output.map_or(last + 1, |output| output.first);
                // The row the command is typed on, under what else the
                // prompt says.
                let command = (start..end)
                    .find(|&y| self.typed_on(y))
                    .filter(|&y| layout.line_of(y) < first)?;
                Some(read_row(&self.terminal, palette, screen, command))
            });
    }

    /// What can be done with the output of the block laid out as `frame`, if
    /// some of it is in view.
    fn output_uses(
        &self,
        layout: &Layout,
        view: &View,
        frame: &crate::layout::Frame,
    ) -> Option<OutputUses> {
        let output = frame.block.output?;
        let lines = view.above.max(frame.first)..(view.above + view.rows.len()).min(frame.end);
        let row = { lines }
            .map(|line| line - view.above)
            .find(|&row| view.rows[row].pressed().is_some_and(|y| output.contains(y)))?;
        // The empty row under the output of a command still running is none of
        // what it printed.
        let rows = output.rows() - usize::from(!self.has_text(output.last));
        let fold = if layout.fold_at(output.first).is_some() {
            Some(Foldable::Unfold)
        } else {
            (rows > 1).then_some(Foldable::Fold)
        };
        let allowed = self.blocks.and_then(|blocks| self.allowed_rows(blocks));
        let height = if fold == Some(Foldable::Unfold) {
            None
        } else if layout.window_at(output.first).is_some() {
            Some(OutputHeight::Limited)
        } else {
            let is_taller = allowed.is_some_and(|allowed| output.rows() > allowed);
            (is_taller && self.has_own_height(output.first)).then_some(OutputHeight::Full)
        };
        Some(OutputUses {
            row: row as u16,
            fold,
            height,
        })
    }

    /// Fill `screen` with `view` where it is not the viewport, which
    /// `screen` was filled with: the rows it shows are read a run at a
    /// time, scrolling the viewport to each and back to the bottom after.
    /// Each scroll takes a new snapshot, some microseconds.
    fn draw_view(&mut self, view: &View, screen: &mut Screen) {
        let viewport_top = self.viewport_row();
        // The cursor was placed as the viewport has it.
        let place = |row: usize| view.index_of(viewport_top + row).map(|index| index as u16);
        screen.cursor_cell = screen
            .cursor_cell
            .and_then(|(col, row)| Some((col, place(usize::from(row))?)));
        screen.cursor = screen.cursor.and_then(|mut cursor| {
            cursor.row = place(usize::from(cursor.row))?;
            Some(cursor)
        });
        screen.images.clear();
        screen.placements.clear();
        screen.selection.clear();
        for (first, count, at) in view.runs() {
            // Near the end the viewport stops short of `first`.
            self.terminal.scroll_viewport(ScrollViewport::Row(first));
            let shown_top = self.viewport_row().min(first);
            let Self {
                terminal,
                render_state,
                text_buf,
                ..
            } = self;
            let copied = render_state.update(terminal).and_then(|snapshot| {
                copy_rows(&snapshot, text_buf, screen, first - shown_top, count, at)?;
                collect_images(terminal, screen, Some((first - shown_top, count, at)))
            });
            if let Err(err) = copied {
                log::warn!("failed to read rows {first}.. of the view: {err}");
            }
        }
        let (foreground, background) = (screen.foreground, screen.background);
        let cols = usize::from(screen.cols);
        for (index, shown) in view.rows.iter().enumerate() {
            let line = match shown {
                Shown::Row(_) => continue,
                Shown::Folded(span) => folded_line(*span, cols, foreground, background),
                Shown::Dropped(rows) => dropped_line(*rows, cols, foreground, background),
                Shown::Gap | Shown::Blank => vec![Cell::default(); cols],
            };
            let start = index * cols;
            screen.cells[start..start + cols].clone_from_slice(&line);
        }
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
        // Taken in now, so the next update finds the viewport as it was.
        if let Err(err) = self.render_state.update(&self.terminal) {
            log::warn!("render state update failed: {err}");
        }
    }
}
