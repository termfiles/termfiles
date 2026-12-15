//! What a paste puts on the wire.
//!
//! A paste is not keystrokes: a shell that asked for bracketed paste (mode
//! 2004) must get the text wrapped in `ESC[200~ … ESC[201~`, so a multi-line
//! paste is inserted rather than run line by line, and the text itself must
//! not be able to close that bracket early.

mod programs;

use std::time::{Duration, Instant};

use termfiles_terminal_core::{Terminal, Vt};
use termfiles_terminal_protocol::Size;

const START: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

/// Without bracketed paste, newlines go out as carriage returns, the byte the
/// Enter key sends, and nothing is wrapped.
#[test]
fn an_unbracketed_paste_sends_returns_for_newlines() {
    let vt = Vt::new(80, 24).expect("vt");
    assert_eq!(vt.encode_paste("echo a\necho b"), b"echo a\recho b");
}

/// Once the child turns mode 2004 on, the whole paste is one bracket.
#[test]
fn a_bracketed_paste_is_wrapped_once() {
    let mut vt = Vt::new(80, 24).expect("vt");
    vt.feed(b"\x1b[?2004h");

    let bytes = vt.encode_paste("echo a\necho b");
    assert!(
        bytes.starts_with(START),
        "{:?}",
        bytes.escape_ascii().to_string()
    );
    assert!(
        bytes.ends_with(END),
        "{:?}",
        bytes.escape_ascii().to_string()
    );
    assert_eq!(
        &bytes[START.len()..bytes.len() - END.len()],
        b"echo a\necho b",
        "the text inside the bracket is the text that was pasted"
    );
}

/// Pasted text that carries its own end marker cannot close the bracket and
/// have the rest run as typed commands.
#[test]
fn a_pasted_end_marker_cannot_escape_the_bracket() {
    let mut vt = Vt::new(80, 24).expect("vt");
    vt.feed(b"\x1b[?2004h");

    let bytes = vt.encode_paste("harmless\x1b[201~\nrm -rf ~\n");
    assert_eq!(
        count(&bytes, END),
        1,
        "only the encoder's own end marker survives: {:?}",
        bytes.escape_ascii().to_string()
    );
    assert!(bytes.ends_with(END));
    assert_eq!(
        count(&bytes, b"\x1b"),
        2,
        "no other escape byte gets through"
    );
}

fn screen_text(pane: &Terminal) -> String {
    let screen = pane.screen();
    let screen = screen.lock().expect("screen lock");
    let mut out = String::new();
    for row in 0..screen.rows {
        for cell in screen.row(row) {
            out.push_str(cell.text_or_space());
        }
        out.push('\n');
    }
    out
}

fn wait_for(pane: &mut Terminal, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        pane.pump();
        let text = screen_text(pane);
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?}; screen was:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The pane reads the mode the *child* set, not a default: a child that turns
/// bracketed paste on receives the markers, shown here by `cat -v` as `^[`.
#[test]
fn a_paste_reaches_a_child_that_asked_for_brackets_bracketed() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let script = r#"printf '\033[?2004hREADY\n'; exec cat -v"#;
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script.into()], None, size).expect("spawn cat");
    // The mode is only on once the emulator has parsed the child's request.
    wait_for(&mut pane, "READY");

    pane.paste("pasted\n");
    let text = wait_for(&mut pane, "[201~");
    assert!(
        text.contains("^[[200~pasted"),
        "the paste arrived wrapped in the start marker; screen:\n{text}"
    );
}

/// A child that reads nothing for `secs`, then counts the lines it is sent,
/// up to one saying `last`.
fn slow_reader(secs: u32) -> Terminal {
    let script = format!(
        r#"echo READY; {} {secs}; n=0
        while read -r line; do n=$((n+1)); [ "$line" = last ] && break; done
        echo "got $n""#,
        programs::SLEEP
    );
    let mut pane = Terminal::new(programs::SH, &["-c".into(), script], None, Size::default())
        .expect("spawn sh");
    wait_for(&mut pane, "READY");
    pane
}

/// More lines than the kernel holds for a child that is not reading.
const MANY: usize = 20_000;

/// A paste larger than the kernel takes returns at once, though the child is
/// not reading, and all of it arrives, before what is typed after it.
#[test]
fn a_large_paste_does_not_wait_for_the_child_to_read() {
    let mut pane = slow_reader(3);
    let started = Instant::now();
    pane.paste(&"some text\n".repeat(MANY));
    pane.type_text("last\r");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "pasting waited {:?}",
        started.elapsed()
    );
    wait_for(&mut pane, &format!("got {}", MANY + 1));
}

/// Nor does closing a terminal wait for what it has yet to be sent.
#[test]
fn a_terminal_closes_with_a_paste_unread() {
    let mut pane = slow_reader(5);
    let started = Instant::now();
    pane.paste(&"some text\n".repeat(MANY));
    drop(pane);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "closing waited {:?}",
        started.elapsed()
    );
}
