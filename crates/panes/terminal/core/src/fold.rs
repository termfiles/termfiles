//! Folding a command's output away: which rows of the screen, with its
//! scrollback, are shown, and where.
//!
//! A fold covers the rows of one command's output. Its first row stays in
//! view, as a line saying how many rows are folded, and the rest are hidden.
//! The view is then the rows left, counted as though the hidden ones were
//! not there: scrolling, the scroll bar and the rows drawn all go by that
//! count. With nothing folded, it is the emulator's own viewport.
//!
//! Nothing here reads the emulator: [`crate::vt`] says where the folds and
//! the viewport are, and does what this works out.

use std::ops::Range;

/// The rows one fold covers, in the screen with its scrollback: the first
/// is shown as the folded line, and the rest are hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: usize,
    pub last: usize,
}

impl Span {
    /// How many rows the fold covers.
    pub fn lines(self) -> usize {
        self.last - self.first + 1
    }

    fn hidden(self) -> Range<usize> {
        self.first + 1..self.last + 1
    }
}

/// Where the emulator's viewport is: following the output at the bottom,
/// or kept on the row at its top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Top {
    Bottom,
    Row(usize),
}

/// One row of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// A row of the screen, as it is.
    Row(usize),
    /// The line a fold is shown as, standing where its first row is.
    Folded(Span),
    /// Nothing: the rows left run out before the view does.
    Blank,
}

impl Shown {
    /// The row of the screen this shows as it is, if it does.
    pub fn row(self) -> Option<usize> {
        match self {
            Shown::Row(row) => Some(row),
            Shown::Folded(_) | Shown::Blank => None,
        }
    }
}

/// How many rows below the view are drawn: a smooth scroll draws the view
/// up to a row higher, and the pane's height may leave part of a row
/// below the last whole one, so two at most are seen.
pub const ROWS_BELOW: usize = 2;

/// The view: the rows shown, and how far it can scroll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Shown>,
    /// How many rows there are above the view and below it, hidden ones
    /// not counted.
    pub above: usize,
    pub below: usize,
    /// The rows shown after the last, up to [`ROWS_BELOW`], which are
    /// drawn partly.
    pub next: Vec<Shown>,
}

impl View {
    /// The emulator's own viewport: `rows` rows from `top`, with nothing
    /// folded.
    pub fn unfolded(top: usize, rows: usize, total: usize) -> Self {
        Folds::default().view(total, rows, Top::Row(top))
    }

    /// Where row `y` of the screen is in the view, if it is shown there as
    /// it is.
    pub fn index_of(&self, y: usize) -> Option<usize> {
        self.rows.iter().position(|shown| shown.row() == Some(y))
    }

    /// Whether this is the emulator's viewport from `top` as it is, with no
    /// row hidden or folded.
    pub fn is_viewport(&self, top: usize) -> bool {
        self.rows
            .iter()
            .enumerate()
            .all(|(index, shown)| *shown == Shown::Row(top + index))
    }

    /// The rows of the screen to read, in runs of rows next to each other:
    /// each run's first row, how many, and the row of the view it starts at.
    pub fn runs(&self) -> Vec<(usize, usize, usize)> {
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for (index, shown) in self.rows.iter().enumerate() {
            let Some(row) = shown.row() else { continue };
            match runs.last_mut() {
                Some((first, count, at)) if *first + *count == row && *at + *count == index => {
                    *count += 1;
                }
                _ => runs.push((row, 1, index)),
            }
        }
        runs
    }
}

/// The folds made, each a [`Span`], in order and none overlapping another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folds {
    spans: Vec<Span>,
}

impl Folds {
    /// Folds over these spans, put in order. One that overlaps another
    /// before it is left out.
    pub fn new(mut spans: Vec<Span>) -> Self {
        spans.sort_by_key(|span| span.first);
        let mut kept: Vec<Span> = Vec::with_capacity(spans.len());
        for span in spans {
            if span.last >= span.first && kept.last().is_none_or(|before| before.last < span.first)
            {
                kept.push(span);
            }
        }
        Self { spans: kept }
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The fold whose line row `y` of the screen is, if it is one.
    pub fn starting_at(&self, y: usize) -> Option<Span> {
        self.spans.iter().copied().find(|span| span.first == y)
    }

    /// How many rows are hidden before row `y` of the screen.
    fn hidden_before(&self, y: usize) -> usize {
        self.spans
            .iter()
            .map(|span| {
                let hidden = span.hidden();
                hidden.end.min(y).saturating_sub(hidden.start)
            })
            .sum()
    }

    fn is_hidden(&self, y: usize) -> bool {
        self.spans.iter().any(|span| span.hidden().contains(&y))
    }

    /// Where row `y` of the screen is counted, hidden rows left out; for a
    /// hidden row, where the line of its fold is.
    fn counted(&self, y: usize) -> usize {
        let y = match self.spans.iter().find(|span| span.hidden().contains(&y)) {
            Some(span) => span.first,
            None => y,
        };
        y - self.hidden_before(y)
    }

    /// The row of the screen counted `n`th, hidden rows left out.
    fn row_counted(&self, n: usize) -> usize {
        let mut y = n;
        for span in &self.spans {
            if span.first < y {
                y += span.hidden().len();
            } else {
                break;
            }
        }
        // A fold's line is counted where its first row is.
        y
    }

    /// Where row `y` of the screen is counted, hidden rows left out, if it
    /// is not hidden itself.
    pub fn counted_if_shown(&self, y: usize) -> Option<usize> {
        (!self.is_hidden(y)).then(|| self.counted(y))
    }

    fn shown(&self, y: usize) -> Shown {
        match self.starting_at(y) {
            Some(span) => Shown::Folded(span),
            None => Shown::Row(y),
        }
    }

    /// The view of `rows` rows of a screen of `total`, with the emulator's
    /// viewport at `top`: from the bottom up when it follows the output,
    /// and otherwise down from the row at its top, or the line of the fold
    /// that row is hidden in. Where that leaves fewer rows than the view
    /// has, the view is the last ones.
    pub fn view(&self, total: usize, rows: usize, top: Top) -> View {
        let counted = total - self.hidden_before(total);
        let last_top = counted.saturating_sub(rows);
        let first = match top {
            Top::Bottom => last_top,
            Top::Row(y) => self.counted(y.min(total.saturating_sub(1))).min(last_top),
        };
        let shown: Vec<Shown> = (first..(first + rows).min(counted))
            .map(|n| self.shown(self.row_counted(n)))
            .chain(std::iter::repeat(Shown::Blank))
            .take(rows)
            .collect();
        let next = (first + rows..(first + rows + ROWS_BELOW).min(counted))
            .map(|n| self.shown(self.row_counted(n)))
            .collect();
        View {
            rows: shown,
            above: first,
            below: counted.saturating_sub(first + rows),
            next,
        }
    }

    /// Where the emulator's viewport goes for the view to scroll by `lines`
    /// rows, hidden ones not counted; negative goes back.
    pub fn scrolled(&self, total: usize, rows: usize, top: Top, lines: isize) -> Top {
        let view = self.view(total, rows, top);
        let last_top = view.above + view.below;
        let first = view.above.saturating_add_signed(lines).min(last_top);
        if first == last_top {
            Top::Bottom
        } else {
            Top::Row(self.row_counted(first))
        }
    }

    /// Whether row `y` of the screen shows in a view at all.
    pub fn shows(&self, y: usize) -> bool {
        !self.is_hidden(y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(view: &View) -> Vec<Shown> {
        view.rows.clone()
    }

    /// Twenty rows, the output on rows 5 to 9 folded.
    fn folded() -> Folds {
        Folds::new(vec![Span { first: 5, last: 9 }])
    }

    #[test]
    fn with_nothing_folded_the_view_is_the_viewport() {
        let view = Folds::default().view(20, 5, Top::Row(3));
        assert!(view.is_viewport(3));
        assert_eq!((view.above, view.below), (3, 12));
        assert_eq!(view.next, [Shown::Row(8), Shown::Row(9)]);
        assert_eq!(view.runs(), vec![(3, 5, 0)]);
    }

    #[test]
    fn a_fold_shows_as_one_line_and_hides_the_rest() {
        let view = folded().view(20, 5, Top::Row(3));
        let span = Span { first: 5, last: 9 };
        assert_eq!(
            rows(&view),
            vec![
                Shown::Row(3),
                Shown::Row(4),
                Shown::Folded(span),
                Shown::Row(10),
                Shown::Row(11)
            ]
        );
        // Sixteen rows are left: four hidden.
        assert_eq!((view.above, view.below), (3, 8));
        assert_eq!(view.runs(), vec![(3, 2, 0), (10, 2, 3)]);
        assert_eq!(view.index_of(10), Some(3));
        assert_eq!(view.index_of(7), None);
    }

    #[test]
    fn at_the_bottom_the_view_reaches_up_past_the_viewport() {
        let folds = Folds::new(vec![Span {
            first: 15,
            last: 17,
        }]);
        let view = folds.view(20, 5, Top::Bottom);
        assert_eq!(
            rows(&view),
            vec![
                Shown::Row(13),
                Shown::Row(14),
                Shown::Folded(Span {
                    first: 15,
                    last: 17
                }),
                Shown::Row(18),
                Shown::Row(19)
            ]
        );
        assert_eq!((view.above, view.below), (13, 0));
        assert!(view.next.is_empty());
    }

    /// The viewport's top hidden in a fold: the view starts at its line.
    #[test]
    fn a_top_inside_a_fold_starts_at_its_line() {
        let view = folded().view(20, 5, Top::Row(7));
        assert_eq!(view.rows[0], Shown::Folded(Span { first: 5, last: 9 }));
        assert_eq!(view.above, 5);
    }

    #[test]
    fn too_few_rows_left_end_in_blanks() {
        let folds = Folds::new(vec![Span { first: 1, last: 4 }]);
        let view = folds.view(6, 5, Top::Bottom);
        assert_eq!(
            rows(&view),
            vec![
                Shown::Row(0),
                Shown::Folded(Span { first: 1, last: 4 }),
                Shown::Row(5),
                Shown::Blank,
                Shown::Blank
            ]
        );
        assert_eq!((view.above, view.below), (0, 0));
    }

    #[test]
    fn scrolling_counts_the_folded_line_as_one_row() {
        let folds = folded();
        // Down one from row 4 is the fold's line, then the row after it.
        assert_eq!(folds.scrolled(20, 5, Top::Row(4), 1), Top::Row(5));
        assert_eq!(folds.scrolled(20, 5, Top::Row(5), 1), Top::Row(10));
        assert_eq!(folds.scrolled(20, 5, Top::Row(10), -1), Top::Row(5));
        // Sixteen rows left, so the view can start eleven rows down at most.
        assert_eq!(folds.scrolled(20, 5, Top::Row(0), 11), Top::Bottom);
        assert_eq!(folds.scrolled(20, 5, Top::Row(0), 10), Top::Row(14));
        assert_eq!(folds.scrolled(20, 5, Top::Bottom, -100), Top::Row(0));
    }

    #[test]
    fn overlapping_folds_keep_the_first() {
        let folds = Folds::new(vec![
            Span { first: 6, last: 12 },
            Span { first: 3, last: 8 },
        ]);
        assert_eq!(folds.starting_at(3), Some(Span { first: 3, last: 8 }));
        assert_eq!(folds.starting_at(6), None);
        assert!(!folds.shows(7));
        assert!(folds.shows(9));
    }
}
