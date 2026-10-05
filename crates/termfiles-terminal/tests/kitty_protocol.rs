//! The Kitty keyboard protocol, end to end: the child's `CSI > 1 u` reaches the
//! terminal, and from then on modified keys are encoded in the protocol's form
//! rather than as legacy control bytes.
//!
//! These drive a real child, because the half that is easy to get wrong is the
//! handshake — the enable sequence only counts once it is parsed by the same
//! emulator the encoder is configured from.

use std::time::{Duration, Instant};

use gpui::{Keystroke, Modifiers};
use termfiles_terminal::{KeyEncoder, Size, TerminalPane, Vt};

/// A keystroke as GPUI would report it for a US layout.
fn ks(key: &str, ch: Option<&str>, mods: Modifiers) -> Keystroke {
    Keystroke {
        modifiers: mods,
        key: key.to_owned(),
        key_char: ch.map(str::to_owned),
    }
}

fn ctrl() -> Modifiers {
    Modifiers {
        control: true,
        ..Modifiers::default()
    }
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

/// A child that enables the protocol on startup (`CSI > 1 u`), the way an
/// interactive application does, prints a marker so the test can tell the
/// enable sequence has been parsed, then echoes its input in hex.
const ENABLE_THEN_HEXDUMP: &str =
    "printf '\\033[>1u'; printf 'READY\\n'; while read -r line; do printf 'GOT:%s\\n' \"$(printf %s \"$line\" | od -An -tx1 | tr -d ' \\n')\"; done";

#[test]
fn ctrl_letter_becomes_csi_u_after_the_child_enables_the_protocol() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = TerminalPane::new(
        "/bin/sh",
        &["-c".into(), ENABLE_THEN_HEXDUMP.into()],
        None,
        size,
    )
    .expect("spawn shell");

    // The encoder reads its mode from the emulator, so the child's enable
    // sequence has to be parsed before a keystroke means anything: sending keys
    // first produces legacy bytes, and for Ctrl+C that is a SIGINT.
    wait_for(&mut pane, "READY", Duration::from_secs(10)).expect("child enables the protocol");

    // `read` needs a line to hand back; Enter ends it and is encoded as CR, so
    // the bytes it contributes are stripped before comparing.
    pane.key(&ks("c", Some("c"), ctrl()));
    pane.key(&ks("enter", None, Modifiers::default()));

    // CSI 99 ; 5 u is `ESC [ 99;5u`: the `c` key with Ctrl.
    let text = wait_for(&mut pane, "GOT:", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
    assert!(
        text.contains("1b5b39393b3575"),
        "Ctrl+C should be the Kitty form of `c`; screen:\n{text}"
    );
}

#[test]
fn encoder_uses_the_terminal_modes_it_is_given() {
    // The handshake half, without a child: parse the enable sequence, then ask
    // the encoder what the same keystroke produces.
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let _ = size;

    let mut vt = Vt::new(80, 24).expect("vt");
    let mut encoder = KeyEncoder::new().expect("encoder");
    encoder.configure();

    let ctrl_c = ks("c", Some("c"), ctrl());
    let before = encoder.encode(vt.terminal(), &ctrl_c).to_vec();
    assert_eq!(before, vec![0x03], "legacy Ctrl+C is the control byte");

    vt.feed(b"\x1b[>1u");

    let after = encoder.encode(vt.terminal(), &ctrl_c).to_vec();
    assert_eq!(
        after, b"\x1b[99;5u",
        "after the child enables the protocol, Ctrl+C is the Kitty form"
    );

    // Ctrl+Shift+A keeps its identity: without the unshifted codepoint the
    // encoder cannot find the key's entry and the letter arrives as text.
    let ctrl_shift_a = ks(
        "a",
        Some("A"),
        Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(encoder.encode(vt.terminal(), &ctrl_shift_a), b"\x1b[97;6u");

    // Ctrl+Space has no text at all, so it depends on the codepoint alone.
    let ctrl_space = ks("space", None, ctrl());
    assert_eq!(encoder.encode(vt.terminal(), &ctrl_space), b"\x1b[32;5u");

    // Turning the protocol back off returns to legacy bytes.
    vt.feed(b"\x1b[=0u");
    assert_eq!(encoder.encode(vt.terminal(), &ctrl_c), &[0x03]);
}
