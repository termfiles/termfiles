//! The output of the last command, which the shell's marks (OSC 133) set
//! apart from its prompts and what is typed at them.

use termfiles_terminal_core::Vt;

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

/// A command typed at a prompt, run, and printing `lines` lines.
fn command(vt: &mut Vt, name: &str, lines: usize) {
    vt.feed(format!("{PROMPT}{name}\r\n\x1b]133;C\x07").as_bytes());
    for line in 0..lines {
        vt.feed(format!("{name} {line}\r\n").as_bytes());
    }
    vt.feed(b"\x1b]133;D;0\x07");
}

fn numbered(name: &str, lines: usize) -> String {
    (0..lines)
        .map(|line| format!("{name} {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn at_a_prompt_it_is_the_output_of_the_command_before() {
    let mut vt = Vt::new(20, 5).expect("vt");
    command(&mut vt, "first", 3);
    command(&mut vt, "second", 2);
    vt.feed(PROMPT.as_bytes());
    assert_eq!(vt.last_output(), Some(numbered("second", 2)));
}

/// All of it, however far back into the scrollback it reaches.
#[test]
fn a_long_output_is_taken_whole() {
    let mut vt = Vt::new(20, 5).expect("vt");
    command(&mut vt, "long", 500);
    vt.feed(PROMPT.as_bytes());
    assert_eq!(vt.last_output(), Some(numbered("long", 500)));
}

#[test]
fn while_a_command_runs_it_is_its_output_so_far() {
    let mut vt = Vt::new(20, 5).expect("vt");
    command(&mut vt, "first", 3);
    vt.feed(format!("{PROMPT}running\r\n\x1b]133;C\x07so far\r\n").as_bytes());
    assert_eq!(vt.last_output(), Some("so far".to_owned()));
}

/// A command that printed nothing has no output, rather than the one
/// before it.
#[test]
fn a_command_that_printed_nothing_has_none() {
    let mut vt = Vt::new(20, 5).expect("vt");
    command(&mut vt, "first", 3);
    command(&mut vt, "quiet", 0);
    vt.feed(PROMPT.as_bytes());
    assert_eq!(vt.last_output(), None);
}

/// Before any command there is none, even with text above the prompt.
#[test]
fn at_the_first_prompt_there_is_none() {
    let mut vt = Vt::new(20, 5).expect("vt");
    vt.feed(format!("welcome\r\n{PROMPT}").as_bytes());
    assert_eq!(vt.last_output(), None);
}

/// Without the marks, nothing tells a command's output from the rest.
#[test]
fn without_marks_there_is_none() {
    let mut vt = Vt::new(20, 5).expect("vt");
    vt.feed(b"$ ls\r\na\r\nb\r\n$ ");
    assert_eq!(vt.last_output(), None);
}

/// A prompt of three rows, as starship draws one: a blank row, a row of
/// details, and the row typed at, where nushell puts its right prompt and
/// marks that as a prompt of its own (`OSC 133;P;k=r`).
const TALL_PROMPT: &str =
    "\x1b]133;A\x07\r\ndetails\r\n> \x1b7\x1b[99C\x1b]133;P;k=r\x07\x1b8\x1b]133;B\x07";

/// The right prompt's mark does not make the row typed at a prompt apart
/// from the rows above it.
#[test]
fn a_right_prompt_is_part_of_the_prompt_it_is_on() {
    let mut vt = Vt::new(20, 5).expect("vt");
    for name in ["first", "second"] {
        vt.feed(
            format!("{TALL_PROMPT}{name}\r\n\x1b]133;C\x07{name} out\r\n\x1b]133;D;0\x07")
                .as_bytes(),
        );
    }
    vt.feed(TALL_PROMPT.as_bytes());
    assert_eq!(vt.last_output(), Some("second out".to_owned()));

    vt.scroll_to_prompt(-1);
    let mut screen = termfiles_terminal_protocol::Screen::new(20, 5);
    vt.update_screen(&mut screen);
    let row: String = screen
        .row(1)
        .iter()
        .map(|cell| cell.text_or_space())
        .collect();
    assert_eq!(
        row.trim_end(),
        "details",
        "the prompt's first row at the top"
    );
}

/// With a prompt of several rows, too, a command that printed nothing has
/// no output, rather than the one before it.
#[test]
fn after_a_tall_prompt_a_command_that_printed_nothing_has_none() {
    let mut vt = Vt::new(20, 5).expect("vt");
    vt.feed(
        format!("{TALL_PROMPT}first\r\n\x1b]133;C\x07first out\r\n\x1b]133;D;0\x07").as_bytes(),
    );
    vt.feed(format!("{TALL_PROMPT}quiet\r\n\x1b]133;C\x07\x1b]133;D;0\x07").as_bytes());
    vt.feed(TALL_PROMPT.as_bytes());
    assert_eq!(vt.last_output(), None);
}
