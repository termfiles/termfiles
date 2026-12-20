//! Which rows of the screen, with its scrollback, are shown, and where.
//!
//! The screen's rows are laid out as *lines*, counted from the top: what
//! the view shows, how far it scrolls and where the pointer is all go by
//! that count. Nothing folded and no blocks, a line is a row. Otherwise:
//!
//! - A command's output that is folded is one line, saying how many rows
//!   it holds.
//! - Each command, its prompt and its output are a *block*, with a line
//!   left empty before it, and one after the last, which the UI draws the edges of the blocks'
//!   frames in.
//! - An output taller than is allowed is a *window* on it: as many of its
//!   rows as that, which scroll on their own.
//! - The empty rows at the edges of a prompt may be left out, with no line.
//! - An output whose oldest rows were dropped has a line before it saying how
//!   many.
//!
//! Nothing here reads the emulator: [`crate::vt`] says where the commands
//! and their outputs are, and does what this works out.

use std::ops::Range;

/// Rows of the screen, the last one included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: usize,
    pub last: usize,
}

impl Span {
    pub fn rows(self) -> usize {
        self.last - self.first + 1
    }

    pub fn contains(self, y: usize) -> bool {
        (self.first..=self.last).contains(&y)
    }
}

/// A command: its prompt, with what was typed there, and its output. Output
/// whose prompt is gone from the scrollback is a block without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub rows: Span,
    pub output: Option<Span>,
}

/// Rows of which only some are shown: an output's, or empty ones of a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// One line in place of it all.
    Folded(Span),
    /// Nothing in place of it.
    Hidden(Span),
    /// `rows` of its rows, from row `top` of the screen.
    Window { span: Span, top: usize, rows: usize },
}

impl Cut {
    pub fn span(self) -> Span {
        match self {
            Cut::Folded(span) | Cut::Hidden(span) | Cut::Window { span, .. } => span,
        }
    }
}

/// How many of an output's rows were dropped before `row`, the first left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub row: usize,
    pub rows: usize,
}

/// Where the top of the view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Top {
    /// Following the output.
    Bottom,
    At(Place),
}

/// A line, told by a row of the screen so that it stays the same one as
/// others come and go: `offset` lines after the line of `row`. In a window
/// `row` is the first row of the output, which stays as the window scrolls;
/// for the empty line before a block it is the block's first row, the
/// offset -1, and so it is for the line before an output saying how many rows
/// were dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub offset: isize,
}

impl Place {
    pub fn row(row: usize) -> Self {
        Self { row, offset: 0 }
    }
}

/// One line of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// A row of the screen, as it is.
    Row(usize),
    /// The line a fold is shown as.
    Folded(Span),
    /// The line before an output, saying how many of its rows were dropped.
    Dropped(usize),
    /// The empty line before a block.
    Gap,
    /// Nothing: the lines run out before the view does.
    Blank,
}

impl Shown {
    /// The row of the screen this shows as it is, if it does.
    pub fn row(self) -> Option<usize> {
        match self {
            Shown::Row(row) => Some(row),
            Shown::Folded(_) | Shown::Dropped(_) | Shown::Gap | Shown::Blank => None,
        }
    }

    /// The row of the screen a press here is on: for a fold its first.
    pub fn pressed(self) -> Option<usize> {
        match self {
            Shown::Folded(span) => Some(span.first),
            _ => self.row(),
        }
    }
}

/// How many lines below the view are drawn: a smooth scroll draws the view
/// up to a row higher, and the pane's height may leave part of a row
/// below the last whole one, so two at most are seen.
pub const ROWS_BELOW: usize = 2;

/// The view: the lines shown, and how far it can scroll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Shown>,
    /// How many lines there are above the view and below it.
    pub above: usize,
    pub below: usize,
    /// The lines after the last, up to [`ROWS_BELOW`], which are drawn
    /// partly.
    pub next: Vec<Shown>,
    /// The lines of the view where a window starts or has ended.
    edges: Vec<usize>,
}

impl View {
    /// Where row `y` of the screen is in the view, if it is shown there as
    /// it is.
    pub fn index_of(&self, y: usize) -> Option<usize> {
        self.rows.iter().position(|shown| shown.row() == Some(y))
    }

    /// Whether this is the emulator's viewport from `top` as it is.
    pub fn is_viewport(&self, top: usize) -> bool {
        self.rows
            .iter()
            .enumerate()
            .all(|(index, shown)| *shown == Shown::Row(top + index))
    }

    /// The rows of the screen to read, in runs of rows next to each other:
    /// each run's first row, how many, and the line of the view it starts at.
    /// A window's rows are runs of their own, as they scroll apart from the
    /// rest and what is drawn in them is cut off at its edges.
    pub fn runs(&self) -> Vec<(usize, usize, usize)> {
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for (index, shown) in self.rows.iter().enumerate() {
            let Some(row) = shown.row() else { continue };
            match runs.last_mut() {
                Some((first, count, at))
                    if *first + *count == row
                        && *at + *count == index
                        && !self.edges.contains(&index) =>
                {
                    *count += 1;
                }
                _ => runs.push((row, 1, index)),
            }
        }
        runs
    }
}

/// A block as laid out: its lines, the empty one before it left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub block: Block,
    pub first: usize,
    pub end: usize,
}

/// A window as laid out: what it shows of which output, and its first line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub span: Span,
    pub top: usize,
    pub rows: usize,
    pub first: usize,
}

impl Window {
    /// How many rows of the output are above the window, and below it.
    pub fn hidden(&self) -> (usize, usize) {
        (
            self.top - self.span.first,
            self.span.last + 1 - (self.top + self.rows),
        )
    }
}

/// A run of lines of one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Segment {
    /// The first line.
    first: usize,
    lines: usize,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Gap,
    Dropped(usize),
    /// Rows of the screen from this one.
    Rows(usize),
    Folded(Span),
}

/// The lines of a whole screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    segments: Vec<Segment>,
    lines: usize,
    pub frames: Vec<Frame>,
    pub windows: Vec<Window>,
    /// The rows left out, in order.
    hidden: Vec<Span>,
    /// The line the view starts at when following the output, while what is
    /// from there on fits in it: the top of a screen cleared.
    start: Option<usize>,
}

impl Layout {
    /// The first `total` rows of the screen, cut as `cuts` says, with no
    /// blocks.
    pub fn rows(total: usize, cuts: Vec<Cut>, dropped: &[Dropped]) -> Self {
        let mut layout = Self::default();
        layout.push_rows(0..total, &in_order(cuts), dropped);
        layout
    }

    /// `blocks`, in order, cut as `cuts` says. `start` is the first row
    /// of the block the screen was cleared for: it stays at the top of the
    /// view until what follows fills it.
    pub fn blocks(
        blocks: &[Block],
        cuts: Vec<Cut>,
        dropped: &[Dropped],
        start: Option<usize>,
    ) -> Self {
        let cuts = in_order(cuts);
        let mut layout = Self::default();
        for block in blocks {
            // Where a block starts, its empty line does.
            if start == Some(block.rows.first) {
                layout.start = Some(layout.lines);
            }
            layout.push(1, Kind::Gap);
            let first = layout.lines;
            layout.push_rows(block.rows.first..block.rows.last + 1, &cuts, dropped);
            layout.frames.push(Frame {
                block: *block,
                first,
                end: layout.lines,
            });
        }
        // For the bottom edge of the last one.
        layout.push(1, Kind::Gap);
        layout
    }

    fn push(&mut self, lines: usize, kind: Kind) {
        if lines > 0 {
            self.segments.push(Segment {
                first: self.lines,
                lines,
                kind,
            });
            self.lines += lines;
        }
    }

    /// Rows of the screen, cut where `cuts`, which are in order, say. This is
    /// called for each block with the cuts of them all, so it looks only at
    /// those within `rows`.
    fn push_rows(&mut self, rows: Range<usize>, cuts: &[Cut], dropped: &[Dropped]) {
        let mut y = rows.start;
        let from = cuts.partition_point(|cut| cut.span().first < rows.start);
        for cut in &cuts[from..] {
            let span = cut.span();
            if span.first >= rows.end {
                break;
            }
            if span.first < y || span.last >= rows.end {
                continue;
            }
            self.push_run(y..span.first, dropped);
            self.push_dropped(span.first, dropped);
            match *cut {
                Cut::Folded(span) => self.push(1, Kind::Folded(span)),
                Cut::Hidden(span) => self.hidden.push(span),
                Cut::Window { span, top, rows } => {
                    let rows = rows.clamp(1, span.rows());
                    let top = top.clamp(span.first, span.last + 1 - rows);
                    self.windows.push(Window {
                        span,
                        top,
                        rows,
                        first: self.lines,
                    });
                    self.push(rows, Kind::Rows(top));
                }
            }
            y = span.last + 1;
        }
        self.push_run(y..rows.end, dropped);
    }

    /// Rows of the screen none of which is cut.
    fn push_run(&mut self, rows: Range<usize>, dropped: &[Dropped]) {
        let mut from = rows.start;
        let mut starts: Vec<usize> = dropped.iter().map(|dropped| dropped.row).collect();
        starts.retain(|row| rows.contains(row));
        starts.sort_unstable();
        for row in starts {
            self.push(row - from, Kind::Rows(from));
            self.push_dropped(row, dropped);
            from = row;
        }
        self.push(rows.end.saturating_sub(from), Kind::Rows(from));
    }

    /// The line before row `row`, if rows were dropped there.
    fn push_dropped(&mut self, row: usize, dropped: &[Dropped]) {
        if let Some(dropped) = dropped.iter().find(|dropped| dropped.row == row) {
            self.push(1, Kind::Dropped(dropped.rows));
        }
    }

    /// The window on the output that row `y` of the screen is in.
    pub fn window_at(&self, y: usize) -> Option<Window> {
        let after = self
            .windows
            .partition_point(|window| window.span.first <= y);
        let window = self.windows[..after].last()?;
        window.span.contains(y).then_some(*window)
    }

    /// The fold row `y` of the screen is in.
    pub fn fold_at(&self, y: usize) -> Option<Span> {
        match self.segment_of(y)?.kind {
            Kind::Folded(span) if span.contains(y) => Some(span),
            _ => None,
        }
    }

    /// Whether row `y` of the screen is one left out.
    fn is_hidden(&self, y: usize) -> bool {
        let after = self.hidden.partition_point(|span| span.first <= y);
        self.hidden[..after]
            .last()
            .is_some_and(|span| span.contains(y))
    }

    /// The last segment that starts at or before row `y` of the screen.
    fn segment_of(&self, y: usize) -> Option<Segment> {
        let first = |segment: &Segment| match segment.kind {
            Kind::Rows(first) | Kind::Folded(Span { first, .. }) => Some(first),
            Kind::Gap | Kind::Dropped(_) => None,
        };
        // One of these is before the rows of the segment after it, so it is
        // looked past.
        let after = self
            .segments
            .partition_point(|segment| first(segment).is_none_or(|first| first <= y));
        self.segments[..after]
            .iter()
            .rev()
            .copied()
            .find(|segment| first(segment).is_some_and(|first| first <= y))
    }

    /// The line row `y` of the screen is on, or for a row not shown, the
    /// nearest one: its fold's, its window's first or last, or for one left
    /// out the next that is shown.
    pub fn line_of(&self, y: usize) -> usize {
        if let Some(window) = self.window_at(y) {
            let shown = y.clamp(window.top, window.top + window.rows - 1);
            return window.first + (shown - window.top);
        }
        if self.is_hidden(y) {
            let before = self.segment_of(y);
            let after = before.map_or(0, |segment| segment.first + segment.lines);
            let shows = |line: &usize| self.shown(*line).pressed().is_some();
            let last = self.lines.saturating_sub(1);
            return (after..self.lines).find(shows).unwrap_or(last);
        }
        match self.segment_of(y) {
            Some(Segment {
                first,
                lines,
                kind: Kind::Rows(row),
            }) => first + (y - row).min(lines - 1),
            Some(segment) => segment.first,
            None => 0,
        }
    }

    /// The line row `y` of the screen is on, if it is shown.
    pub fn line_if_shown(&self, y: usize) -> Option<usize> {
        let line = self.line_of(y);
        (self.shown(line).pressed() == Some(y)).then_some(line)
    }

    /// What line `line` shows.
    pub fn shown(&self, line: usize) -> Shown {
        let after = self
            .segments
            .partition_point(|segment| segment.first <= line);
        let Some(segment) = self.segments[..after].last() else {
            return Shown::Blank;
        };
        let within = line - segment.first;
        if within >= segment.lines {
            return Shown::Blank;
        }
        match segment.kind {
            Kind::Gap => Shown::Gap,
            Kind::Dropped(rows) => Shown::Dropped(rows),
            Kind::Rows(row) => Shown::Row(row + within),
            Kind::Folded(span) => Shown::Folded(span),
        }
    }

    /// Line `line`, to find again once the layout has changed.
    pub fn place(&self, line: usize) -> Place {
        match self.shown(line) {
            Shown::Row(y) => match self.window_at(y) {
                Some(window) => Place {
                    row: window.span.first,
                    offset: (line - window.first) as isize,
                },
                None => Place::row(y),
            },
            Shown::Folded(span) => Place::row(span.first),
            Shown::Gap | Shown::Dropped(_) => match self.shown(line + 1).pressed() {
                // The block may start with a window, when its prompt is gone.
                Some(y) => Place {
                    row: self.window_at(y).map_or(y, |window| window.span.first),
                    offset: -1,
                },
                // The one after the last block.
                None if line > 0 => {
                    let before = self.place(line - 1);
                    Place {
                        offset: before.offset + 1,
                        ..before
                    }
                }
                None => Place::row(0),
            },
            Shown::Blank => Place::row(0),
        }
    }

    /// The line a place is at now.
    fn line_at(&self, place: Place) -> usize {
        let (line, last) = match self.window_at(place.row) {
            Some(window) if window.span.first == place.row => {
                (window.first, window.first + window.rows - 1)
            }
            _ => (self.line_of(place.row), self.lines.saturating_sub(1)),
        };
        // A place in a window since folded is on its line.
        let last = if self.fold_at(place.row).is_some() {
            line
        } else {
            last
        };
        line.saturating_add_signed(place.offset).min(last)
    }

    /// Let the view start as far down as at `place`, with nothing under the
    /// last line.
    pub fn hold(&mut self, place: Place) {
        self.start = self.start.max(Some(self.line_at(place)));
    }

    /// The first line of a view of `rows` lines that follows the output.
    fn last_top(&self, rows: usize) -> usize {
        self.lines.saturating_sub(rows).max(self.start.unwrap_or(0))
    }

    /// The view of `rows` lines with `top` at its top. Where that leaves
    /// fewer than the view has, it is the last ones.
    pub fn view(&self, rows: usize, top: Top) -> View {
        let last_top = self.last_top(rows);
        let first = match top {
            Top::Bottom => last_top,
            Top::At(place) => self.line_at(place).min(last_top),
        };
        let end = first + rows;
        View {
            rows: (first..end).map(|line| self.shown(line)).collect(),
            above: first,
            below: last_top - first,
            next: (end..(end + ROWS_BELOW).min(self.lines))
                .map(|line| self.shown(line))
                .collect(),
            edges: self
                .windows
                .iter()
                .flat_map(|window| [window.first, window.first + window.rows])
                .filter(|line| (first..end).contains(line))
                .map(|line| line - first)
                .collect(),
        }
    }

    /// The top of the view that starts at `line`, or as near it as it can.
    pub fn top(&self, rows: usize, line: usize) -> Top {
        if line >= self.last_top(rows) {
            Top::Bottom
        } else {
            Top::At(self.place(line))
        }
    }

    /// Where the view's top goes to scroll by `lines`; negative goes back.
    pub fn scrolled(&self, rows: usize, top: Top, lines: isize) -> Top {
        let first = self.view(rows, top).above;
        self.top(rows, first.saturating_add_signed(lines))
    }
}

/// `cuts` in order, leaving out one that overlaps another before it.
fn in_order(mut cuts: Vec<Cut>) -> Vec<Cut> {
    cuts.sort_by_key(|cut| cut.span().first);
    let mut kept: Vec<Cut> = Vec::with_capacity(cuts.len());
    for cut in cuts {
        let span = cut.span();
        if span.last >= span.first
            && kept
                .last()
                .is_none_or(|before| before.span().last < span.first)
        {
            kept.push(cut);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLD: Span = Span { first: 5, last: 9 };

    fn at(row: usize) -> Top {
        Top::At(Place::row(row))
    }

    /// Twenty rows, the output on rows 5 to 9 folded.
    fn folded() -> Layout {
        Layout::rows(20, vec![Cut::Folded(FOLD)], &[])
    }

    #[test]
    fn with_nothing_cut_the_view_is_the_viewport() {
        let view = Layout::rows(20, Vec::new(), &[]).view(5, at(3));
        assert!(view.is_viewport(3));
        assert_eq!((view.above, view.below), (3, 12));
        assert_eq!(view.next, [Shown::Row(8), Shown::Row(9)]);
        assert_eq!(view.runs(), [(3, 5, 0)]);
    }

    #[test]
    fn a_fold_shows_as_one_line_and_hides_the_rest() {
        let view = folded().view(5, at(3));
        assert_eq!(
            view.rows,
            [
                Shown::Row(3),
                Shown::Row(4),
                Shown::Folded(FOLD),
                Shown::Row(10),
                Shown::Row(11)
            ]
        );
        // Sixteen lines are left: four rows hidden.
        assert_eq!((view.above, view.below), (3, 8));
        assert_eq!(view.runs(), [(3, 2, 0), (10, 2, 3)]);
        assert_eq!(view.index_of(10), Some(3));
        assert_eq!(view.index_of(7), None);
    }

    /// The row at the view's top hidden in a fold: it starts at its line.
    #[test]
    fn a_top_inside_a_fold_starts_at_its_line() {
        let view = folded().view(5, at(7));
        assert_eq!(view.rows[0], Shown::Folded(FOLD));
        assert_eq!(view.above, 5);
    }

    #[test]
    fn too_few_lines_left_end_in_blanks() {
        let span = Span { first: 1, last: 4 };
        let view = Layout::rows(6, vec![Cut::Folded(span)], &[]).view(5, Top::Bottom);
        assert_eq!(
            view.rows,
            [
                Shown::Row(0),
                Shown::Folded(span),
                Shown::Row(5),
                Shown::Blank,
                Shown::Blank
            ]
        );
        assert_eq!((view.above, view.below), (0, 0));
    }

    #[test]
    fn scrolling_counts_the_folded_line_as_one() {
        let layout = folded();
        assert_eq!(layout.scrolled(5, at(4), 1), at(5));
        assert_eq!(layout.scrolled(5, at(5), 1), at(10));
        assert_eq!(layout.scrolled(5, at(10), -1), at(5));
        // Sixteen lines, so the view can start eleven down at most.
        assert_eq!(layout.scrolled(5, at(0), 11), Top::Bottom);
        assert_eq!(layout.scrolled(5, at(0), 10), at(14));
        assert_eq!(layout.scrolled(5, Top::Bottom, -100), at(0));
    }

    #[test]
    fn overlapping_cuts_keep_the_first() {
        let first = Span { first: 3, last: 8 };
        let layout = Layout::rows(
            20,
            vec![Cut::Folded(Span { first: 6, last: 12 }), Cut::Folded(first)],
            &[],
        );
        assert_eq!(layout.fold_at(3), Some(first));
        assert_eq!(layout.line_if_shown(7), None);
        assert_eq!(layout.line_if_shown(9), Some(4));
    }

    /// Two commands: a prompt on row 0 with output on 1 to 10, of which a
    /// window shows four rows from `top`; then one on row 11 with none.
    fn blocks(top: usize) -> Layout {
        let output = Span { first: 1, last: 10 };
        Layout::blocks(
            &[
                Block {
                    rows: Span { first: 0, last: 10 },
                    output: Some(output),
                },
                Block {
                    rows: Span {
                        first: 11,
                        last: 11,
                    },
                    output: None,
                },
            ],
            vec![Cut::Window {
                span: output,
                top,
                rows: 4,
            }],
            &[],
            None,
        )
    }

    #[test]
    fn blocks_have_an_empty_line_before_them() {
        let layout = blocks(7);
        let view = layout.view(10, Top::Bottom);
        assert_eq!(
            view.rows,
            [
                Shown::Gap,
                Shown::Row(0),
                Shown::Row(7),
                Shown::Row(8),
                Shown::Row(9),
                Shown::Row(10),
                Shown::Gap,
                Shown::Row(11),
                Shown::Gap,
                Shown::Blank
            ]
        );
        let lines: Vec<_> = layout
            .frames
            .iter()
            .map(|frame| (frame.first, frame.end))
            .collect();
        assert_eq!(lines, [(1, 6), (7, 8)]);
        assert_eq!(layout.windows[0].hidden(), (6, 0));
    }

    /// Rows left out have no line, and are found at the next one shown: not
    /// in the block before.
    #[test]
    fn rows_left_out_have_no_line() {
        let block = |first, last, output| Block {
            rows: Span { first, last },
            output: Some(Span {
                first: output,
                last,
            }),
        };
        let layout = Layout::blocks(
            &[block(0, 3, 2), block(4, 8, 7)],
            vec![
                Cut::Hidden(Span { first: 0, last: 0 }),
                Cut::Hidden(Span { first: 4, last: 4 }),
                Cut::Hidden(Span { first: 6, last: 6 }),
            ],
            &[],
            None,
        );
        let view = layout.view(9, Top::Bottom);
        let rows: Vec<_> = view.rows.iter().map(|shown| shown.row()).collect();
        assert_eq!(
            rows,
            [
                None,
                Some(1),
                Some(2),
                Some(3),
                None,
                Some(5),
                Some(7),
                Some(8),
                None
            ]
        );
        assert_eq!(view.runs(), [(1, 3, 1), (5, 1, 5), (7, 2, 6)]);
        let lines: Vec<_> = [0, 4, 6, 8].map(|y| layout.line_of(y)).into();
        assert_eq!(lines, [1, 5, 6, 7]);
        assert_eq!(layout.line_if_shown(4), None);
        for line in 0..9 {
            assert_eq!(layout.line_at(layout.place(line)), line);
        }
    }

    #[test]
    fn a_window_is_read_apart_from_the_rows_around_it() {
        // At its top it goes on from the command's row.
        let view = blocks(1).view(10, Top::Bottom);
        assert_eq!(view.runs(), [(0, 1, 1), (1, 4, 2), (11, 1, 7)]);
    }

    /// Every line is found again by its place, also once the window under it
    /// has scrolled.
    #[test]
    fn a_place_stays_as_a_window_scrolls() {
        let (before, after) = (blocks(7), blocks(2));
        for line in 0..8 {
            assert_eq!(before.line_at(before.place(line)), line);
            assert_eq!(after.line_at(before.place(line)), line);
        }
    }

    /// A row above what the window shows is at its first line, one below at
    /// its last.
    #[test]
    fn a_row_out_of_a_window_is_at_its_edge() {
        let layout = blocks(4);
        assert_eq!(layout.line_of(1), 2);
        assert_eq!(layout.line_of(5), 3);
        assert_eq!(layout.line_of(10), 5);
        assert_eq!(layout.line_if_shown(1), None);
        assert_eq!(layout.line_if_shown(5), Some(3));
    }

    /// A cleared screen's first row stays at the top of the view, with what
    /// was there before above it.
    #[test]
    fn a_cleared_screen_starts_at_the_top() {
        let block = |first, last| Block {
            rows: Span { first, last },
            output: None,
        };
        let layout = Layout::blocks(&[block(0, 2), block(3, 3)], Vec::new(), &[], Some(3));
        let view = layout.view(4, Top::Bottom);
        assert_eq!(view.rows[..2], [Shown::Gap, Shown::Row(3)]);
        assert_eq!((view.above, view.below), (4, 0));
        assert_eq!(layout.scrolled(4, Top::Bottom, -1), at(2));
    }

    /// The line saying so is right before the output's first one, a window's
    /// too, and is found again by its place.
    #[test]
    fn rows_dropped_take_a_line_before_the_output() {
        let dropped = [Dropped { row: 1, rows: 99 }];
        let output = Span { first: 1, last: 10 };
        let block = Block {
            rows: Span { first: 0, last: 10 },
            output: Some(output),
        };
        let window = Cut::Window {
            span: output,
            top: 7,
            rows: 4,
        };
        for (cuts, first) in [
            (vec![window], Shown::Row(7)),
            (vec![Cut::Folded(output)], Shown::Folded(output)),
            (Vec::new(), Shown::Row(1)),
        ] {
            let layout = Layout::blocks(&[block], cuts, &dropped, None);
            let shown: Vec<_> = (0..4).map(|line| layout.shown(line)).collect();
            assert_eq!(
                shown,
                [Shown::Gap, Shown::Row(0), Shown::Dropped(99), first]
            );
            for line in 0..4 {
                assert_eq!(layout.line_at(layout.place(line)), line);
            }
        }
        let layout = Layout::rows(11, Vec::new(), &dropped);
        assert_eq!(layout.shown(1), Shown::Dropped(99));
        assert_eq!(layout.line_of(1), 2);
    }
}
