//! Prompts left with nothing typed at them: each is a block of its own, and
//! none is a command run.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, Frame, Screen};

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

fn vt() -> Vt {
    let mut vt = Vt::new(40, 12).expect("vt");
    vt.set_blocks(Some(Blocks {
        output_rows: 0,
        trims_prompts: true,
    }));
    vt
}

fn frames(vt: &mut Vt) -> Vec<Frame> {
    let mut screen = Screen::new(40, 12);
    vt.update_screen(&mut screen);
    screen.frames
}

fn rows(vt: &mut Vt) -> Vec<usize> {
    let frames = frames(vt);
    frames.iter().map(|frame| frame.block).collect()
}

fn run(vt: &mut Vt, command: &str) {
    vt.feed(format!("{PROMPT}{command}\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07").as_bytes());
}

/// Nushell says that a command starts as Enter is pressed with nothing typed,
/// and never that it ended.
#[test]
fn typing_after_an_empty_one_is_not_a_command_running() {
    let mut vt = vt();
    run(&mut vt, "one");
    vt.feed(format!("{PROMPT}\r\n\x1b]133;C\x07{PROMPT}t").as_bytes());
    assert_eq!(rows(&mut vt), [0, 2, 3]);
    for frame in &frames(&mut vt)[1..] {
        assert!(!frame.command && frame.running.is_none(), "{frame:?}");
    }
    // The next that is run is.
    vt.feed(b"wo\r\n\x1b]133;C\x07");
    let last = *frames(&mut vt).last().expect("a block");
    assert!(last.command && last.running.is_some());
}

/// Whether the shell says that something ended (Ctrl+C) or nothing at all.
#[test]
fn each_is_a_block() {
    for between in ["\r\n\x1b]133;D;130\x07", "\r\n"] {
        let mut vt = vt();
        vt.feed(format!("{PROMPT}{between}{PROMPT}{between}{PROMPT}").as_bytes());
        assert_eq!(rows(&mut vt), [0, 1, 2], "{between:?}");
    }
}

/// A shell draws the prompt again as it is typed at, also one of several rows
/// and with a right prompt, and marks it anew each time.
#[test]
fn one_drawn_again_is_the_same() {
    let tall = "\x1b]133;A;k=i\x07~/dir\r\n\x1b]133;P;k=r\x07$ \x1b]133;B\x07";
    let mut vt = vt();
    run(&mut vt, "one");
    vt.feed(tall.as_bytes());
    for _ in 0..3 {
        vt.feed(format!("\r\x1b[A\x1b[J{tall}").as_bytes());
        assert_eq!(rows(&mut vt), [0, 2]);
    }
    vt.feed(format!("\r\n{tall}").as_bytes());
    assert_eq!(rows(&mut vt), [0, 2, 4]);
}

/// They stay apart in the scrollback, at another width, and as the oldest rows
/// of a long output above them go.
#[test]
fn they_stay_apart() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}\r\n{PROMPT}\r\n").as_bytes());
    vt.feed(format!("{PROMPT}long\r\n\x1b]133;C\x07").as_bytes());
    for _ in 0..20 {
        vt.feed("line\r\n".repeat(1000).as_bytes());
    }
    vt.feed(format!("\x1b]133;D;0\x07{PROMPT}\r\n{PROMPT}\r\n{PROMPT}").as_bytes());
    let last = *rows(&mut vt).last().expect("a block");
    assert!(last < 16_000, "{last}");
    assert!(rows(&mut vt).ends_with(&[last - 2, last - 1, last]));
    vt.resize(20, 12, 8, 16);
    assert!(rows(&mut vt).ends_with(&[last - 2, last - 1, last]));
    vt.scroll(-(last as isize));
    assert!(rows(&mut vt).starts_with(&[0, 1, 2]), "{:?}", rows(&mut vt));
}

/// The last output is the last command's, past them.
#[test]
fn the_last_output_is_before_them() {
    let mut vt = vt();
    run(&mut vt, "one");
    vt.feed(format!("{PROMPT}\r\n{PROMPT}\r\n{PROMPT}").as_bytes());
    assert_eq!(vt.last_output().as_deref(), Some("out"));
    run(&mut vt, "two");
    vt.feed(format!("{PROMPT}quiet\r\n\x1b]133;C\x07\x1b]133;D;0\x07{PROMPT}").as_bytes());
    assert_eq!(vt.last_output(), None, "of one that printed nothing");
}
