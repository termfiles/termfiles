//! Selecting text with the pointer, and what a copy takes from it.
//!
//! Driven through [`Vt`] with synthetic pointer positions: the gesture,
//! the highlight and the copied text are all Ghostty's, so the cheapest place
//! to catch a wiring mistake is the emulator itself, without a window.

mod programs;

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{PointerPos, Screen};

const CELL_W: u16 = 8;
const CELL_H: u16 = 16;
const COLS: u16 = 20;
const ROWS: u16 = 5;

/// The pointer `dx` pixels into a cell.
///
/// Where in the cell matters: like Ghostty, a drag only takes in a cell once
/// the pointer has crossed its midpoint, so a selection's end is the left edge
/// of its first cell and the right edge of its last.
fn in_cell(col: u16, row: u16, dx: u16) -> PointerPos {
    PointerPos {
        col,
        row,
        x: f32::from(col * CELL_W + dx),
        y: f32::from(row * CELL_H + CELL_H / 2),
    }
}

/// Just inside a cell's left edge.
fn left(col: u16, row: u16) -> PointerPos {
    in_cell(col, row, 1)
}

/// Just inside a cell's right edge.
fn right(col: u16, row: u16) -> PointerPos {
    in_cell(col, row, CELL_W - 1)
}

/// The middle of a cell, for clicks, where the side does not matter.
fn at(col: u16, row: u16) -> PointerPos {
    in_cell(col, row, CELL_W / 2)
}

fn vt_with(text: &[u8]) -> Vt {
    let mut vt = Vt::new(COLS, ROWS).expect("vt");
    vt.feed(text);
    vt
}

fn drag(vt: &mut Vt, from: PointerPos, to: PointerPos) {
    vt.select_press(from);
    vt.select_drag(to, CELL_W, f32::from(ROWS * CELL_H));
    vt.select_release(to);
}

/// The row, first column and column past the last of each span selected.
fn selected_spans(vt: &mut Vt) -> Vec<(u16, u16, u16)> {
    let mut screen = Screen::new(COLS, ROWS);
    vt.update_screen(&mut screen);
    let spans = screen.selection.iter();
    spans.map(|span| (span.row, span.start, span.end)).collect()
}

/// A drag across a word selects the cells under it, end points included.
#[test]
fn dragging_selects_the_cells_it_crossed() {
    let mut vt = vt_with(b"hello world");
    drag(&mut vt, left(0, 0), right(4, 0));
    assert_eq!(vt.selected_text().as_deref(), Some("hello"));
}

/// The selection spans lines in reading order, and a copy trims the blank
/// end of each line.
#[test]
fn a_selection_spans_lines() {
    let mut vt = vt_with(b"first line\r\nsecond line");
    drag(&mut vt, left(6, 0), right(5, 1));
    assert_eq!(vt.selected_text().as_deref(), Some("line\nsecond"));
}

/// Dragging backwards selects the same text as dragging forwards.
#[test]
fn a_backward_drag_selects_the_same_text() {
    let mut vt = vt_with(b"hello world");
    drag(&mut vt, right(10, 0), left(6, 0));
    assert_eq!(vt.selected_text().as_deref(), Some("world"));
}

/// A click with no drag selects nothing, and clears what was selected.
#[test]
fn a_plain_click_clears_the_selection() {
    let mut vt = vt_with(b"hello world");
    drag(&mut vt, left(0, 0), right(4, 0));
    assert!(vt.has_selection());

    // Far enough in time and place from the drag not to count as a repeat.
    vt.select_press(at(15, 3));
    vt.select_release(at(15, 3));
    assert_eq!(vt.selected_text(), None);
}

/// Two clicks in quick succession select the word under the pointer.
#[test]
fn a_double_click_selects_a_word() {
    let mut vt = vt_with(b"hello world");
    for _ in 0..2 {
        vt.select_press(at(7, 0));
        vt.select_release(at(7, 0));
    }
    assert_eq!(vt.selected_text().as_deref(), Some("world"));
}

/// The screen has exactly the selected cells, and none once it is cleared;
/// the cells themselves are as the child left them.
#[test]
fn the_selection_is_on_the_screen_and_cleared() {
    let mut vt = vt_with(b"hello world\r\nsecond");
    assert!(selected_spans(&mut vt).is_empty());

    drag(&mut vt, left(6, 0), right(3, 1));
    let spans = selected_spans(&mut vt);
    assert_eq!(spans, [(0, 6, COLS), (1, 0, 4)]);

    vt.clear_selection();
    assert!(selected_spans(&mut vt).is_empty());
}

/// A wide character is selected whole, whichever half of it an end is on.
#[test]
fn a_wide_character_is_selected_whole() {
    // Columns: あ 0-1, い 2-3, う 4-5.
    for (from, to) in [(left(2, 0), right(2, 0)), (left(3, 0), right(3, 0))] {
        let mut vt = vt_with("あいう".as_bytes());
        drag(&mut vt, from, to);
        assert_eq!(selected_spans(&mut vt), [(0, 2, 4)]);
    }
}

/// A pointer outside the grid (dragged past its edge) is clamped onto it
/// instead of dropping the drag.
#[test]
fn a_drag_past_the_edge_is_clamped() {
    let mut vt = vt_with(b"hello world");
    drag(&mut vt, left(6, 0), right(COLS + 30, 0));
    assert_eq!(vt.selected_text().as_deref(), Some("world"));
}

/// Typing into the terminal drops the selection: the text it covered is about
/// to change under it.
#[test]
fn typing_clears_the_selection() {
    use termfiles_terminal_core::Terminal;
    use termfiles_terminal_protocol::{KeyAction, Size};
    use termfiles_terminal_protocol::{Keystroke, Mods};

    let size = Size {
        cols: COLS,
        rows: ROWS,
        cell_width: CELL_W,
        cell_height: CELL_H,
    };
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), "cat".into()], None, size).expect("spawn cat");
    pane.feed(b"hello world");
    pane.select_press(left(0, 0));
    pane.select_drag(right(4, 0));
    pane.select_release(right(4, 0));
    assert_eq!(pane.selected_text().as_deref(), Some("hello"));

    pane.key(
        &Keystroke {
            modifiers: Mods::default(),
            key: "a".into(),
            key_char: Some("a".into()),
        },
        KeyAction::Press,
    );
    assert_eq!(pane.selected_text(), None);
}

/// Select All takes in every line with text on it, and a copy of it is that
/// text, without the blank rows below.
#[test]
fn select_all_selects_everything() {
    let mut vt = vt_with(b"first line\r\nsecond line");
    assert!(!vt.has_selection());
    vt.select_all();
    assert!(vt.has_selection());
    assert_eq!(
        vt.selected_text().as_deref(),
        Some("first line\nsecond line")
    );
}
