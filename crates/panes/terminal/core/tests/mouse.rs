//! What a mouse event puts on the wire for a child that asked for the mouse.
//!
//! The expected bytes are the SGR mouse protocol (`CSI < b ; x ; y M/m`),
//! the format vim, htop, less and tmux all ask for: `b` is the button code
//! (0 left, 1 middle, 2 right, 64/65 wheel up/down, +32 for motion), `x` and
//! `y` are 1-based cells, and the final letter is `M` for a press and `m` for
//! a release.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::Mods;
use termfiles_terminal_protocol::{MouseAction, MouseButton, MouseInput, PointerPos, Size};

const SIZE: Size = Size {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

/// The middle of a cell.
fn at(col: u16, row: u16) -> PointerPos {
    PointerPos {
        col,
        row,
        x: f32::from(col * SIZE.cell_width + SIZE.cell_width / 2),
        y: f32::from(row * SIZE.cell_height + SIZE.cell_height / 2),
    }
}

fn input(action: MouseAction, button: Option<MouseButton>, pos: PointerPos) -> MouseInput {
    MouseInput {
        action,
        button,
        modifiers: Mods::default(),
        pos,
    }
}

fn send(vt: &mut Vt, input: MouseInput) -> String {
    String::from_utf8(vt.encode_mouse(input, SIZE)).expect("mouse reports are ASCII")
}

fn vt_tracking(modes: &[u8]) -> Vt {
    let mut vt = Vt::new(SIZE.cols, SIZE.rows).expect("vt");
    vt.feed(modes);
    vt
}

/// A terminal whose child never asked for the mouse reports nothing, so the
/// pane keeps the mouse for selection and scrollback.
#[test]
fn an_untracking_child_gets_nothing() {
    let mut vt = Vt::new(SIZE.cols, SIZE.rows).expect("vt");
    assert!(!vt.is_mouse_tracking());
    let pressed = input(MouseAction::Press, Some(MouseButton::Left), at(2, 3));
    assert_eq!(send(&mut vt, pressed), "");
}

/// Normal tracking (1000) with SGR (1006): a click is a press and a release
/// at 1-based cell coordinates.
#[test]
fn a_click_is_reported_as_press_and_release() {
    let mut vt = vt_tracking(b"\x1b[?1000h\x1b[?1006h");
    assert!(vt.is_mouse_tracking());

    let press = input(MouseAction::Press, Some(MouseButton::Left), at(2, 3));
    let release = input(MouseAction::Release, Some(MouseButton::Left), at(2, 3));
    assert_eq!(send(&mut vt, press), "\x1b[<0;3;4M");
    assert_eq!(send(&mut vt, release), "\x1b[<0;3;4m");
}

/// The wheel is a press of button 4 or 5, which SGR numbers 64 and 65.
#[test]
fn the_wheel_is_reported_as_its_own_buttons() {
    let mut vt = vt_tracking(b"\x1b[?1000h\x1b[?1006h");
    let up = input(MouseAction::Press, Some(MouseButton::WheelUp), at(0, 0));
    let down = input(MouseAction::Press, Some(MouseButton::WheelDown), at(0, 0));
    assert_eq!(send(&mut vt, up), "\x1b[<64;1;1M");
    assert_eq!(send(&mut vt, down), "\x1b[<65;1;1M");
}

/// Normal tracking reports no motion at all; button-event tracking (1002)
/// reports motion only while a button is held, which is a drag.
#[test]
fn motion_is_reported_only_in_the_mode_that_asks_for_it() {
    let mut normal = vt_tracking(b"\x1b[?1000h\x1b[?1006h");
    let moved = input(MouseAction::Motion, None, at(5, 5));
    assert_eq!(send(&mut normal, moved), "", "1000 reports no motion");

    let mut button = vt_tracking(b"\x1b[?1002h\x1b[?1006h");
    assert_eq!(
        send(&mut button, moved),
        "",
        "1002 ignores a move with no button"
    );

    let press = input(MouseAction::Press, Some(MouseButton::Left), at(5, 5));
    send(&mut button, press);
    let dragged = input(MouseAction::Motion, Some(MouseButton::Left), at(6, 5));
    assert_eq!(
        send(&mut button, dragged),
        "\x1b[<32;7;6M",
        "a drag is a motion with the left button held (0 + 32)"
    );
}

/// A move that stays within the same cell is not reported again: a program
/// that thinks in cells has nothing new to learn from it.
#[test]
fn a_move_within_one_cell_is_reported_once() {
    let mut vt = vt_tracking(b"\x1b[?1003h\x1b[?1006h");
    let first = input(MouseAction::Motion, None, at(4, 4));
    let mut nudged = first;
    nudged.pos.x += 1.0;
    assert_eq!(send(&mut vt, first), "\x1b[<35;5;5M");
    assert_eq!(send(&mut vt, nudged), "");
}

/// Turning tracking off hands the mouse back to the pane.
#[test]
fn turning_tracking_off_stops_the_reports() {
    let mut vt = vt_tracking(b"\x1b[?1000h\x1b[?1006h");
    vt.feed(b"\x1b[?1000l");
    assert!(!vt.is_mouse_tracking());
    let press = input(MouseAction::Press, Some(MouseButton::Left), at(2, 3));
    assert_eq!(send(&mut vt, press), "");
}
