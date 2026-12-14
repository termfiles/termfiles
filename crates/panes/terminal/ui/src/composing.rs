//! Text being composed in an input method, laid on the grid where it will
//! be typed: from the cursor on, wrapped at the right edge as a shell's line
//! is. It is only drawn, over what is there; the child gets it once it is
//! committed.

use unicode_width::UnicodeWidthChar as _;

/// Composing text, on the grid.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Composed {
    /// Top to bottom; never empty.
    pub rows: Vec<ComposedRow>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ComposedRow {
    pub row: u16,
    /// The first column of its text, and the one past the last.
    pub start: u16,
    pub end: u16,
    pub text: String,
}

impl Composed {
    /// Lay `text` from the cell `at`, a column and a row, on a grid of
    /// `cols` by `rows`. Past the grid's last row it is all moved up, so
    /// that its end, where it is being typed, is seen. `None` if there is
    /// nothing to draw.
    pub fn lay(text: &str, at: (u16, u16), cols: u16, rows: u16) -> Option<Self> {
        let (col, first_row) = at;
        let mut laid = vec![(col, col, String::new())];
        for c in text.chars() {
            // A control character has no width, and nothing to draw.
            let Some(width) = c.width() else { continue };
            let width = width as u16;
            let (_, end, _) = laid.last()?;
            if end + width > cols {
                if width > cols {
                    return None;
                }
                laid.push((0, 0, String::new()));
            }
            let (_, end, line) = laid.last_mut()?;
            *end += width;
            line.push(c);
        }
        let past = (usize::from(first_row) + laid.len()).saturating_sub(usize::from(rows));
        let rows: Vec<_> = laid
            .into_iter()
            .enumerate()
            .filter(|(_, (_, _, text))| !text.is_empty())
            .filter_map(|(below, (start, end, text))| {
                let row = (usize::from(first_row) + below).checked_sub(past)?;
                Some(ComposedRow {
                    row: row as u16,
                    start,
                    end,
                    text,
                })
            })
            .collect();
        (!rows.is_empty()).then_some(Self { rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid(text: &str, at: (u16, u16)) -> Vec<(u16, u16, u16, String)> {
        Composed::lay(text, at, 10, 4).map_or_else(Vec::new, |composed| {
            composed
                .rows
                .into_iter()
                .map(|row| (row.row, row.start, row.end, row.text))
                .collect()
        })
    }

    #[test]
    fn it_starts_at_the_cursor_and_a_wide_character_takes_two_cells() {
        assert_eq!(laid("にほn", (2, 1)), [(1, 2, 7, "にほn".into())]);
        // A mark combined with the character before it takes none.
        assert_eq!(laid("か\u{3099}", (0, 0)), [(0, 0, 2, "か\u{3099}".into())]);
    }

    #[test]
    fn it_wraps_at_the_edge_without_halving_a_character() {
        assert_eq!(
            laid("にほんご", (5, 0)),
            [(0, 5, 9, "にほ".into()), (1, 0, 4, "んご".into())]
        );
        // Not even the first of it fits beside the cursor.
        assert_eq!(laid("に", (9, 0)), [(1, 0, 2, "に".into())]);
    }

    #[test]
    fn past_the_last_row_it_moves_up_to_show_its_end() {
        assert_eq!(
            laid("にほんご", (5, 3)),
            [(2, 5, 9, "にほ".into()), (3, 0, 4, "んご".into())]
        );
        // More than the whole grid: its start is what is left out.
        let rows = laid(&"あ".repeat(24), (0, 0));
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3], (3, 0, 8, "ああああ".into()));
    }

    #[test]
    fn nothing_composed_is_nothing_drawn() {
        assert_eq!(Composed::lay("", (3, 1), 10, 4), None);
        assert_eq!(Composed::lay("に", (0, 0), 1, 4), None);
    }
}
