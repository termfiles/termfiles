//! Which rows are which command's, and which of them its output, by the
//! shell's marks (OSC 133).

use std::ops::Range;
use std::time::Instant;

use libghostty_vt::screen::{CellSemanticContent, RowSemanticPrompt, Screen as ActiveScreen};
use libghostty_vt::selection::Selection;
use libghostty_vt::terminal::{Point, PointCoordinate};

use super::{Vt, tracked_row};
use crate::layout::{Block, Span};
use crate::marks::RowMarks;

/// The rows of a block's prompt and of what was typed there.
pub(super) fn prompt_rows(block: &Block) -> std::ops::Range<usize> {
    let Span { first, last } = block.rows;
    first..block.output.map_or(last + 1, |output| output.first)
}

/// The first row of output in the rows of a block. Empty rows with more of the
/// prompt after them are the prompt's: a shell that moves the cursor down over
/// them leaves them with no mark.
fn output_from(rows: Range<usize>, marks: &[RowMarks]) -> Option<usize> {
    let mut from = rows.start;
    loop {
        let first = (from..rows.end).find(|&y| marks[y].output)?;
        let next = (first..rows.end).find(|&y| !marks[y].output || !marks[y].blank);
        match next {
            Some(next) if !marks[next].output => from = next,
            _ => return Some(first),
        }
    }
}

impl Vt {
    /// The output of the last command: the one running at the prompt at
    /// the bottom, or else the one before it, past prompts at which nothing was
    /// typed. `None` when that printed nothing, or the shell does not mark its
    /// prompts (OSC 133), without which nothing tells a command's output from
    /// the rest.
    ///
    /// Folded or not, all of it.
    pub fn last_output(&self) -> Option<String> {
        let selection = self.output_at(self.last_output_row()?)?;
        self.text_of(Some(&selection))
    }

    /// The output of the command at this row of the view: the output the
    /// row is in, or the one folded there; all of it either way. `None` on
    /// a row of no command's output.
    pub fn output_at_row(&self, row: u16) -> Option<String> {
        let y = self.pointed().rows.get(usize::from(row))?.pressed()?;
        let selection = self.output_at(y)?;
        self.text_of(Some(&selection))
    }

    /// The command run in the block that starts at row `block` of the screen:
    /// what was typed at its prompt, without the prompt.
    pub fn command_of(&self, block: usize) -> Option<String> {
        let commands = self.commands(self.end(self.total_rows()));
        let command = commands
            .iter()
            .find(|command| command.rows.first == block)?;
        let cols = self.terminal.cols().ok()?;
        let rows = prompt_rows(command);
        let typed = |&(x, y): &(u16, usize)| self.content(x, y) == Some(CellSemanticContent::Input);
        let first = rows
            .clone()
            .flat_map(|y| (0..cols).map(move |x| (x, y)))
            .find(typed)?;
        let last = rows
            .rev()
            .flat_map(|y| (0..cols).rev().map(move |x| (x, y)))
            .find(typed)?;
        let grid = |(x, y): (u16, usize)| {
            let y = u32::try_from(y).ok()?;
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .ok()
        };
        let selection = Selection::new(grid(first)?, grid(last)?, false);
        self.text_of(Some(&selection))
    }

    /// A row of the screen in the last command's output; see
    /// [`Self::last_output`].
    pub(super) fn last_output_row(&self) -> Option<usize> {
        // The empty rows below the cursor are of no output.
        let total = self.end(self.total_rows());
        let find = |rows: std::ops::Range<usize>| rows.rev().find(|&y| self.output_at(y).is_some());
        let last = (0..total).rev().find(|&y| self.starts_prompt(y))?;
        if let Some(running) = find(last + 1..total) {
            return Some(running);
        }
        let mut end = last;
        loop {
            let before = (0..end).rev().find(|&y| self.starts_prompt(y))?;
            if (before..end).any(|y| self.typed_on(y)) {
                return find(before + 1..end);
            }
            end = before;
        }
    }

    /// The commands on the first `end` rows of the screen, by the shell's
    /// marks; none if it has made none. Output from before the first prompt is
    /// a block of its own.
    pub(super) fn commands(&self, end: usize) -> Vec<Block> {
        let marks = self.marks(end);
        // A prompt drawn after clearing the screen is not more of the one
        // before it, though nothing was typed there.
        let top = self.active_top();
        let cleared = self.cleared.as_ref().and_then(tracked_row);
        let starts: Vec<usize> = (0..end)
            .filter(|&y| marks[y].prompt == RowSemanticPrompt::Prompt)
            .filter(|&y| {
                Some(y) == cleared || marks[y].starts || (y == top && self.is_cleared(end))
            })
            .collect();
        let all = Span {
            first: 0,
            last: end.saturating_sub(1),
        };
        let Some(&first) = starts.first() else {
            let of_one = self.marks_prompts && end > 0;
            return Vec::from_iter(of_one.then_some(Block {
                rows: all,
                output: Some(all),
            }));
        };
        let before = (first > 0).then(|| Span {
            first: 0,
            last: first - 1,
        });
        let before = before.map(|rows| Block {
            rows,
            output: Some(rows),
        });
        let ends = starts.iter().skip(1).copied().chain([end]);
        let commands = starts.iter().zip(ends).map(|(&first, end)| {
            let output = output_from(first..end, &marks);
            Block {
                rows: Span {
                    first,
                    last: end - 1,
                },
                output: output.map(|first| Span {
                    first,
                    last: end - 1,
                }),
            }
        });
        before.into_iter().chain(commands).collect()
    }

    /// The empty rows at the edges of the prompts of `commands`: those a
    /// prompt starts with, as many leave a line above themselves, and those
    /// between a command and its output. Never the row of the cursor, nor all
    /// there is of a block.
    pub(super) fn empty_edges(&self, commands: &[Block], end: usize) -> Vec<Span> {
        let marks = self.marks(end);
        let cursor = self.active_top() + usize::from(self.terminal.cursor_y().unwrap_or(0));
        let is_empty = |y: usize| !marks[y].output && marks[y].blank && y != cursor;
        let mut edges = Vec::new();
        for command in commands {
            let Span { first, last } = command.rows;
            let prompt_end = command.output.map_or(last + 1, |output| output.first);
            if (first..prompt_end).all(is_empty) {
                continue;
            }
            let mut y = first;
            while y < prompt_end {
                let run = (y..prompt_end).take_while(|&y| is_empty(y)).count();
                // Where nothing was typed at a prompt, the block has the next
                // one too.
                let starts = run > 0 && marks[y].prompt == RowSemanticPrompt::Prompt;
                if starts || (run > 0 && y + run == prompt_end) {
                    edges.push(Span {
                        first: y,
                        last: y + run - 1,
                    });
                }
                y += run.max(1);
            }
        }
        edges
    }

    /// The marks of the first `end` rows of the screen, which is the primary
    /// one: those in the scrollback as they are kept, the rest read now.
    fn marks(&self, end: usize) -> Vec<RowMarks> {
        let scrollback = self.active_top().min(end);
        let cols = self.terminal.cols().unwrap_or(1);
        let read = |y| self.row_marks(y);
        let mut kept = self.marks.borrow_mut();
        let kept = kept.of_scrollback(scrollback, cols, read, |y| self.track_row(y));
        let rest = (scrollback..end).map(read);
        kept.iter().copied().chain(rest).collect()
    }

    fn row_marks(&self, y: usize) -> RowMarks {
        let content = self.first_content(y);
        let prompt = self.prompt_row_of(y, || content);
        let prompt = prompt.unwrap_or(RowSemanticPrompt::None);
        let output = prompt == RowSemanticPrompt::None
            && content != Some(CellSemanticContent::Input)
            && self.content(0, y) != Some(CellSemanticContent::Input);
        RowMarks {
            prompt,
            starts: self.starts_prompt(y),
            output,
            blank: content.is_none(),
        }
    }

    /// Whether the emulator's screen, with `end` the row past the last with
    /// anything on it, is a prompt at its top and nothing else.
    fn is_cleared(&self, end: usize) -> bool {
        let top = self.active_top();
        top > 0
            && end < self.total_rows()
            && (top..end).all(|y| {
                matches!(
                    self.prompt_row(y),
                    Some(RowSemanticPrompt::Prompt | RowSemanticPrompt::Continuation)
                )
            })
    }

    /// Note that the shell marks its prompts, if one is on the screen.
    pub(super) fn notice_prompts(&mut self) {
        if !self.marks_prompts && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            self.marks_prompts = (self.active_top()..self.total_rows())
                .any(|y| self.prompt_row(y) == Some(RowSemanticPrompt::Prompt));
        }
    }

    /// Note that the screen was cleared, if it looks so.
    pub(super) fn notice_clear(&mut self) {
        if self.blocks.is_none()
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            return;
        }
        if self.is_cleared(self.end(self.total_rows())) {
            self.cleared = self.track_row(self.active_top());
        }
    }

    /// The row past the last with anything on it, the cursor included.
    pub(super) fn end(&self, total: usize) -> usize {
        let cursor = usize::from(self.terminal.cursor_y().unwrap_or(0));
        let bottom = (total - self.rows().min(total) + cursor + 1).min(total);
        (bottom..total)
            .rev()
            .find(|&y| self.has_text(y))
            .map_or(bottom, |y| y + 1)
    }

    pub(super) fn has_text(&self, y: usize) -> bool {
        let (Ok(y), Ok(cols)) = (u32::try_from(y), self.terminal.cols()) else {
            return false;
        };
        (0..cols).any(|x| {
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y }))
                .and_then(|grid| grid.cell())
                .and_then(|cell| cell.has_text())
                .unwrap_or(false)
        })
    }

    /// The whole output of the command whose output row `y` is in.
    pub(super) fn output_at(&self, y: usize) -> Option<Selection<'_>> {
        let y = u32::try_from(y).ok()?;
        let grid = self
            .terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y }))
            .ok()?;
        self.terminal.select_output(grid).ok().flatten()
    }

    /// Note that the command typed at the last prompt started.
    pub(super) fn start_run(&mut self, at: Instant) {
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return;
        }
        if let Some(block) = self.prompt_above().and_then(|row| self.track_row(row)) {
            self.runs.start(block, at);
        }
    }

    /// Where the prompt right above the cursor starts, as [`Self::commands`]
    /// has it. Only its own rows are looked at, as this is done in the middle of
    /// the output, for each command there.
    fn prompt_above(&self) -> Option<usize> {
        let (total, top) = (self.total_rows(), self.active_top());
        let cleared = self.cleared.as_ref().and_then(tracked_row);
        let starts = |y: usize| {
            self.prompt_row(y) == Some(RowSemanticPrompt::Prompt)
                && (Some(y) == cleared
                    || self.starts_prompt(y)
                    || (y == top && self.is_cleared(self.end(total))))
        };
        let cursor = top + usize::from(self.terminal.cursor_y().ok()?);
        // The cursor is on the row after, unless the shell left it on the
        // prompt's last.
        let last = if self.row_marks(cursor).output {
            cursor.checked_sub(1)?
        } else {
            cursor
        };
        (0..=last)
            .rev()
            .take_while(|&y| {
                let marks = self.row_marks(y);
                !marks.output || marks.blank
            })
            .find(|&y| starts(y))
    }

    /// Whether row `y`, counted from the top of the scrollback, is where a
    /// prompt starts: marked as one, and not going on with the prompt above.
    ///
    /// A prompt of several rows can have more than one row marked: nushell marks
    /// its right prompt (`OSC 133;P;k=r`), drawn on the row typed at, as a prompt of
    /// its own. So a marked row starts one if one was drawn from there anew (see
    /// [`crate::prompts`]), or, for a shell that does not mark what is typed, if
    /// the row above is none of a prompt's or was typed on: a command ran there.
    ///
    /// Each row is looked up from the top, which is slow for a whole screen
    /// but fine for a search on a key.
    pub(super) fn starts_prompt(&self, y: usize) -> bool {
        if self.prompt_row(y) != Some(RowSemanticPrompt::Prompt) {
            return false;
        }
        let Some(above) = y.checked_sub(1).filter(|_| !self.prompts.starts_at(y)) else {
            return true;
        };
        self.prompt_row(above) == Some(RowSemanticPrompt::None) || self.typed_on(above)
    }

    /// Whether anything was typed on row `y`, as the shell marks it.
    pub(super) fn typed_on(&self, y: usize) -> bool {
        let (Ok(y), Ok(cols)) = (u32::try_from(y), self.terminal.cols()) else {
            return false;
        };
        (0..cols).any(|x| self.content(x, y as usize) == Some(CellSemanticContent::Input))
    }

    /// What the shell marks a cell of the screen as.
    fn content(&self, x: u16, y: usize) -> Option<CellSemanticContent> {
        let y = u32::try_from(y).ok()?;
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate { x, y }))
            .and_then(|grid| grid.cell())
            .and_then(|cell| cell.semantic_content())
            .ok()
    }

    /// What the shell marks the first cell of row `y` with text in it as.
    fn first_content(&self, y: usize) -> Option<CellSemanticContent> {
        let row = u32::try_from(y).ok()?;
        let has_text = |&x: &u16| {
            self.terminal
                .grid_ref(Point::Screen(PointCoordinate { x, y: row }))
                .and_then(|grid| grid.cell())
                .and_then(|cell| cell.has_text())
                .unwrap_or(false)
        };
        let first = (0..self.terminal.cols().ok()?).find(has_text)?;
        self.content(first, y)
    }

    /// How row `y` is marked: as where a prompt starts, as a further row of
    /// one, or as neither.
    ///
    /// The emulator marks a further row only as a line feed or a line that
    /// wraps brings the cursor to it. nushell moves the cursor there instead
    /// (since 0.118), so a row that has the prompt's text is one as well.
    fn prompt_row(&self, y: usize) -> Option<RowSemanticPrompt> {
        self.prompt_row_of(y, || self.first_content(y))
    }

    /// The same, `content` giving what [`Self::first_content`] does.
    fn prompt_row_of(
        &self,
        y: usize,
        content: impl FnOnce() -> Option<CellSemanticContent>,
    ) -> Option<RowSemanticPrompt> {
        let row = u32::try_from(y).ok()?;
        let marked = self
            .terminal
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y: row }))
            .and_then(|grid| grid.row())
            .and_then(|row| row.semantic_prompt())
            .ok()?;
        let is_prompt =
            marked == RowSemanticPrompt::None && content() == Some(CellSemanticContent::Prompt);
        Some(if is_prompt {
            RowSemanticPrompt::Continuation
        } else {
            marked
        })
    }
}
