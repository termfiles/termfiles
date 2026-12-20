//! Rows moving from where they were to where they are, when a fold changes
//! the view all at once.
//!
//! Each row of a view says which rows of the screen it shows
//! ([`Screen::shows`](termfiles_terminal_protocol::Screen::shows)), so a
//! row is found in the view before by what it shows:
//!
//! - A row in both views moves from its old place to its new one.
//! - A row that was folded comes out of the folded line it was in,
//!   fading in, and one going into a fold goes into its folded line,
//!   fading out; so does a folded line that unfolds, where its first row
//!   comes.
//! - So does a row hidden in an output of which only some is shown, at the
//!   edge of the rows shown.
//! - A row outside one of the views slides in or out past its edge, from or
//!   to where it would be, counted from the nearest row that is in it.
//!
//! The rows going are drawn from the view as it was, and the rest from the
//! view as it is.

/// Where a row is drawn while it moves, in rows from the top of the view,
/// and how opaque.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowMove {
    pub at: f32,
    pub alpha: f32,
}

/// The way of each row between two views.
#[derive(Clone, Debug, PartialEq)]
pub struct Moves {
    /// For each row of the view as it is.
    coming: Vec<Path>,
    /// For each row of the view as it was: `None` for one the view as it is
    /// shows too.
    going: Vec<Option<Path>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Path {
    from: f32,
    to: f32,
    /// Whether it fades: in for a row coming, out for one going.
    fades: bool,
}

impl Path {
    fn at(&self, done: f32, coming: bool) -> RowMove {
        let alpha = match (self.fades, coming) {
            (false, _) => 1.0,
            (true, true) => done,
            (true, false) => 1.0 - done,
        };
        RowMove {
            at: self.from + (self.to - self.from) * done,
            alpha,
        }
    }
}

/// Where row `y` of the screen is in a view, in rows from its top, and
/// whether it is folded there (in a folded line, and not its first row).
/// The rows of a folded output are spread over its line, the first at its
/// top. A row the view does not show is counted from the nearest row that
/// it does. `None` if the view shows nothing.
fn place(view: &[Option<(usize, usize)>], y: usize) -> Option<(f32, bool)> {
    let shown = view
        .iter()
        .enumerate()
        .filter_map(|(row, shows)| Some((row as f32, (*shows)?)));
    let mut above = None;
    let mut below = None;
    for (row, (first, last)) in shown {
        if (first..=last).contains(&y) {
            let within = (y - first) as f32 / (last - first + 1) as f32;
            return Some((row + within, y != first));
        }
        if last < y {
            above = Some((row, last));
        } else if below.is_none() {
            below = Some((row, first));
        }
    }
    match (above, below) {
        // Between two rows next to each other: one of an output only some
        // is shown of. It comes from between them, as from a fold.
        (Some((row, _)), Some(_)) => Some((row + 1.0, true)),
        (Some((row, last)), _) => Some((row + (y - last) as f32, false)),
        (None, Some((row, first))) => Some((row - (first - y) as f32, false)),
        (None, None) => None,
    }
}

impl Moves {
    /// The way from `before` to `after`, as [`Screen::shows`] gives each
    /// view. `None` when either shows nothing, or nothing moves.
    ///
    /// [`Screen::shows`]: termfiles_terminal_protocol::Screen::shows
    pub fn new(
        before: &[Option<(usize, usize)>],
        after: &[Option<(usize, usize)>],
    ) -> Option<Self> {
        if before == after {
            return None;
        }
        let coming = after
            .iter()
            .enumerate()
            .map(|(row, shows)| {
                let to = row as f32;
                let Some((first, _)) = shows else {
                    return Some(Path {
                        from: to,
                        to,
                        fades: false,
                    });
                };
                let (from, folded) = place(before, *first)?;
                Some(Path {
                    from,
                    to,
                    fades: folded,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let last_row = after.len().saturating_sub(1) as f32;
        let going = before
            .iter()
            .enumerate()
            .map(|(row, shows)| {
                let (first, _) = (*shows)?;
                if after.contains(shows) {
                    return None;
                }
                let (to, _) = place(after, first)?;
                // Going into a fold, or a folded line unfolding, it fades
                // where it goes; one leaving the view slides out whole.
                let fades = (0.0..=last_row).contains(&to);
                Some(Path {
                    from: row as f32,
                    to,
                    fades,
                })
            })
            .collect();
        Some(Self { coming, going })
    }

    /// Each row of the view as it is, `done` of the way (0 to 1) there.
    pub fn coming(&self, done: f32) -> Vec<RowMove> {
        self.coming.iter().map(|path| path.at(done, true)).collect()
    }

    /// Each row of the view as it was that is going, `done` of the way
    /// there; `None` for one still in view, which is drawn as it is.
    pub fn going(&self, done: f32) -> Vec<Option<RowMove>> {
        self.going
            .iter()
            .map(|path| path.map(|path| path.at(done, false)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(range: std::ops::Range<usize>) -> Vec<Option<(usize, usize)>> {
        range.map(|y| Some((y, y))).collect()
    }

    /// Folding rows 2 to 5 of a view of rows 0 to 7: the rows below come up,
    /// and rows from below the view come into it.
    #[test]
    fn folding_brings_the_rows_below_up() {
        let before = rows(0..8);
        let mut after = rows(0..2);
        after.push(Some((2, 5)));
        after.extend(rows(6..11));
        let moves = Moves::new(&before, &after).expect("moves");

        let start = moves.coming(0.0);
        assert_eq!(
            start[1],
            RowMove {
                at: 1.0,
                alpha: 1.0
            },
            "stays"
        );
        assert_eq!(
            start[2],
            RowMove {
                at: 2.0,
                alpha: 1.0
            },
            "the fold's first row"
        );
        assert_eq!(start[3].at, 6.0, "row 6 comes up from where it was");
        assert_eq!(start[7].at, 10.0, "row 10 from below the view");
        let end = moves.coming(1.0);
        assert!(end.iter().enumerate().all(|(row, at)| at.at == row as f32));

        let going = moves.going(0.0);
        assert_eq!(going[1], None);
        assert_eq!(going[6], None, "still in view, lower down");
        // Rows 3 to 5 go into the folded line, spread over it, fading.
        let into = moves.going(1.0);
        assert_eq!(
            into[3],
            Some(RowMove {
                at: 2.25,
                alpha: 0.0
            })
        );
        assert_eq!(
            into[5],
            Some(RowMove {
                at: 2.75,
                alpha: 0.0
            })
        );
        // Row 2 too: the folded line is drawn where it was.
        assert_eq!(
            into[2],
            Some(RowMove {
                at: 2.0,
                alpha: 0.0
            })
        );
    }

    /// Unfolding: the folded rows come out of their line, fading in, and
    /// the rows below go down, past the bottom.
    #[test]
    fn unfolding_spreads_the_rows_out_of_their_line() {
        let mut before = rows(0..2);
        before.push(Some((2, 5)));
        before.extend(rows(6..11));
        let after = rows(0..8);
        let moves = Moves::new(&before, &after).expect("moves");

        let start = moves.coming(0.0);
        assert_eq!(
            start[2],
            RowMove {
                at: 2.0,
                alpha: 1.0
            },
            "the first row"
        );
        assert_eq!(
            start[4],
            RowMove {
                at: 2.5,
                alpha: 0.0
            },
            "out of the line"
        );
        assert_eq!(start[6].at, 3.0, "row 6 from just below the line");

        let going = moves.going(0.5);
        assert_eq!(
            going[2].map(|row| (row.at, row.alpha)),
            Some((2.0, 0.5)),
            "the line fades"
        );
        assert_eq!(
            going[7].map(|row| (row.at, row.alpha)),
            Some((8.5, 1.0)),
            "row 10 goes off"
        );
        assert_eq!(going[3], None, "row 6 is still in view");
    }

    /// Showing all of an output of which rows 4 and 5 were shown: the others
    /// come out from next to them, fading in.
    #[test]
    fn the_rest_of_an_output_comes_out_from_its_edges() {
        let mut before = rows(0..2);
        before.extend(rows(4..6));
        before.extend(rows(8..10));
        let moves = Moves::new(&before, &rows(0..10)).expect("moves");
        let start = moves.coming(0.0);
        let at = |row: usize| (start[row].at, start[row].alpha);
        assert_eq!((at(2), at(3)), ((2.0, 0.0), (2.0, 0.0)));
        assert_eq!((at(4), at(5)), ((2.0, 1.0), (3.0, 1.0)));
        assert_eq!((at(6), at(8)), ((4.0, 0.0), (4.0, 1.0)));
    }

    #[test]
    fn nothing_moves_between_the_same_views() {
        assert_eq!(Moves::new(&rows(0..5), &rows(0..5)), None);
    }
}
