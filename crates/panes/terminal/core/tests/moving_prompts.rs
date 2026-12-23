//! A prompt of several rows that the shell moves the cursor down over, rather
//! than ending each row with a line feed, as nushell does since 0.118. The
//! emulator then marks only the first of its rows as a prompt's.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, Screen};

/// What nushell 0.118 sends to draw starship's prompt: an empty row, one that
/// says where it is, and the one typed at.
const PROMPT: &str = "\x1b[?25l          \r\x1b[0m\x1b[?25l\r\n\r\n\x1b[2A\x1b[K\x1b[2G\x1b[J\x1b[1G\
     \x1b]133;A;k=i;click_events=1;redraw=0\x1b\\\x1b[1B\x1b[1G\x1b[39mnu at /tmp \
     \x1b[1B\x1b[1G\x1b[1;32m>\x1b[0m \x1b]133;B\x1b\\\x1b[3G\x1b[?25h";

fn vt() -> Vt {
    let mut vt = Vt::new(40, 12).expect("vt");
    vt.set_blocks(Some(Blocks {
        output_rows: 0,
        trims_prompts: true,
    }));
    vt
}

fn run(vt: &mut Vt, command: &str, output: &str) {
    vt.feed(format!("{PROMPT}{command}\r\n\x1b]133;C\x1b\\{output}\x1b]133;D;0\x1b\\").as_bytes());
}

fn drawn(vt: &mut Vt) -> (Screen, Vec<String>) {
    let mut screen = Screen::new(40, 12);
    vt.update_screen(&mut screen);
    let text = |row: u16| {
        let text: String = { screen.row(row).iter() }
            .map(|cell| cell.text_or_space())
            .collect();
        text.trim_end().to_string()
    };
    let rows = (0..screen.rows).map(text).collect();
    (screen, rows)
}

#[test]
fn its_empty_rows_are_left_out_and_its_output_is_told_apart() {
    let mut vt = vt();
    run(&mut vt, "echo hello", "hello\r\n");
    run(&mut vt, "two", "one\r\n  two\r\n");
    let (screen, rows) = drawn(&mut vt);
    assert_eq!(
        rows[1..9],
        [
            "nu at /tmp",
            "> echo hello",
            "hello",
            "",
            "nu at /tmp",
            "> two",
            "one",
            "  two"
        ],
        "{rows:#?}"
    );
    let outputs = screen.frames.iter().filter_map(|frame| frame.output);
    let outputs: Vec<usize> = outputs.map(|output| output.rows).collect();
    assert_eq!(outputs, [1, 3], "the last with the cursor's row");
    assert!(screen.frames.iter().all(|frame| frame.command));
    assert!(screen.frames.iter().all(|frame| frame.run.is_some()));

    assert_eq!(vt.last_output().as_deref(), Some("one\n  two"));
    vt.fold_last_output();
    assert_eq!(drawn(&mut vt).0.folded.len(), 1);
}

#[test]
fn its_command_is_kept_at_the_top_of_the_view() {
    let mut vt = vt();
    let lines: String = (0..30).map(|line| format!("line {line}\r\n")).collect();
    run(&mut vt, "many", &lines);
    let (screen, _) = drawn(&mut vt);
    let pinned = screen.pinned.expect("the command");
    let pinned: String = pinned.iter().map(|cell| cell.text_or_space()).collect();
    assert_eq!(pinned.trim_end(), "> many");
}

/// One left with nothing typed is a block of its own.
#[test]
fn one_with_nothing_typed_is_apart_from_the_next() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}\r\n{PROMPT}\r\n").as_bytes());
    run(&mut vt, "echo hello", "hello\r\n");
    let (screen, _) = drawn(&mut vt);
    let commands: Vec<bool> = screen.frames.iter().map(|frame| frame.command).collect();
    assert_eq!(commands, [false, false, true], "{:#?}", screen.frames);
    assert_eq!(vt.last_output().as_deref(), Some("hello"));
}

/// A row it moves past with nothing on it is its own, not output.
#[test]
fn an_empty_row_within_it_is_not_output() {
    let mut vt = vt();
    vt.feed(
        b"\x1b]133;A\x1b\\top\x1b[2B\x1b[1G> \x1b]133;B\x1b\\ls\r\n\x1b]133;C\x1b\\\r\nfile\r\n",
    );
    let (screen, _) = drawn(&mut vt);
    let output = screen.frames[0].output.expect("its output");
    assert_eq!(
        output.first, 3,
        "an empty row the command printed is output"
    );
    assert!(screen.frames[0].command);
    assert!(screen.frames[0].running.is_some());
}
