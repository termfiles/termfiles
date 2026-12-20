//! How much scrollback is kept, and that the commands in it are found as
//! well once it is full, its rows' marks being kept from one refresh to the
//! next.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, Screen};

const COLS: u16 = 300;
const ROWS: u16 = 10;

/// Tens of thousands of rows. Its limit is in
/// bytes, so the wider the fewer.
#[test]
fn tens_of_thousands_of_rows_are_kept() {
    for (cols, kept) in [
        (80, 80_000..112_000),
        (120, 52_000..72_000),
        (200, 32_000..44_000),
    ] {
        // As a pane is made: with a size of its own, then the one it gets.
        let mut vt = Vt::new(80, 24).expect("vt");
        vt.resize(cols, 50, 8, 16);
        let lines: String = (0..120_000).map(|n| format!("line {n}\r\n")).collect();
        vt.feed(lines.as_bytes());
        let rows = vt.scrollback_rows();
        assert!(kept.contains(&rows), "{rows} rows of {cols} columns");
    }
}

/// Two terminals fed the same, one drawn after each feed, so that it keeps
/// what it read before, and one that is only drawn to compare them, anew each
/// time it is.
struct Pair {
    kept: Vt,
    fed: Vec<u8>,
}

impl Pair {
    fn new() -> Self {
        Self {
            kept: vt(),
            fed: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: &str) {
        self.fed.extend(bytes.as_bytes());
        self.kept.feed(bytes.as_bytes());
        drawn(&mut self.kept);
    }

    fn run(&mut self, commands: std::ops::Range<usize>) {
        for n in commands {
            self.feed(&command(n));
        }
    }

    /// Both show the same, at the bottom, at the top and in between.
    fn check(&mut self, when: &str) {
        let mut anew = vt();
        anew.feed(&self.fed);
        for rows in [0, -50, -1_000, -1_000_000] {
            self.kept.scroll(rows);
            anew.scroll(rows);
            assert!(
                drawn(&mut self.kept) == drawn(&mut anew),
                "{when}, scrolled by {rows}"
            );
        }
        self.kept.scroll_to_bottom();
    }
}

/// A command, with what it prints. Some print nothing, and some are taller
/// than is shown.
fn command(n: usize) -> String {
    let output: String = (0..n % 9).map(|row| format!("out {n}.{row}\r\n")).collect();
    format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd {n}\r\n\x1b]133;C\x07{output}\x1b]133;D;0\x07")
}

fn vt() -> Vt {
    let mut vt = Vt::new(COLS, ROWS).expect("vt");
    vt.set_blocks(Some(Blocks {
        output_rows: 4,
        trims_prompts: true,
    }));
    vt
}

fn drawn(vt: &mut Vt) -> Screen {
    let mut screen = Screen::new(COLS, ROWS);
    vt.update_screen(&mut screen);
    // No two take the same time to the nanosecond.
    for run in screen.frames.iter_mut().filter_map(|it| it.run.as_mut()) {
        run.took = std::time::Duration::ZERO;
    }
    screen
}

#[test]
fn commands_are_found_as_the_oldest_rows_go() {
    let mut pair = Pair::new();
    pair.run(0..50);
    pair.check("at first");
    // Most of the way to full, in one go.
    let commands: String = (0..5_000).map(command).collect();
    pair.feed(&commands);
    let mut before = pair.kept.scrollback_rows();
    let mut trimmed = 0;
    for n in (50..).step_by(10) {
        pair.run(n..n + 10);
        let rows = pair.kept.scrollback_rows();
        if rows < before {
            pair.check("trimmed");
            trimmed += 1;
            if trimmed == 3 {
                break;
            }
        }
        before = rows;
    }
}

#[test]
fn commands_are_found_after_the_scrollback_is_cleared() {
    for clear in ["\x1b[H\x1b[2J\x1b[3J", "\x1bc"] {
        let mut pair = Pair::new();
        pair.run(0..50);
        // As many rows after as before, in one feed.
        let after: String = (0..600).map(|n| format!("plain {n}\r\n")).collect();
        pair.feed(&format!("{clear}{after}"));
        pair.run(50..60);
        pair.check("cleared");
    }
}

/// Rows rewrap as the width changes, so that they are other rows. Wider and
/// lower, the last one kept is still in the scrollback, but further up.
#[test]
fn commands_are_found_after_a_resize() {
    let long = "x".repeat(usize::from(COLS) + 20);
    let mut pair = Pair::new();
    for n in 0..60 {
        pair.run(n..n + 1);
        pair.feed(&format!("{long}\r\n"));
    }
    let sizes = [(COLS / 2, ROWS), (COLS, ROWS / 2)];
    for (index, &(cols, rows)) in sizes.iter().enumerate() {
        pair.kept.resize(cols, rows, 8, 16);
        // Not drawn until it has the size, so that it has kept nothing.
        let mut anew = vt();
        anew.feed(&pair.fed);
        for &(cols, rows) in &sizes[..=index] {
            anew.resize(cols, rows, 8, 16);
        }
        for lines in [0, -50, -1_000] {
            pair.kept.scroll(lines);
            anew.scroll(lines);
            assert!(
                drawn(&mut pair.kept) == drawn(&mut anew),
                "at {cols} by {rows}, scrolled by {lines}"
            );
        }
        pair.kept.scroll_to_bottom();
    }
}
