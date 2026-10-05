//! What a keystroke puts on the wire.
//!
//! These drive a real child through the pane, so they catch an input mistake
//! that a unit test on the key map cannot: the character has to survive the
//! encoder AND land in the child's byte stream. `cat` in a canonical-mode tty
//! echoes what it receives, so the screen is the evidence.
//!
//! The gap this covers: `key_from_name` returned `None` for characters with no
//! physical key of their own (`!`, `{`, `_`, `~`, ...), which dropped the
//! keystroke before its UTF-8 text was ever set — those characters simply could
//! not be typed. A key map unit test does not see this; it passes as soon as the
//! map returns *something*.

use std::time::{Duration, Instant};

use gpui::{Keystroke, Modifiers};
use termfiles_terminal::{Size, TerminalPane};

fn type_keystroke(pane: &mut TerminalPane, key: &str, ch: Option<&str>) {
    pane.key(&Keystroke {
        modifiers: Modifiers::default(),
        key: key.to_owned(),
        key_char: ch.map(str::to_owned),
    });
}

fn screen_text(pane: &TerminalPane) -> String {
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

fn wait_for(pane: &mut TerminalPane, needle: &str, timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        pane.pump();
        let text = screen_text(pane);
        if text.contains(needle) {
            return Ok(text);
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {needle:?}; screen was:\n{text}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Each of these is a character whose key is not on the US layout's unshifted
/// row, so it is exactly the set that used to vanish.
#[test]
fn shifted_and_symbol_characters_reach_the_child() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    // `cat` with no argument echoes every line typed at it.
    let mut pane = TerminalPane::new("/bin/sh", &["-c".into(), "cat".into()], None, size)
        .expect("spawn cat");

    let symbols = ["!", "@", "#", "$", "%", "^", "&", "*", "(", ")", "_", "+"];
    for key in symbols {
        type_keystroke(&mut pane, key, Some(key));
    }

    let expected = symbols.join("");
    let text = wait_for(&mut pane, &expected, Duration::from_secs(10))
        .unwrap_or_else(|err| panic!("{err}"));

    // The tty's line-discipline echo is the evidence: it only repeats bytes that
    // actually arrived at the pty. Asserting on the exact sequence is the
    // regression check — before the fix the screen never showed any of them.
    assert!(
        text.contains(&expected),
        "the symbol run never reached the pty; screen:\n{text}"
    );
}

#[test]
fn layout_specific_and_non_ascii_characters_reach_the_child() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = TerminalPane::new("/bin/sh", &["-c".into(), "cat".into()], None, size)
        .expect("spawn cat");

    // A brace/pipe row user, a JP-layout `_`, and a non-ASCII character all have
    // to arrive as their own UTF-8 text.
    for (key, ch) in [("{", "{"), ("}", "}"), ("|", "|"), ("_", "_"), ("あ", "あ"), ("é", "é")] {
        type_keystroke(&mut pane, key, Some(ch));
    }
    type_keystroke(&mut pane, "enter", None);

    let text = wait_for(&mut pane, "あ", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
    for ch in ["{", "}", "|", "_", "é"] {
        assert!(text.contains(ch), "{ch:?} missing; screen:\n{text}");
    }
}

#[test]
fn control_chords_are_not_sent_as_text() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = TerminalPane::new("/bin/sh", &["-c".into(), "cat".into()], None, size)
        .expect("spawn cat");

    // Ctrl-C must arrive as 0x03, not as the letter `c` (which is what setting
    // the UTF-8 text alongside CTRL would produce).
    pane.key(&Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        key: "c".to_owned(),
        key_char: Some("c".to_owned()),
    });
    type_keystroke(&mut pane, "enter", None);

    let text = wait_for(&mut pane, "^C", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
    assert!(text.contains("^C"), "Ctrl-C should be echoed as ^C; screen:\n{text}");
}
