//! Folding a command's output: the view shows it as one line, and counts
//! it as one row.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Foldable, Screen};

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

/// A command typed at a prompt, run, and printing `lines` lines.
fn command(vt: &mut Vt, name: &str, lines: usize) {
    vt.feed(format!("{PROMPT}{name}\r\n\x1b]133;C\x07").as_bytes());
    for line in 0..lines {
        vt.feed(format!("{name} {line}\r\n").as_bytes());
    }
    vt.feed(b"\x1b]133;D;0\x07");
}

/// A view of eight rows: a command printing three lines, then one printing
/// twenty, then a prompt.
fn two_commands() -> Vt {
    let mut vt = Vt::new(30, 8).expect("vt");
    command(&mut vt, "short", 3);
    command(&mut vt, "long", 20);
    vt.feed(PROMPT.as_bytes());
    vt
}

fn text(screen: &Screen) -> Vec<String> {
    (0..screen.rows)
        .map(|row| {
            screen
                .row(row)
                .iter()
                .map(|cell| cell.text_or_space())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn drawn(vt: &mut Vt) -> Screen {
    let mut screen = Screen::new(30, 8);
    vt.update_screen(&mut screen);
    screen
}

/// Everything is in view once the long output is folded, which leaves the
/// last row of the view with nothing to show.
#[test]
fn a_folded_output_is_one_line_and_what_was_above_comes_into_view() {
    let mut vt = two_commands();
    vt.fold_last_output();
    let screen = drawn(&mut vt);
    assert_eq!(
        text(&screen),
        [
            "$ short",
            "short 0",
            "short 1",
            "short 2",
            "$ long",
            "▸ 20 lines folded",
            "$",
            ""
        ]
    );
    assert_eq!(screen.folded, [5]);
    assert_eq!((screen.scroll_above, screen.scroll_below), (0, 0));
    assert_eq!(screen.cursor_cell, Some((2, 6)));
}

#[test]
fn unfolding_shows_the_output_again() {
    let mut vt = two_commands();
    vt.fold_last_output();
    drawn(&mut vt);
    assert_eq!(vt.foldable_at(5), Some(Foldable::Unfold));
    vt.toggle_fold(5);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[0], "long 13");
    assert_eq!(text(&screen)[7], "$");
    assert!(screen.folded.is_empty());
}

/// An output row can be folded from where it is; a prompt row cannot.
#[test]
fn a_row_of_output_folds_its_whole_output() {
    let mut vt = two_commands();
    vt.scroll(-25);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[1], "short 0");
    assert_eq!(vt.foldable_at(0), None, "the prompt");
    assert_eq!(vt.foldable_at(2), Some(Foldable::Fold));
    vt.toggle_fold(2);
    let screen = drawn(&mut vt);
    assert_eq!(
        text(&screen)[..3],
        ["$ short", "▸ 3 lines folded", "$ long"]
    );
}

/// Scrolling counts the folded line as one row, and so does how far there
/// is to scroll.
#[test]
fn scrolling_steps_over_a_fold_as_one_row() {
    let mut vt = two_commands();
    vt.scroll(-30);
    vt.toggle_fold(1);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[1], "▸ 3 lines folded");
    let all = screen.scroll_above + screen.scroll_below;
    // Two rows hidden of the twenty-six.
    assert_eq!(all, 24 - 8);
    vt.scroll(1);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[0], "▸ 3 lines folded");
    vt.scroll(1);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[0], "$ long");
    assert_eq!(screen.scroll_above + screen.scroll_below, all);
}

/// Folded or not, the last output is copied whole.
#[test]
fn a_folded_output_is_still_copied_whole() {
    let mut vt = two_commands();
    vt.fold_last_output();
    drawn(&mut vt);
    let copied = vt.last_output().expect("the long output");
    assert_eq!(copied.lines().count(), 20);
}

/// At the bottom, the view goes on following the output.
#[test]
fn output_after_a_fold_is_followed() {
    let mut vt = two_commands();
    vt.fold_last_output();
    drawn(&mut vt);
    vt.feed(b"next\r\n\x1b]133;C\x07more\r\n");
    let screen = drawn(&mut vt);
    let rows = text(&screen);
    assert_eq!(rows[4..], ["▸ 20 lines folded", "$ next", "more", ""]);
}

/// Clearing the scrollback takes the folds with it.
#[test]
fn clearing_the_scrollback_unfolds() {
    let mut vt = two_commands();
    vt.fold_last_output();
    drawn(&mut vt);
    vt.feed(b"\x1b[H\x1b[2J\x1b[3J");
    let screen = drawn(&mut vt);
    assert!(screen.folded.is_empty());
}

/// Links are found on the rows the view shows, folds or not.
#[test]
fn a_link_below_a_fold_is_found_where_it_is_shown() {
    let mut vt = Vt::new(30, 8).expect("vt");
    command(&mut vt, "long", 20);
    vt.feed(format!("{PROMPT}x\r\n\x1b]133;C\x07http://a.org\r\n").as_bytes());
    vt.feed(PROMPT.as_bytes());
    vt.scroll(-30);
    vt.toggle_fold(1);
    let screen = drawn(&mut vt);
    let row = text(&screen)
        .iter()
        .position(|row| row == "http://a.org")
        .expect("the link in view") as u16;
    let link = vt.hyperlink_at(3, row).expect("a link");
    assert_eq!(link.address, "http://a.org");
    assert_eq!(link.spans[0].row, row);
}

/// A double click selects the word shown where it is clicked, below a fold
/// as above it.
#[test]
fn a_word_below_a_fold_is_selected_where_it_is_shown() {
    let mut vt = two_commands();
    vt.scroll(-30);
    vt.toggle_fold(1);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[2], "$ long");
    let pos = termfiles_terminal_protocol::PointerPos {
        col: 3,
        row: 2,
        x: 3.0 * 8.0 + 2.0,
        y: 2.0 * 16.0 + 2.0,
    };
    for _ in 0..2 {
        vt.select_press(pos);
        vt.select_release(pos);
    }
    assert_eq!(vt.selected_text().as_deref(), Some("long"));
    let screen = drawn(&mut vt);
    assert_eq!(screen.selection.first().map(|span| span.row), Some(2));
}

/// A row's output is copied whole, from any row of it, or from its folded
/// line; a prompt has none.
#[test]
fn the_output_at_a_row_is_all_of_it() {
    let mut vt = two_commands();
    vt.scroll(-30);
    let screen = drawn(&mut vt);
    assert_eq!(text(&screen)[2], "short 1");
    assert_eq!(
        vt.output_at_row(2).as_deref(),
        Some("short 0\nshort 1\nshort 2")
    );
    assert_eq!(vt.output_at_row(0), None, "the prompt");
    vt.toggle_fold(2);
    drawn(&mut vt);
    assert_eq!(
        vt.output_at_row(1).as_deref(),
        Some("short 0\nshort 1\nshort 2")
    );
}

/// Each row of the view says which rows of the screen it shows, so that a
/// UI can tell where each went.
#[test]
fn the_view_says_which_rows_it_shows() {
    let mut vt = two_commands();
    let before = drawn(&mut vt).shows;
    vt.fold_last_output();
    let after = drawn(&mut vt);
    // The long output's last rows were in view; its prompt, above it, is
    // in view now, above the folded line that stands for all of it.
    let folded = usize::from(after.folded[0]);
    let (first, last) = after.shows[folded].expect("the folded line");
    assert_eq!(last - first, 19);
    assert_eq!(after.shows[folded - 1], Some((first - 1, first - 1)));
    assert!(before.contains(&Some((last, last))));
    assert!(!before.contains(&Some((first - 1, first - 1))));
    assert_eq!(after.shows[7], None, "nothing below the last prompt");
}
