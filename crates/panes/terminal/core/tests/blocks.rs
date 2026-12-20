//! Commands shown as blocks, and tall outputs as windows that scroll on
//! their own.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, OutputHeight, PointerPos, Screen};

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";
const ROWS: u16 = 14;

fn vt() -> Vt {
    let mut vt = Vt::new(30, ROWS).expect("vt");
    vt.set_blocks(Some(Blocks { output_rows: 5 }));
    vt
}

fn run(vt: &mut Vt, name: &str, lines: usize) {
    vt.feed(format!("{PROMPT}{name}\r\n\x1b]133;C\x07").as_bytes());
    print(vt, name, 0..lines);
    vt.feed(b"\x1b]133;D;0\x07");
}

fn print(vt: &mut Vt, name: &str, lines: std::ops::Range<usize>) {
    for line in lines {
        vt.feed(format!("{name} {line}\r\n").as_bytes());
    }
}

fn drawn(vt: &mut Vt) -> Screen {
    let mut screen = Screen::new(30, ROWS);
    vt.update_screen(&mut screen);
    screen
}

fn line(cells: &[termfiles_terminal_protocol::Cell]) -> String {
    let text: String = cells.iter().map(|cell| cell.text_or_space()).collect();
    text.trim_end().to_owned()
}

/// What each row shows, up to the last that is not empty.
fn text(vt: &mut Vt) -> Vec<String> {
    let screen = drawn(vt);
    let mut rows: Vec<String> = (0..screen.rows).map(|row| line(screen.row(row))).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

/// A command printing two lines, one printing thirty, and a prompt.
fn two() -> Vt {
    let mut vt = vt();
    run(&mut vt, "short", 2);
    run(&mut vt, "long", 30);
    vt.feed(PROMPT.as_bytes());
    vt
}

#[test]
fn a_tall_output_shows_its_last_rows() {
    let mut vt = two();
    assert_eq!(
        text(&mut vt),
        [
            "", "$ short", "short 0", "short 1", "", "$ long", "long 25", "long 26", "long 27",
            "long 28", "long 29", "", "$"
        ]
    );
    let screen = drawn(&mut vt);
    let window = &screen.windows[0];
    assert_eq!((window.top, window.rows), (6, 5));
    assert_eq!((window.above, window.below), (25, 0));
    assert!(window.next.is_empty());
    let frames: Vec<_> = screen
        .frames
        .iter()
        .map(|frame| (frame.top, frame.bottom))
        .collect();
    assert_eq!(frames, [(1, 4), (5, 11), (12, 13)]);
    assert_eq!(screen.cursor_cell, Some((2, 12)));
}

#[test]
fn an_output_scrolls_within_its_rows() {
    let mut vt = two();
    vt.scroll_output(8, -10);
    let rows = text(&mut vt);
    assert_eq!(rows[5], "$ long");
    assert_eq!(
        rows[6..11],
        ["long 15", "long 16", "long 17", "long 18", "long 19"]
    );
    assert_eq!(rows[12], "$", "what is below stays");
    let window = drawn(&mut vt).windows[0].clone();
    assert_eq!((window.above, window.below), (15, 10));
    assert_eq!(line(&window.next), "long 20");

    vt.scroll_output(6, -100);
    assert_eq!(text(&mut vt)[6], "long 0", "no further than its top");
    vt.scroll_output(6, 100);
    assert_eq!(text(&mut vt)[10], "long 29");
}

/// A running command's last rows are followed, unless it is scrolled.
#[test]
fn a_running_output_is_followed_at_its_end() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}run\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "run", 0..20);
    let shown = text(&mut vt);
    assert_eq!(shown[2..], ["run 16", "run 17", "run 18", "run 19"]);
    vt.scroll_output(3, -5);
    let before = text(&mut vt)[2..6].to_vec();
    print(&mut vt, "run", 20..25);
    assert_eq!(
        text(&mut vt)[2..6],
        before[..],
        "kept where it was scrolled"
    );
    vt.scroll_output(3, 100);
    print(&mut vt, "run", 25..26);
    assert!(text(&mut vt).contains(&"run 25".to_owned()));
}

#[test]
fn an_output_can_be_shown_whole() {
    let mut vt = two();
    assert_eq!(vt.output_height_at(8), Some(OutputHeight::Limited));
    assert_eq!(vt.output_height_at(2), None, "short enough");
    vt.toggle_output_height(8);
    let screen = drawn(&mut vt);
    assert!(screen.windows.is_empty());
    assert_eq!(line(screen.row(0)), "long 19");
    assert_eq!(vt.output_height_at(3), Some(OutputHeight::Full));
    vt.toggle_output_height(3);
    assert_eq!(drawn(&mut vt).windows.len(), 1);
}

/// What a program draws that reads keys itself is all shown: a menu.
#[test]
fn a_program_reading_keys_is_shown_whole() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}menu\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "item", 0..10);
    assert_eq!(drawn(&mut vt).windows.len(), 1);
    vt.set_reading_keys(true);
    assert!(drawn(&mut vt).windows.is_empty());
}

/// The command stays in view over its output, shown whole.
#[test]
fn the_command_is_pinned_over_its_output() {
    let mut vt = two();
    assert_eq!(drawn(&mut vt).pinned, None);
    vt.toggle_output_height(8);
    let pinned = drawn(&mut vt).pinned.expect("the command");
    assert_eq!(line(&pinned), "$ long");
}

/// Clearing the screen puts the prompt at the top, and what was there can
/// be scrolled back to.
#[test]
fn a_cleared_screen_starts_at_the_top() {
    let mut vt = two();
    vt.feed(b"\x1b[H\x1b[2J");
    vt.feed(PROMPT.as_bytes());
    assert_eq!(text(&mut vt), ["", "$"]);
    // Also once a tall output has scrolled the emulator's screen.
    vt.feed(b"next\r\n\x1b]133;C\x07");
    print(&mut vt, "next", 0..30);
    assert_eq!(text(&mut vt)[..3], ["", "$ next", "next 26"]);
    vt.scroll(-1);
    assert_eq!(text(&mut vt)[0], "$", "the prompt cleared away");
}

/// The alternate screen, and a shell that marks nothing, have no blocks.
#[test]
fn without_marks_there_are_no_blocks() {
    let mut plain = vt();
    print(&mut plain, "line", 0..30);
    assert!(drawn(&mut plain).frames.is_empty());
    let mut full = two();
    full.feed(b"\x1b[?1049h\x1b[Hvim");
    let screen = drawn(&mut full);
    assert!(screen.frames.is_empty());
    assert_eq!(line(screen.row(0)), "vim");
}

/// What is clicked is what is drawn there, in a window scrolled too.
#[test]
fn a_word_in_a_window_is_selected_where_it_is_shown() {
    let mut vt = two();
    vt.scroll_output(8, -10);
    let pos = PointerPos {
        col: 5,
        row: 7,
        x: 5.0 * 8.0 + 2.0,
        y: 7.0 * 16.0 + 2.0,
    };
    for _ in 0..2 {
        vt.select_press(pos);
        vt.select_release(pos);
    }
    assert_eq!(vt.selected_text().as_deref(), Some("16"));
    assert_eq!(drawn(&mut vt).selection[0].row, 7);
}

/// A view scrolled back stays put as an output in it scrolls.
#[test]
fn the_view_stays_as_an_output_at_its_top_scrolls() {
    let mut vt = two();
    run(&mut vt, "more", 30);
    run(&mut vt, "last", 30);
    vt.feed(PROMPT.as_bytes());
    vt.scroll(-5);
    let before = drawn(&mut vt);
    let window = &before.windows[0];
    assert!(window.top < 0, "its top is above the view: {}", window.top);
    vt.scroll_output(0, -3);
    let after = drawn(&mut vt);
    assert_eq!(after.scroll_above, before.scroll_above);
    assert_eq!(after.frames, before.frames);
    assert_ne!(line(after.row(0)), line(before.row(0)));
}

/// An image in a tall output is drawn only in the rows shown of it, and
/// goes with them as they scroll.
#[test]
fn an_image_is_cut_off_at_its_output() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}icat\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "before", 0..4);
    // A red pixel, four rows high.
    vt.feed(b"\x1b_Ga=T,f=24,s=1,v=1,c=2,r=4,q=2;/wAA\x1b\\\r\n");
    print(&mut vt, "after", 0..10);
    vt.feed(b"\x1b]133;D;0\x07");
    vt.feed(PROMPT.as_bytes());
    let placed = |vt: &mut Vt| -> Vec<_> {
        let screen = drawn(vt);
        let placements = screen.placements.iter();
        placements.map(|it| (it.row, it.rows, it.clip)).collect()
    };
    assert_eq!(placed(&mut vt), [], "above the rows shown");

    // The window is on rows 2 to 6 of the view.
    vt.scroll_output(3, -100);
    assert_eq!(text(&mut vt)[2], "before 0");
    assert_eq!(placed(&mut vt), [(6, 4, Some((2, 7)))]);
    vt.scroll_output(3, 6);
    assert_eq!(placed(&mut vt), [(0, 4, Some((2, 7)))]);
}
