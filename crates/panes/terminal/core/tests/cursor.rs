//! The cursor's shape, and whether it blinks: as a program asks for with
//! DECSCUSR (`CSI Ps SP q`), and as set by default the rest of
//! the time.

mod programs;

use termfiles_terminal_core::Terminal;
use termfiles_terminal_protocol::{Command, CursorShape, Size};

/// A terminal whose cursor is a `default` by default. What it shows is fed
/// to it by hand.
fn terminal(default: CursorShape) -> Terminal {
    terminal_blinking(default, false)
}

/// [`terminal`], with whether its cursor blinks by default.
fn terminal_blinking(shape: CursorShape, blinking: bool) -> Terminal {
    let mut terminal = Terminal::new(
        programs::SH,
        &["-c".into(), "sleep 30".into()],
        None,
        Size::default(),
    )
    .expect("spawn shell");
    terminal.handle(Command::SetDefaultCursor { shape, blinking });
    terminal
}

/// The cursor's shape once `output` has come; `None` while it is hidden.
fn shape_after(terminal: &mut Terminal, output: &str) -> Option<CursorShape> {
    cursor_after(terminal, output).map(|(shape, _)| shape)
}

/// [`shape_after`], with whether the cursor blinks.
fn cursor_after(terminal: &mut Terminal, output: &str) -> Option<(CursorShape, bool)> {
    terminal.feed(output.as_bytes());
    let screen = terminal.screen();
    let screen = screen.lock().expect("screen lock");
    screen.cursor.map(|cursor| (cursor.shape, cursor.blinking))
}

#[test]
fn the_cursor_is_a_block_unless_told_otherwise() {
    let mut terminal =
        Terminal::new(programs::SH, &[], None, Size::default()).expect("spawn shell");
    assert_eq!(shape_after(&mut terminal, "$ "), Some(CursorShape::Block));
}

#[test]
fn the_default_shape_is_the_one_set() {
    for shape in [CursorShape::Block, CursorShape::Bar, CursorShape::Underline] {
        assert_eq!(shape_after(&mut terminal(shape), "$ "), Some(shape));
    }
}

/// Each alone in what comes, as the screen is drawn again only when
/// something on it changed.
#[test]
fn a_program_changes_the_shape() {
    let mut terminal = terminal(CursorShape::Bar);
    for (ps, shape) in [
        (1, CursorShape::Block),
        (3, CursorShape::Underline),
        (5, CursorShape::Bar),
        (2, CursorShape::Block),
        (4, CursorShape::Underline),
        (6, CursorShape::Bar),
    ] {
        let asked = format!("\x1b[{ps} q");
        assert_eq!(shape_after(&mut terminal, &asked), Some(shape), "{ps}");
    }
}

#[test]
fn the_shape_set_comes_back_when_the_program_gives_its_own_up() {
    let mut terminal = terminal(CursorShape::Bar);
    for (how, back) in [
        ("0", "\x1b[0 q"),
        ("no number", "\x1b[ q"),
        ("RIS", "\x1bc"),
    ] {
        let own = shape_after(&mut terminal, "\x1b[2 q");
        assert_eq!(own, Some(CursorShape::Block));
        let after = shape_after(&mut terminal, back);
        assert_eq!(after, Some(CursorShape::Bar), "{how}");
    }
}

/// A full-screen program starts with the shape set too, and one that gives
/// its own up on its way out, before or after it leaves the alternate
/// screen, leaves the shape set behind.
#[test]
fn the_alternate_screen_has_the_shape_set_too() {
    for enter_and_leave in [("\x1b[?1049h", "\x1b[?1049l"), ("\x1b[?47h", "\x1b[?47l")] {
        let (enter, leave) = enter_and_leave;
        for out in [format!("\x1b[0 q{leave}"), format!("{leave}\x1b[0 q")] {
            let mut terminal = terminal(CursorShape::Bar);
            assert_eq!(shape_after(&mut terminal, enter), Some(CursorShape::Bar));
            let own = shape_after(&mut terminal, "\x1b[2 q");
            assert_eq!(own, Some(CursorShape::Block));
            let after = shape_after(&mut terminal, &out);
            assert_eq!(after, Some(CursorShape::Bar), "{out:?}");
        }
    }
}

#[test]
fn a_hidden_cursor_keeps_its_shape_for_when_it_is_shown() {
    let mut terminal = terminal(CursorShape::Bar);
    assert_eq!(shape_after(&mut terminal, "\x1b[?25l"), None);
    assert_eq!(shape_after(&mut terminal, "\x1b[4 q"), None);
    let shown = shape_after(&mut terminal, "\x1b[?25h");
    assert_eq!(shown, Some(CursorShape::Underline));
}

#[test]
fn the_cursor_is_steady_unless_told_otherwise() {
    let mut terminal =
        Terminal::new(programs::SH, &[], None, Size::default()).expect("spawn shell");
    let cursor = cursor_after(&mut terminal, "$ ");
    assert_eq!(cursor, Some((CursorShape::Block, false)));
}

#[test]
fn a_program_says_whether_the_cursor_blinks() {
    for default in [false, true] {
        let mut terminal = terminal_blinking(CursorShape::Bar, default);
        let cursor = cursor_after(&mut terminal, "$ ");
        assert_eq!(cursor, Some((CursorShape::Bar, default)), "by default");
        for (asked, cursor) in [
            ("\x1b[1 q", (CursorShape::Block, true)),
            ("\x1b[2 q", (CursorShape::Block, false)),
            ("\x1b[3 q", (CursorShape::Underline, true)),
            ("\x1b[4 q", (CursorShape::Underline, false)),
            ("\x1b[5 q", (CursorShape::Bar, true)),
            ("\x1b[6 q", (CursorShape::Bar, false)),
            // Mode 12 is not followed, alone or with the cursor shown.
            ("\x1b[?12h", (CursorShape::Bar, false)),
            ("\x1b[?12;25h", (CursorShape::Bar, false)),
            ("\x1b[5 q", (CursorShape::Bar, true)),
            ("\x1b[?12l\x1b[?25h", (CursorShape::Bar, true)),
        ] {
            let now = cursor_after(&mut terminal, asked);
            assert_eq!(now, Some(cursor), "{asked:?}, {default} by default");
        }
    }
}

#[test]
fn the_blinking_set_comes_back_when_the_program_gives_its_own_up() {
    for default in [false, true] {
        let own = if default { "\x1b[6 q" } else { "\x1b[5 q" };
        for back in ["\x1b[0 q", "\x1bc"] {
            let mut terminal = terminal_blinking(CursorShape::Bar, default);
            let cursor = cursor_after(&mut terminal, own);
            assert_eq!(cursor, Some((CursorShape::Bar, !default)), "{own:?}");
            let cursor = cursor_after(&mut terminal, back);
            assert_eq!(cursor, Some((CursorShape::Bar, default)), "{back:?}");
        }
    }
}

/// `cnorm` of `xterm-256color`, which programs that fill the screen leave
/// with, does not stop the cursor.
#[test]
fn a_program_showing_the_cursor_again_leaves_it_blinking() {
    let mut terminal = terminal_blinking(CursorShape::Bar, true);
    let cursor = cursor_after(&mut terminal, "\x1b[?25l\x1b[?12l\x1b[?25h");
    assert_eq!(cursor, Some((CursorShape::Bar, true)));
}

/// A program that hides the cursor to draw its own still has one, which is
/// where what is typed goes.
#[test]
fn a_hidden_cursor_is_still_somewhere() {
    let mut terminal = terminal(CursorShape::Block);
    assert_eq!(shape_after(&mut terminal, "\x1b[?25l\x1b[3;7H"), None);
    let screen = terminal.screen();
    let screen = screen.lock().expect("screen lock");
    assert_eq!(screen.cursor_cell, Some((6, 2)));
}
