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

/// Five commands, each a marked prompt (`$ cmd N`) and ten lines of output,
/// in a view of five rows, then a last prompt at the bottom.
fn commands() -> Vt {
    let mut vt = Vt::new(20, 5).expect("vt");
    for n in 0..5 {
        vt.feed(format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd {n}\r\n\x1b]133;C\x07").as_bytes());
        for line in 0..10 {
            vt.feed(format!("out {n}.{line}\r\n").as_bytes());
        }
        vt.feed(b"\x1b]133;D;0\x07");
    }
    vt.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    vt
}

fn top_row(vt: &mut Vt) -> (String, usize) {
    let mut screen = Screen::new(20, 5);
    vt.update_screen(&mut screen);
    (text(screen.row(0)), screen.scroll_below)
}

#[test]
fn going_back_a_prompt_at_a_time_puts_each_at_the_top() {
    let mut vt = commands();
    for n in (0..5).rev() {
        vt.scroll_to_prompt(-1);
        assert_eq!(top_row(&mut vt).0, format!("$ cmd {n}"));
    }
    // Past the first prompt, the view stays there.
    vt.scroll_to_prompt(-1);
    assert_eq!(top_row(&mut vt).0, "$ cmd 0");
}

#[test]
fn going_forward_past_the_last_prompt_comes_back_to_the_bottom() {
    let mut vt = commands();
    vt.scroll_to_prompt(-3);
    assert_eq!(top_row(&mut vt).0, "$ cmd 2");
    vt.scroll_to_prompt(1);
    assert_eq!(top_row(&mut vt).0, "$ cmd 3");
    vt.scroll_to_prompt(5);
    assert_eq!(top_row(&mut vt).1, 0, "at the bottom");
}

#[test]
fn without_marks_going_back_stays_put() {
    let mut vt = Vt::new(20, 5).expect("vt");
    let lines: String = (0..20).map(|n| format!("$ line {n}\r\n")).collect();
    vt.feed(lines.as_bytes());
    vt.scroll_to_prompt(-1);
    assert_eq!(top_row(&mut vt).1, 0);
}
