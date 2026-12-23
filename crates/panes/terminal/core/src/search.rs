//! What is searched for in a terminal, and where it is found.
//!
//! The text of the rows is kept while a search is open. Reading it from the
//! emulator takes most of the time a search does, some 50 ms for a full
//! scrollback, and a row that has gone into the scrollback stays as it is. So
//! only the rows on the emulator's own screen are read and searched again as
//! the program prints.
//!
//! Lines the emulator wrapped over several rows are one line here, so that
//! what goes over the end of a row is found.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

/// Where a row's text is in all of it.
struct Row {
    start: usize,
    end: usize,
    /// Whether it goes on with the line of the row above.
    continues: bool,
}

#[derive(Default)]
pub struct Search {
    /// `None` while nothing is searched for.
    pattern: Option<Regex>,
    text: String,
    rows: Vec<Row>,
    /// What is found, in order.
    matches: Vec<Range<usize>>,
    /// Where the match gone to starts. It stays there when nothing is found
    /// there any more.
    at: usize,
    /// Where the search was started from, or the match last gone to by asking.
    /// The one gone to as something is typed is the nearest from here, however
    /// many letters it was typed in.
    from: usize,
}

impl Search {
    /// How many rows are read.
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Add the next row. For one that goes on with the line above, `blanks` is
    /// how many blank cells there are between the two texts.
    pub fn push(&mut self, text: &str, continues: bool, blanks: usize) {
        if continues {
            self.text.extend(std::iter::repeat_n(' ', blanks));
        } else if !self.rows.is_empty() {
            self.text.push('\n');
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.rows.push(Row {
            start,
            end: self.text.len(),
            continues,
        });
    }

    /// Take out all rows but the first `rows`.
    pub fn truncate(&mut self, rows: usize) {
        if rows >= self.rows.len() {
            return;
        }
        self.rows.truncate(rows);
        let end = self.rows.last().map_or(0, |row| row.end);
        self.text.truncate(end);
        let kept = self.matches.partition_point(|found| found.end <= end);
        self.matches.truncate(kept);
    }

    /// Take out `rows`, moving those after them up. What they start with, and
    /// what comes after them, starts a line.
    pub fn drop_rows(&mut self, rows: Range<usize>) {
        let Some(after) = self.rows.get(rows.end) else {
            return self.truncate(rows.start);
        };
        if rows.is_empty() {
            return;
        }
        let cut = self.rows[rows.start].start..after.start;
        self.text.drain(cut.clone());
        self.rows.drain(rows.clone());
        for row in &mut self.rows[rows.start..] {
            row.start -= cut.len();
            row.end -= cut.len();
        }
        let first = self.matches.partition_point(|found| found.end <= cut.start);
        let after = self.matches.partition_point(|found| found.start < cut.end);
        self.matches.drain(first..after);
        for found in &mut self.matches[first..] {
            *found = found.start - cut.len()..found.end - cut.len();
        }
        for place in [&mut self.at, &mut self.from] {
            if *place >= cut.end {
                *place -= cut.len();
            } else {
                *place = (*place).min(cut.start);
            }
        }
    }

    /// Search again from the line that `row` is in.
    pub fn find_from(&mut self, row: usize) {
        let line = { self.rows.iter().take(row + 1) }.rposition(|row| !row.continues);
        let start = line.map_or(0, |line| self.rows[line].start);
        let before = self.matches.partition_point(|found| found.start < start);
        self.matches.truncate(before);
        if let Some(pattern) = &self.pattern {
            let found = pattern.find_iter(&self.text[start..]);
            self.matches
                .extend(found.map(|found| start + found.start()..start + found.end()));
        }
    }

    /// Start from the end of `row`.
    pub fn start_from(&mut self, row: usize) {
        self.from = self.rows.get(row).map_or(self.text.len(), |row| row.end);
        self.at = self.from;
    }

    /// Search for `text`, upper and lower case alike, and go to the nearest
    /// place it is at going back from where the search started.
    pub fn set_text(&mut self, text: &str) {
        let pattern = RegexBuilder::new(&regex::escape(text))
            .case_insensitive(true)
            .build()
            .inspect_err(|err| log::warn!("cannot search for {} bytes: {err}", text.len()));
        self.pattern = pattern.ok().filter(|_| !text.is_empty());
        self.find_from(0);
        let upto = self
            .matches
            .partition_point(|found| found.start <= self.from);
        if let Some(found) = self.matches.get(upto.saturating_sub(1)) {
            self.at = found.start;
        }
    }

    /// Go to the match before the one gone to, or after it; from the last, on
    /// to the first.
    pub fn step(&mut self, back: bool) {
        let to = if back {
            let before = self.matches.partition_point(|found| found.start < self.at);
            self.matches[..before].last().or(self.matches.last())
        } else {
            let upto = self.matches.partition_point(|found| found.start <= self.at);
            self.matches.get(upto).or(self.matches.first())
        };
        if let Some(found) = to {
            self.at = found.start;
            self.from = self.at;
        }
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        self.matches.len()
    }

    /// Which of them is gone to.
    pub fn current(&self) -> Option<usize> {
        self.matches
            .binary_search_by_key(&self.at, |found| found.start)
            .ok()
    }

    /// The row the one gone to starts in.
    pub fn current_row(&self) -> Option<usize> {
        let start = self.matches[self.current()?].start;
        self.rows
            .partition_point(|row| row.start <= start)
            .checked_sub(1)
    }

    /// What is found in `row`: which of its characters, and whether it is the
    /// match gone to.
    pub fn in_row(&self, row: usize) -> impl Iterator<Item = (Range<usize>, bool)> {
        // With the blanks it wraps after.
        let next = self.rows.get(row + 1).filter(|next| next.continues);
        let (start, end) = self.rows.get(row).map_or((0, 0), |row| {
            (row.start, next.map_or(row.end, |next| next.start))
        });
        let first = self.matches.partition_point(|found| found.end <= start);
        let current = self.current();
        let characters = move |upto: usize| self.text[start..upto].chars().count();
        self.matches[first..]
            .iter()
            .enumerate()
            .take_while(move |(_, found)| found.start < end)
            .map(move |(index, found)| {
                let shown = characters(found.start.max(start))..characters(found.end.min(end));
                (shown, current == Some(first + index))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of text; one that starts with `>` goes on with the one above.
    fn of(rows: &[&str]) -> Search {
        let mut search = Search::default();
        for row in rows {
            match row.strip_prefix('>') {
                Some(row) => search.push(row, true, 0),
                None => search.push(row, false, 0),
            }
        }
        search.start_from(rows.len());
        search
    }

    fn found(search: &Search) -> Vec<(usize, Range<usize>)> {
        (0..search.rows())
            .flat_map(|row| search.in_row(row).map(move |(found, _)| (row, found)))
            .collect()
    }

    #[test]
    fn upper_and_lower_case_are_alike_and_nothing_is_special() {
        let mut search = of(&["An ERROR (a.b)", "", "error axb", "ÉTÉ été"]);
        search.set_text("error");
        assert_eq!(found(&search), [(0, 3..8), (2, 0..5)]);
        search.set_text("(A.B)");
        assert_eq!(found(&search), [(0, 9..14)]);
        search.set_text("été");
        assert_eq!(found(&search), [(3, 0..3), (3, 4..7)]);
        search.set_text("");
        assert_eq!(search.count(), 0);
    }

    #[test]
    fn what_wraps_is_found_but_not_over_the_end_of_a_line() {
        let mut search = of(&["say hel", ">lo", "hel", "lo"]);
        search.set_text("hello");
        assert_eq!(found(&search), [(0, 4..7), (1, 0..2)]);
        assert_eq!(search.count(), 1);

        let mut search = Search::default();
        search.push("one", false, 0);
        search.push("two", true, 2);
        search.set_text("one  two");
        assert_eq!(found(&search), [(0, 0..5), (1, 0..3)]);
    }

    #[test]
    fn it_goes_back_from_the_end_and_around() {
        let mut search = of(&["a", "b a", "b", "a"]);
        search.set_text("a");
        assert_eq!((search.current(), search.current_row()), (Some(2), Some(3)));
        search.step(true);
        assert_eq!(search.current_row(), Some(1));
        search.step(true);
        search.step(true);
        assert_eq!(search.current(), Some(2));
        search.step(false);
        assert_eq!(search.current(), Some(0));
    }

    #[test]
    fn typing_on_searches_from_where_it_started() {
        let mut search = of(&["error", "e", "erase", "tail"]);
        search.start_from(2);
        search.set_text("e");
        assert_eq!(search.current_row(), Some(2));
        search.set_text("err");
        assert_eq!(search.current_row(), Some(0));
        search.set_text("errx");
        assert_eq!(search.current(), None);
        search.set_text("er");
        assert_eq!(search.current_row(), Some(2));
        // With none before it, the first after it.
        search.set_text("tail");
        assert_eq!(search.current_row(), Some(3));
    }

    #[test]
    fn rows_go_and_come_with_what_is_found_in_them() {
        let mut search = of(&["x1", "a", "x2", "x3", ">x4", "x5"]);
        search.set_text("x");
        search.step(true);
        assert_eq!(search.current(), Some(3));
        search.drop_rows(0..1);
        assert_eq!((search.count(), search.current()), (4, Some(2)));
        assert_eq!(search.current_row(), Some(3));
        search.drop_rows(1..2);
        assert_eq!((search.count(), search.current_row()), (3, Some(2)));

        // The last row is read again, and one comes after it.
        search.truncate(2);
        search.push("yx", true, 0);
        search.push("x", false, 0);
        search.find_from(2);
        assert_eq!(found(&search), [(1, 0..1), (2, 1..2), (3, 0..1)]);
        search.drop_rows(0..9);
        assert_eq!((search.rows(), search.count()), (0, 0));
    }
}
