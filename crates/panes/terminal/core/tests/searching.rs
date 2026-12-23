//! Searching the screen with its scrollback.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, Matches, Query, Screen};

struct Shown {
    vt: Vt,
    screen: Screen,
}

impl Shown {
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            vt: Vt::new(cols, rows).unwrap(),
            screen: Screen::new(cols, rows),
        }
    }

    fn feed(&mut self, text: &str) {
        self.vt.feed(text.as_bytes());
        self.update();
    }

    fn update(&mut self) {
        self.vt.update_screen(&mut self.screen);
    }

    fn search(&mut self, text: &str) {
        self.vt.search(&Query {
            text: text.into(),
            ..Query::default()
        });
        self.update();
    }

    fn step(&mut self, back: bool) {
        self.vt.go_to_match(back);
        self.update();
    }

    /// A command, up to where its output starts.
    fn run(&mut self, command: &str) {
        self.feed(&format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07"
        ));
    }

    fn end(&mut self) {
        self.feed("\x1b]133;D;0\x07");
    }

    fn text(&self, row: u16) -> String {
        let cols = usize::from(self.screen.cols);
        let start = usize::from(row) * cols;
        self.screen.cells[start..start + cols]
            .iter()
            .filter(|cell| cell.width > 0)
            .map(|cell| {
                if cell.text.is_empty() {
                    " "
                } else {
                    &cell.text
                }
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    /// The row in view of the match gone to.
    fn current(&self) -> String {
        let found = self.screen.matches.iter().find(|found| found.is_current);
        self.text(found.expect("the match gone to is in view").row)
    }

    fn spans(&self) -> Vec<(u16, u16, u16)> {
        let matches = self.screen.matches.iter();
        matches
            .map(|found| (found.row, found.start, found.end))
            .collect()
    }

    fn counted(&self) -> (Option<usize>, usize) {
        let Matches { current, count, .. } = self.vt.matches().expect("a search");
        (current, count)
    }
}

fn lines(range: std::ops::Range<usize>) -> String {
    range.map(|n| format!("line {n}\r\n")).collect()
}

#[test]
fn matches_are_gone_to_from_the_last_up() {
    let mut shown = Shown::new(40, 10);
    shown.feed(&lines(0..100));
    shown.search("LINE 1");
    assert_eq!(shown.counted(), (Some(11), 11));
    assert_eq!(shown.current(), "line 19");
    shown.step(true);
    assert_eq!(shown.current(), "line 18");
    shown.step(false);
    shown.step(false);
    assert_eq!(
        (shown.counted().0, shown.current()),
        (Some(1), "line 1".into())
    );

    // As more is printed, the view stays and what comes is found.
    shown.feed(&lines(100..200));
    assert_eq!(
        (shown.counted(), shown.current()),
        ((Some(1), 111), "line 1".into())
    );

    shown.vt.end_search();
    shown.update();
    assert!(shown.screen.matches.is_empty() && shown.vt.matches().is_none());
    assert_eq!(shown.text(1), "line 1");
}

#[test]
fn a_match_is_marked_by_the_columns_it_takes() {
    let mut shown = Shown::new(10, 6);
    shown.feed("日本 e\u{301}語 x\r\nab  語x語x語x\r\nabcdef  gh");
    shown.search("語");
    assert_eq!(shown.spans(), [(0, 6, 8), (1, 4, 6), (1, 7, 9), (2, 0, 2)]);
    // The wide one that did not fit left a cell that is not a space.
    shown.search("x語x");
    assert_eq!(shown.spans(), [(1, 6, 10)]);
    shown.search("e\u{301}語");
    assert_eq!(shown.spans(), [(0, 5, 8)]);
}

#[test]
fn what_wraps_is_found_and_with_the_spaces_there() {
    let mut shown = Shown::new(8, 6);
    shown.feed("abcdef  gh ij\r\nnext");
    shown.search("def  gh");
    assert_eq!(shown.spans(), [(0, 3, 8), (1, 0, 2)]);
    // Another width wraps it anew.
    shown.vt.resize(20, 6, 8, 16);
    shown.update();
    assert_eq!(shown.spans(), [(0, 3, 10)]);
}

#[test]
fn what_is_drawn_over_is_found_no_more() {
    let mut shown = Shown::new(40, 5);
    shown.feed("start\r\n50%");
    shown.search("%");
    assert_eq!(shown.counted(), (Some(1), 1));
    shown.feed("\rdone");
    assert_eq!(shown.counted(), (None, 0));
    shown.feed("\r\n60%");
    assert_eq!(shown.counted(), (None, 1));
    shown.step(true);
    assert_eq!(shown.counted(), (Some(1), 1));
}

#[test]
fn a_program_with_a_screen_of_its_own_is_searched_alone() {
    let mut shown = Shown::new(40, 5);
    shown.feed(&lines(0..50));
    shown.search("line");
    assert_eq!(shown.counted().1, 50);
    shown.feed("\x1b[?1049h\x1b[Hone line");
    assert_eq!(shown.counted().1, 1);
    shown.feed("\x1b[?1049l");
    assert_eq!(shown.counted().1, 50);
}

#[test]
fn clearing_the_scrollback_leaves_nothing_of_it() {
    let mut shown = Shown::new(40, 5);
    shown.feed(&lines(0..50));
    shown.search("line");
    shown.feed("\x1b[2J\x1b[3J\x1b[Hline");
    assert_eq!(shown.counted().1, 1);
    shown.feed(&format!("\r\n{}", lines(0..50)));
    assert_eq!(shown.counted().1, 51);
}

/// A match in a fold unfolds it while it is gone to.
#[test]
fn a_fold_is_open_while_its_match_is_gone_to() {
    let mut shown = Shown::new(40, 20);
    shown.vt.set_blocks(Some(Blocks::default()));
    shown.run("one");
    shown.feed("alpha\r\nneedle\r\nomega\r\n");
    shown.end();
    shown.vt.fold_last_output();
    shown.run("two");
    shown.feed("needle here\r\nmore\r\n");
    shown.end();
    shown.feed("\x1b]133;A\x07$ \x1b]133;B\x07");

    shown.search("needle");
    assert_eq!(
        (shown.counted(), shown.current()),
        ((Some(2), 2), "needle here".into())
    );
    assert_eq!(shown.screen.folded.len(), 1);
    shown.step(true);
    assert_eq!(shown.current(), "needle");
    assert_eq!(shown.screen.folded.len(), 0);
    shown.step(true);
    assert_eq!(shown.screen.folded.len(), 1);
    // Closed on the one in it, it stays open.
    shown.step(true);
    shown.vt.end_search();
    shown.update();
    assert_eq!(shown.screen.folded.len(), 0);
}

/// One out of the rows shown of a tall output is scrolled to within it.
#[test]
fn a_tall_output_scrolls_to_its_match() {
    let mut shown = Shown::new(40, 20);
    shown.vt.set_blocks(Some(Blocks {
        output_rows: 8,
        ..Blocks::default()
    }));
    shown.run("many");
    shown.feed(&lines(0..100));
    shown.end();
    shown.feed("\x1b]133;A\x07$ \x1b]133;B\x07");
    shown.search("line 42");
    assert_eq!(shown.current(), "line 42");
    assert_eq!(shown.screen.windows[0].rows, 8);
}

/// What is dropped of a long output, and from the top of a full scrollback,
/// goes from what is found; the rest is found where it is.
#[test]
fn rows_dropped_are_found_no_more() {
    let mut shown = Shown::new(200, 10);
    let mut runs = 0;
    let mut all = |shown: &mut Shown| {
        for _ in 0..6 {
            runs += 1;
            shown.run(&format!("needle {runs}"));
            for part in 0..12 {
                shown.feed(&lines(part * 1000..(part + 1) * 1000));
            }
            shown.end();
        }
    };
    all(&mut shown);
    shown.search("needle");
    let (current, count) = shown.counted();
    assert_eq!((current, count > 2), (Some(count), true));
    assert_eq!(shown.current(), "$ needle 6");
    all(&mut shown);
    shown.search("needle");
    let kept = shown.counted().1;
    // The same as with all of it read anew.
    shown.vt.end_search();
    shown.vt.scroll_to_bottom();
    shown.search("needle");
    assert_eq!(shown.counted(), (Some(kept), kept));
    assert!(kept < 12, "none has gone");
    shown.step(true);
    assert_eq!(shown.current(), "$ needle 11");
    shown.search("line 11999");
    assert_eq!(shown.current(), "line 11999");
}

/// One output is searched alone: as it is printed, as another width wraps it
/// anew, and as its first rows are dropped.
#[test]
fn an_output_is_searched_alone() {
    let mut shown = Shown::new(40, 10);
    shown.run("line before");
    shown.feed(&lines(0..3));
    shown.end();
    shown.run("line");
    shown.feed(&lines(0..20));
    assert!(shown.vt.search_output(None));
    shown.search("line");
    assert_eq!(shown.counted(), (Some(20), 20));
    shown.step(false);
    assert_eq!(shown.current(), "line 0", "around within it");
    shown.feed(&lines(20..30));
    assert_eq!(shown.counted().1, 30);
    shown.vt.resize(5, 10, 8, 16);
    shown.update();
    assert_eq!(shown.counted().1, 30);
    shown.vt.resize(40, 10, 8, 16);
    shown.update();
    assert_eq!(shown.counted().1, 30);

    for part in 0..20 {
        shown.feed(&lines(part * 1000..(part + 1) * 1000));
    }
    let count = shown.counted().1;
    assert!((9_999..16_000).contains(&count), "{count}");
    shown.end();
    shown.run("line after");
    shown.feed(&lines(0..3));
    assert_eq!(shown.counted().1, count);

    shown.vt.widen_search();
    shown.update();
    assert_eq!(shown.counted().1, count + 3 + 3 + 3);
}

/// Once the first rows of it have gone from the top of the scrollback, the rest
/// of it is, and once all of it has, nothing.
#[test]
fn an_output_searched_alone_goes_with_its_rows() {
    let mut shown = Shown::new(200, 10);
    shown.run("one");
    shown.feed(&lines(0..9000));
    shown.end();
    shown.vt.search_output(None);
    shown.search("line");
    let mut counts = vec![shown.counted().1];
    for _ in 0..12 {
        shown.run("other");
        shown.feed(&lines(0..4500));
        shown.end();
        counts.push(shown.counted().1);
    }
    assert_eq!(counts[0], 9000);
    assert!(counts.is_sorted_by(|a, b| a >= b), "{counts:?}");
    assert!(
        counts.iter().any(|&count| (1..9000).contains(&count)),
        "{counts:?}"
    );
    assert_eq!(counts[12], 0);
}

#[test]
fn there_may_be_no_output_to_search() {
    let mut shown = Shown::new(40, 10);
    shown.feed("plain\r\n");
    assert!(!shown.vt.search_output(None) && !shown.vt.search_output(Some(0)));
    assert!(shown.vt.matches().is_none(), "no search is opened");
}

/// Rows printed so fast that they are deleted rather than scrolled away go
/// while the search is open as well.
#[test]
fn a_long_output_is_cut_while_searching() {
    for only_output in [false, true] {
        let mut shown = Shown::new(40, 10);
        shown.run("one");
        shown.feed(&lines(0..3));
        shown.end();
        shown.run("two");
        shown.feed(&lines(0..20));
        if only_output {
            assert!(shown.vt.search_output(None));
        }
        shown.search("line");
        for part in 0..40 {
            shown.feed(&lines(part * 1000..(part + 1) * 1000));
        }
        let rows = shown.vt.terminal().total_rows().unwrap();
        assert!(rows < 16_000, "{rows}");
        let count = shown.counted().1;
        assert!((9_999..16_000).contains(&count), "{count}");
    }
}

/// With the screen not full yet, the rows below the cursor are not the last
/// output.
#[test]
fn a_short_last_output_is_found() {
    let mut shown = Shown::new(40, 10);
    shown.run("one");
    shown.feed("x\r\n");
    assert!(shown.vt.search_output(None));
    shown.search("x");
    assert_eq!(shown.counted(), (Some(1), 1));
    assert!(shown.vt.follow(None).is_some());
}
