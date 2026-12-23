//! Folding the output of a command away, and unfolding it.

use libghostty_vt::screen::TrackedGridRef;
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};
use termfiles_terminal_protocol::Foldable;

use super::{Vt, tracked_row};
use crate::layout::{Shown, Span};

/// A command's output folded away, kept by its first cell and its last.
pub(super) struct Fold {
    pub(super) first: TrackedGridRef,
    pub(super) last: TrackedGridRef,
    /// Whether it is unfolded for now, for what is searched for in it to be
    /// seen.
    pub(super) opened: bool,
}

/// The rows a fold covers now.
pub(super) fn fold_span(fold: &Fold) -> Option<Span> {
    Some(Span {
        first: tracked_row(&fold.first)?,
        last: tracked_row(&fold.last)?,
    })
}

impl Vt {
    /// What [`Self::toggle_fold`] would do at this row of the view.
    pub fn foldable_at(&self, row: u16) -> Option<Foldable> {
        match self.pointed().rows.get(usize::from(row))? {
            Shown::Folded(_) => Some(Foldable::Unfold),
            Shown::Row(y) => self.output_span(*y).map(|_| Foldable::Fold),
            Shown::Dropped(_) | Shown::Gap | Shown::Blank => None,
        }
    }

    /// Fold the output of the command at this row of the view, or unfold
    /// the fold shown there.
    pub fn toggle_fold(&mut self, row: u16) {
        match self.pointed().rows.get(usize::from(row)).copied() {
            Some(Shown::Folded(span)) => self.unfold(span),
            Some(Shown::Row(y)) => self.fold_output_at(y),
            Some(Shown::Dropped(_) | Shown::Gap | Shown::Blank) | None => {}
        }
    }

    /// Fold the output of the last command; see [`Self::last_output`].
    pub fn fold_last_output(&mut self) {
        if let Some(y) = self.last_output_row() {
            self.fold_output_at(y);
        }
    }

    /// Unfold every fold.
    pub fn unfold_all(&mut self) {
        self.redraw |= !self.folds.is_empty();
        self.folds.clear();
    }

    /// The rows of the output that row `y` of the screen is in, if it can
    /// be folded: it takes more than one row, and is not folded already.
    fn output_span(&self, y: usize) -> Option<Span> {
        let selection = self.output_at(y)?;
        let row = |grid| {
            self.terminal
                .point_from_grid_ref(&grid, PointSpace::Screen)
                .ok()
                .flatten()
                .map(|point| point.y as usize)
        };
        let span = Span {
            first: row(selection.start())?,
            last: row(selection.end())?,
        };
        let overlaps = self
            .folded_spans()
            .iter()
            .any(|fold| fold.first <= span.last && span.first <= fold.last);
        (span.last > span.first && !overlaps).then_some(span)
    }

    fn fold_output_at(&mut self, y: usize) {
        let Some(span) = self.output_span(y) else {
            return;
        };
        let track = |y: usize, x: u16| {
            let y = u32::try_from(y).ok()?;
            self.terminal
                .track_grid_ref(Point::Screen(PointCoordinate { x, y }))
                .ok()
        };
        let last_col = self.terminal.cols().unwrap_or(1).max(1) - 1;
        if let (Some(first), Some(last)) = (track(span.first, 0), track(span.last, last_col)) {
            // One unfolded for now is folded for good.
            self.folds
                .retain(|fold| fold_span(fold).is_none_or(|fold| !fold.contains(span.first)));
            self.folds.push(Fold {
                first,
                last,
                opened: false,
            });
            self.redraw = true;
        }
    }

    fn unfold(&mut self, span: Span) {
        self.folds
            .retain(|fold| fold_span(fold).is_none_or(|fold| fold.first != span.first));
        self.redraw = true;
    }

    /// The folds as rows of the screen.
    pub(super) fn folded_spans(&self) -> Vec<Span> {
        self.folds
            .iter()
            .filter(|fold| !fold.opened)
            .filter_map(fold_span)
            .collect()
    }
}
