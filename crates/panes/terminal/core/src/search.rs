//! What is searched for in a terminal, and where it is found.
//!
//! The text of the rows is kept while a search is open. Reading it from the
//! emulator takes most of the time a search does, some 50 ms for a full
//! scrollback, and a row that has gone into the scrollback stays as it is. So
//! only the rows on the emulator's own screen are read and searched again as
//! the program prints.
//!
//! Lines the emulator wrapped over several rows are one line here, so that
//! what goes over the end of a row is found. Nothing is found over the end of a
//! line.

use std::ops::Range;

use regex::{Regex, RegexBuilder};
use termfiles_terminal_protocol::Query;

/// How many matches are kept, the last ones: a pattern such as `.` is at every
/// character of a scrollback, which would take seconds to go through.
const MOST: usize = 100_000;

/// How much text is searched at a time, going back from the end until there are
/// [`MOST`] matches.
const PIECE: usize = 64 * 1024;

/// Where a row's text is in all of it.
struct Row {
    start: usize,
    end: usize,
    /// Whether it goes on with the line of the row above.
    continues: bool,
}

struct Pattern {
    regex: Regex,
    /// Whether each line has to be searched on its own: the pattern could match
    /// a line's end, or is about where a line starts or ends.
    by_line: bool,
}

impl Pattern {
    fn new(query: &Query) -> Result<Option<Self>, regex::Error> {
        if query.text.is_empty() {
            return Ok(None);
        }
        let text = if query.is_regex {
            query.text.clone()
        } else {
            regex::escape(&query.text)
        };
        let regex = RegexBuilder::new(&text)
            .case_insensitive(!query.match_case)
            .build()?;
        Ok(Some(Self {
            regex,
            by_line: query.is_regex,
        }))
    }

    /// Where it is in `text`, whole lines. A match of nothing is none.
    fn find_in(&self, text: &str, mut found: impl FnMut(Range<usize>)) {
        let mut find = |start: usize, text: &str| {
            for it in self.regex.find_iter(text).filter(|it| !it.is_empty()) {
                found(start + it.start()..start + it.end());
            }
        };
        if !self.by_line {
            return find(0, text);
        }
        let mut start = 0;
        for line in text.split('\n') {
            find(start, line);
            start += line.len() + 1;
        }
    }
}

/// What is wrong with a pattern, without the drawing of where.
fn told(err: &regex::Error) -> String {
    let text = err.to_string();
    let last = text.rsplit("error: ").next().unwrap_or(&text);
    last.trim().to_string()
}

#[derive(Default)]
pub struct Search {
    /// `None` while nothing is searched for.
    pattern: Option<Pattern>,
    /// What is wrong with what is asked for.
    problem: Option<String>,
    /// The rows searched, if not all of them.
    within: Option<Range<usize>>,
    text: String,
    rows: Vec<Row>,
    /// What is found, in order.
    matches: Vec<Range<usize>>,
    /// Whether there is more before them, which was not kept.
    has_more: bool,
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
        if let Some(within) = &mut self.within {
            let moved = |row: usize| match row {
                row if row >= rows.end => row - rows.len(),
                row => row.min(rows.start),
            };
            *within = moved(within.start)..moved(within.end);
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
        let first = line.unwrap_or(0);
        let start = self.rows.get(first).map_or(0, |row| row.start);
        let before = self.matches.partition_point(|found| found.start < start);
        self.matches.truncate(before);
        self.has_more &= first > 0;
        let rows = self.within.clone().unwrap_or(0..self.rows.len());
        let rows = rows.start.max(first)..rows.end.min(self.rows.len());
        if let Some(pattern) = &self.pattern
            && !rows.is_empty()
        {
            let start = self.rows[rows.start].start;
            let text = &self.text[start..self.rows[rows.end - 1].end];
            let mut pieces: Vec<Vec<Range<usize>>> = Vec::new();
            let (mut end, mut count) = (text.len(), 0);
            loop {
                // From the start of a line.
                let upto = text.floor_char_boundary(end.saturating_sub(PIECE));
                let from = text[..upto].rfind('\n').map_or(0, |at| at + 1);
                let mut piece = Vec::new();
                pattern.find_in(&text[from..end], |found| {
                    piece.push(start + from + found.start..start + from + found.end);
                });
                count += piece.len();
                pieces.push(piece);
                if from == 0 {
                    break;
                }
                if count >= MOST {
                    self.has_more = true;
                    self.matches.clear();
                    break;
                }
                end = from - 1;
            }
            self.matches.extend(pieces.into_iter().rev().flatten());
            let over = self.matches.len().saturating_sub(MOST);
            self.has_more |= over > 0;
            self.matches.drain(..over);
        }
    }

    /// The rows searched, if not all of them.
    pub fn within(&self) -> Option<Range<usize>> {
        self.within.clone()
    }

    /// Search only these rows, which start and end a line, from now on. Those
    /// before `searched` have been, if they were in the rows before.
    pub fn set_within(&mut self, within: Option<Range<usize>>, searched: usize) {
        let start = |within: &Option<Range<usize>>| within.as_ref().map(|within| within.start);
        let is_same = start(&within) == start(&self.within);
        self.within = within;
        if let Some(within) = &self.within {
            let end = { self.rows.get(within.end) }.map_or(self.text.len(), |row| row.start);
            let kept = self.matches.partition_point(|found| found.end <= end);
            self.matches.truncate(kept);
        }
        self.find_from(if is_same { searched } else { 0 });
    }

    /// What is wrong with what is asked for, if nothing can be found by it.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Start from the end of `row`.
    pub fn start_from(&mut self, row: usize) {
        self.from = self.rows.get(row).map_or(self.text.len(), |row| row.end);
        self.at = self.from;
    }

    /// Search for `query`, and go to the nearest place it is at going back from
    /// where the search started.
    pub fn set_query(&mut self, query: &Query) {
        let pattern = Pattern::new(query);
        self.problem = pattern.as_ref().err().map(told);
        self.pattern = pattern.ok().flatten();
        self.find_from(0);
        self.go_to_nearest();
    }

    /// Go to the nearest match going back from where the search started, or
    /// with none before that, the first.
    pub fn go_to_nearest(&mut self) {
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

    /// Whether there are more, before the first.
    pub fn has_more(&self) -> bool {
        self.has_more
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

    impl Search {
        fn set_text(&mut self, text: &str) {
            self.set_query(&Query {
                text: text.into(),
                ..Query::default()
            });
        }

        fn set_regex(&mut self, text: &str) {
            self.set_query(&Query {
                text: text.into(),
                is_regex: true,
                ..Query::default()
            });
        }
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
    fn upper_and_lower_case_differ_when_asked() {
        let mut search = of(&["Error error"]);
        search.set_query(&Query {
            text: "Error".into(),
            match_case: true,
            is_regex: false,
        });
        assert_eq!(found(&search), [(0, 0..5)]);
    }

    #[test]
    fn a_regular_expression_is_looked_for_in_each_line() {
        let mut search = of(&["a1 b22", "", "c3", ">33 d", "  e"]);
        search.set_regex(r"\w\d+");
        assert_eq!(found(&search), [(0, 0..2), (0, 3..6), (2, 0..2), (3, 0..2)]);
        search.set_regex(r"^\w");
        assert_eq!(found(&search), [(0, 0..1), (2, 0..1)]);
        search.set_regex(r"\w$");
        assert_eq!(found(&search), [(0, 5..6), (3, 3..4), (4, 2..3)]);
        // Not over the end of a line, nor where there is nothing.
        search.set_regex(r"\d\s+\w");
        assert_eq!(found(&search), [(0, 1..4), (3, 1..4)]);
        search.set_regex("x*");
        assert_eq!(search.count(), 0);

        search.set_regex("(a");
        assert_eq!(
            (search.count(), search.problem()),
            (0, Some("unclosed group"))
        );
        search.set_regex("a");
        assert_eq!((search.count(), search.problem()), (1, None));
    }

    #[test]
    fn only_the_last_of_very_many_are_kept() {
        let mut search = of(&vec!["xx yy"; MOST]);
        search.set_regex(".");
        assert_eq!((search.count(), search.has_more()), (MOST, true));
        assert_eq!(search.current_row(), Some(MOST - 1));
        assert_eq!(search.in_row(MOST - 1).count(), 5);
        assert_eq!(search.in_row(0).count(), 0);
        search.set_text("yy");
        assert_eq!((search.count(), search.has_more()), (MOST, false));
        // One more comes, and the first goes.
        search.push("yy", false, 0);
        search.find_from(MOST);
        assert_eq!((search.count(), search.has_more()), (MOST, true));
        assert_eq!((search.in_row(0).count(), search.in_row(1).count()), (0, 1));
        search.set_text("xx yy");
        assert_eq!((search.count(), search.has_more()), (MOST, false));
        assert_eq!(search.in_row(0).count(), 1);
    }

    #[test]
    fn some_rows_are_searched_alone() {
        let mut search = of(&["x", "x", "x", "x"]);
        search.set_text("x");
        search.set_within(Some(1..3), 4);
        assert_eq!(found(&search), [(1, 0..1), (2, 0..1)]);
        search.drop_rows(0..1);
        assert_eq!(search.within(), Some(0..2));
        // More comes, of them and after them.
        search.truncate(2);
        for _ in 0..3 {
            search.push("x", false, 0);
        }
        search.set_within(Some(0..4), 2);
        assert_eq!(search.count(), 4);
        search.set_within(None, 5);
        assert_eq!(search.count(), 5);
        search.set_within(Some(0..0), 5);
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
