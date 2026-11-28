//! The Kitty keyboard protocol, end to end: the child's `CSI > 1 u` reaches the
//! terminal, and from then on modified keys are encoded in the protocol's form
//! rather than as legacy control bytes.
//!
//! These drive a real child, because the half that is easy to get wrong is the
//! handshake — the enable sequence only counts once it is parsed by the same
//! emulator the encoder is configured from.

mod programs;

use std::time::{Duration, Instant};

use gpui::{Keystroke, Modifiers};
use termfiles_terminal::{KeyAction, KeyEncoder, Size, TerminalPane, Vt};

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
            return Err(format!(
                "timed out waiting for {needle:?}; screen was:\n{text}"
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A child that enables the protocol on startup (`CSI > 1 u`), the way an
/// interactive application does, prints a marker so the test can tell the
/// enable sequence has been parsed, then echoes its input in hex.
const ENABLE_THEN_HEXDUMP: &str = "printf '\\033[>1u'; printf 'READY\\n'; while read -r line; do printf 'GOT:%s\\n' \"$(printf %s \"$line\" | od -An -tx1 | tr -d ' \\n')\"; done";

#[test]
fn ctrl_letter_becomes_csi_u_after_the_child_enables_the_protocol() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = TerminalPane::new(
        programs::SH,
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
    pane.key(&ks("c", Some("c"), ctrl()), KeyAction::Press);
    pane.key(&ks("enter", None, Modifiers::default()), KeyAction::Press);

    // CSI 99 ; 5 u is `ESC [ 99;5u`: the `c` key with Ctrl.
    let text =
        wait_for(&mut pane, "GOT:", Duration::from_secs(10)).unwrap_or_else(|err| panic!("{err}"));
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
    let before = encoder
        .encode(vt.terminal(), &ctrl_c, KeyAction::Press)
        .to_vec();
    assert_eq!(before, vec![0x03], "legacy Ctrl+C is the control byte");

    vt.feed(b"\x1b[>1u");

    let after = encoder
        .encode(vt.terminal(), &ctrl_c, KeyAction::Press)
        .to_vec();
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
    assert_eq!(
        encoder.encode(vt.terminal(), &ctrl_shift_a, KeyAction::Press),
        b"\x1b[97;6u"
    );

    // Ctrl+Space has no text at all, so it depends on the codepoint alone.
    let ctrl_space = ks("space", None, ctrl());
    assert_eq!(
        encoder.encode(vt.terminal(), &ctrl_space, KeyAction::Press),
        b"\x1b[32;5u"
    );

    // Turning the protocol back off returns to legacy bytes.
    vt.feed(b"\x1b[=0u");
    assert_eq!(
        encoder.encode(vt.terminal(), &ctrl_c, KeyAction::Press),
        &[0x03]
    );
}

/// Once the child asks for events, a hold's repeat and its release are encoded
/// as the protocol's own event types.
///
/// What a repeat produces depends on the key, and both are correct:
///
/// - A **text** key repeats its text (`a`), because a held key has to keep
///   typing — that is what "repeat" means to the child, and encoding it as
///   `CSI 97;1:2u` would type one letter where the user typed five.
/// - A **functional** key reports `:2`, because there is no text to repeat and
///   the protocol's whole point is to tell the child the key is still down.
///
/// The release is the case that has to be exact, and it is the same for both:
/// `key_released` says release, otherwise the child sees a key that never lifts.
#[test]
fn a_held_key_reports_its_repeat_and_release() {
    let mut vt = Vt::new(80, 24).expect("vt");
    let mut encoder = KeyEncoder::new().expect("encoder");
    encoder.configure();

    // `CSI > 3 u` is DISAMBIGUATE | REPORT_EVENTS: what an application that
    // wants key-up sends.
    vt.feed(b"\x1b[>3u");

    let a = ks("a", Some("a"), Modifiers::default());
    let up = ks("up", None, Modifiers::default());

    assert_eq!(encoder.encode(vt.terminal(), &a, KeyAction::Press), b"a");
    assert_eq!(
        encoder.encode(vt.terminal(), &a, KeyAction::Repeat),
        b"a",
        "a held text key keeps typing"
    );
    assert_eq!(encoder.key_released(vt.terminal(), &a), b"\x1b[97;1:3u");

    // A functional key has nothing to repeat, so it reports the event type.
    assert_eq!(
        encoder.encode(vt.terminal(), &up, KeyAction::Press),
        b"\x1b[1;1:1A"
    );
    assert_eq!(
        encoder.encode(vt.terminal(), &up, KeyAction::Repeat),
        b"\x1b[1;1:2A",
        "a held functional key reports the repeat the protocol asked for"
    );
    assert_eq!(encoder.key_released(vt.terminal(), &up), b"\x1b[1;1:3A");

    // A second press after the release is a fresh press, not a repeat.
    assert_eq!(encoder.encode(vt.terminal(), &a, KeyAction::Press), b"a");
}

/// The same sequence against a child that never asked for events: no repeat
/// event and no release event are reported, so an application that only knows
/// key-downs never sees a phantom keystroke. A held text key still repeats its
/// text, which is the legacy behaviour every terminal has.
#[test]
fn legacy_mode_reports_no_events() {
    let vt = Vt::new(80, 24).expect("vt");
    let mut encoder = KeyEncoder::new().expect("encoder");
    encoder.configure();

    let a = ks("a", Some("a"), Modifiers::default());
    let up = ks("up", None, Modifiers::default());

    assert_eq!(encoder.encode(vt.terminal(), &a, KeyAction::Press), b"a");
    assert_eq!(
        encoder.encode(vt.terminal(), &a, KeyAction::Repeat),
        b"a",
        "a held text key keeps typing"
    );
    assert_eq!(
        encoder.key_released(vt.terminal(), &a),
        b"",
        "legacy encoding does not know releases"
    );
    assert_eq!(
        encoder.encode(vt.terminal(), &up, KeyAction::Press),
        b"\x1b[A"
    );
    assert_eq!(
        encoder.encode(vt.terminal(), &up, KeyAction::Repeat),
        b"\x1b[A",
        "a held functional key repeats the same sequence"
    );
    assert_eq!(encoder.key_released(vt.terminal(), &up), b"");
}
