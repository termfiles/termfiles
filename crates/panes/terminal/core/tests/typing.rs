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

mod programs;

use std::time::{Duration, Instant};

use termfiles_terminal_core::Terminal;
use termfiles_terminal_protocol::{KeyAction, Size};
use termfiles_terminal_protocol::{Keystroke, Mods};

fn type_keystroke(pane: &mut Terminal, key: &str, ch: Option<&str>) {
    pane.key(
        &Keystroke {
            modifiers: Mods::default(),
            key: key.to_owned(),
            key_char: ch.map(str::to_owned),
        },
        KeyAction::Press,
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

fn wait_for(pane: &mut Terminal, needle: &str, timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        pane.pump();
        let text = screen_text(pane);
        if text.contains(needle) {
            return Ok(text);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for {needle:?}; screen was:\n{text}"
            ));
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
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), "cat".into()], None, size).expect("spawn cat");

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
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), "cat".into()], None, size).expect("spawn cat");

    // A brace/pipe row user, a JP-layout `_`, and a non-ASCII character all have
    // to arrive as their own UTF-8 text.
    for (key, ch) in [
        ("{", "{"),
        ("}", "}"),
        ("|", "|"),
        ("_", "_"),
        ("あ", "あ"),
        ("é", "é"),
    ] {
        type_keystroke(&mut pane, key, Some(ch));
    }
    type_keystroke(&mut pane, "enter", None);

    // The last of them, so that all have had the time to.
    let text =
        wait_for(&mut pane, "é", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
    for ch in ["{", "}", "|", "_", "あ"] {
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
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), "cat".into()], None, size).expect("spawn cat");

    // Ctrl-C must arrive as 0x03, not as the letter `c` (which is what setting
    // the UTF-8 text alongside CTRL would produce).
    pane.key(
        &Keystroke {
            modifiers: Mods {
                control: true,
                ..Mods::default()
            },
            key: "c".to_owned(),
            key_char: Some("c".to_owned()),
        },
        KeyAction::Press,
    );
    type_keystroke(&mut pane, "enter", None);

    let text =
        wait_for(&mut pane, "^C", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
    assert!(
        text.contains("^C"),
        "Ctrl-C should be echoed as ^C; screen:\n{text}"
    );
}

/// A key release reaches the child when it asked for events, and lands as a
/// release — not as another press of the same key.
///
/// This is the wiring the unit test cannot see: the pane has to route key-up to
/// the encoder with the release action, and the encoder's own buffer handling
/// has to be able to produce a sequence that does not fit its first guess (a
/// release is longer than the press it follows, which is exactly the case that
/// silently produced nothing).
#[test]
fn a_release_reaches_the_child_that_asked_for_events() {
    let size = Size {
        rows: 24,
        cols: 80,
        cell_width: 8,
        cell_height: 16,
    };
    // Enable the protocol, then let `cat` echo stdin — canonical mode line
    // buffering would hold the bytes until a newline, so the raw bytes are not
    // readable any other way.
    let script = format!(
        "printf '\\033[>3u'; printf 'READY\\n'; {} -c cat",
        programs::SH
    );
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size).expect("spawn child");
    wait_for(&mut pane, "READY", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));

    // Press and release of Ctrl+A. The protocol says `CSI 97;5u` for the press
    // and `CSI 97;5:3u` for the release: same key and modifiers, with the event
    // type after a colon.
    let ctrl_a = Keystroke {
        modifiers: Mods {
            control: true,
            ..Mods::default()
        },
        key: "a".to_owned(),
        key_char: Some("a".to_owned()),
    };
    pane.key(&ctrl_a, KeyAction::Press);
    pane.key_released(&ctrl_a);

    // The tty echoes control characters in caret notation (the same reason the
    // Ctrl-C test looks for `^C`), so ESC shows up as `^[`.
    let text = wait_for(&mut pane, "^[[97;5:3u", Duration::from_secs(10))
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        text.contains("^[[97;5u"),
        "the press should be there too:\n{text}"
    );
}

/// A terminal with `cat` running, and forty lines of output fed to it, so
/// most of them are in the scrollback, viewed from three rows back.
fn scrolled_back_with_cat() -> Terminal {
    let size = Size {
        cols: 20,
        rows: 5,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), "cat".into()], None, size).expect("spawn cat");
    let lines: String = (0..40).map(|n| format!("line {n}\r\n")).collect();
    pane.feed(lines.as_bytes());
    pane.scroll(-3);
    assert_eq!(scrolled_back_by(&pane), 3);
    pane
}

fn scrolled_back_by(pane: &Terminal) -> usize {
    pane.screen().lock().expect("screen lock").scroll_below
}

/// Typing while looking at the scrollback jumps back to the live end, where
/// what is typed shows up.
#[test]
fn a_key_typed_while_scrolled_back_jumps_to_the_live_end() {
    let mut pane = scrolled_back_with_cat();
    type_keystroke(&mut pane, "a", Some("a"));
    assert_eq!(scrolled_back_by(&pane), 0);
}

#[test]
fn text_typed_while_scrolled_back_jumps_to_the_live_end() {
    let mut pane = scrolled_back_with_cat();
    pane.type_text("あ");
    assert_eq!(scrolled_back_by(&pane), 0);
}

/// A lone modifier sends nothing, so it leaves the view where it is: Shift
/// held for a Shift+wheel, say.
#[test]
fn a_lone_modifier_leaves_the_view_scrolled_back() {
    let mut pane = scrolled_back_with_cat();
    pane.key(
        &Keystroke {
            modifiers: Mods {
                shift: true,
                ..Mods::default()
            },
            key: "shift".to_owned(),
            key_char: None,
        },
        KeyAction::Press,
    );
    assert_eq!(scrolled_back_by(&pane), 3);
}
