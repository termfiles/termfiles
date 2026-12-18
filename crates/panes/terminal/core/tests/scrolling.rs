//! How far the view can scroll up and down, and the row just below it,
//! which smooth scrolling draws partly.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::Screen;

fn text(row: &[termfiles_terminal_protocol::Cell]) -> String {
    row.iter()
        .map(|cell| cell.text_or_space())
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Twenty numbered lines in a view of five rows, so fifteen are scrolled off
/// (the last line ends in a new line, leaving an empty row at the bottom).
fn scrolled_back(rows: isize) -> Screen {
    let mut vt = Vt::new(10, 5).expect("vt");
    let lines: String = (0..20).map(|n| format!("line {n}\r\n")).collect();
    vt.feed(lines.as_bytes());
    vt.scroll(rows);
    let mut screen = Screen::new(10, 5);
    vt.update_screen(&mut screen);
    screen
}

#[test]
fn at_the_live_end_there_is_nothing_below() {
    let screen = scrolled_back(0);
    assert_eq!((screen.scroll_above, screen.scroll_below), (16, 0));
    assert!(screen.below.is_empty());
}

#[test]
fn scrolled_back_the_row_below_the_view_is_read() {
    let screen = scrolled_back(-3);
    assert_eq!((screen.scroll_above, screen.scroll_below), (13, 3));
    assert_eq!(text(screen.row(0)), "line 13");
    assert_eq!(text(screen.row(4)), "line 17");
    assert_eq!(text(&screen.below), "line 18");
    assert_eq!(screen.drawn_row(5), screen.below.as_slice());

    let top = scrolled_back(-100);
    assert_eq!((top.scroll_above, top.scroll_below), (0, 16));
    assert_eq!(text(&top.below), "line 5");
}
