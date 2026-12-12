//! What a keystroke puts on the wire, and how many times.
//!
//! The IME arrives by a road the key path never touches: gpui sends a commit
//! through the window's *input handler*, not as a key event. The Wayland
//! backend is even more specific — a commit of exactly one byte is turned into a
//! key event, while anything longer goes to the handler — so text with no ASCII
//! form (every Japanese character) only takes the second road. A terminal with
//! no handler lost it silently, which is why `a` typed and `あ` did not.
//!
//! Registering that handler creates a second hazard, and this file pins both
//! halves of it: gpui hands every printable key's character to the input handler
//! as *text* after its key event (an IME-enabled window assumes the focus is a
//! text field that needs the text as well as the key), so a terminal that reads
//! both types each character twice (`ls` → `llss`). The terminal consumes the
//! key and stops it propagating.

#[path = "../core/tests/programs/mod.rs"]
mod programs;

use std::time::{Duration, Instant};

use gpui::{
    Context, Entity, EntityInputHandler, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, Styled, TestAppContext, Window,
};
use termfiles_terminal::{
    CellMetrics, Command, KeyAction, Size, TerminalElement, TerminalPane, TerminalStyle,
    new_terminal,
};

fn size() -> Size {
    Size {
        rows: 24,
        cols: 80,
        cell_width: 8,
        cell_height: 16,
    }
}

fn style() -> TerminalStyle {
    TerminalStyle::default()
}

/// The terminal inside a window with the same wiring `Root` has: a focus handle
/// the pane owns, and a key handler that hands the keystroke to the terminal and
/// then stops it from propagating.
///
/// `Root` lives in the binary crate, so this mirrors those decisions rather than
/// importing them. What it runs is the real element, the real input handler and
/// the real pane.
struct Harness {
    pane: Entity<TerminalPane>,
    focus: FocusHandle,
}

impl Render for Harness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = style();
        let metrics = CellMetrics::measure_in(&style, cx);
        let element = TerminalElement::new(self.pane.read(cx).screen(), style, metrics)
            .with_input(self.pane.clone(), self.focus.clone());
        gpui::div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|harness, event: &KeyDownEvent, _window, cx| {
                let action = if event.is_held {
                    KeyAction::Repeat
                } else {
                    KeyAction::Press
                };
                harness
                    .pane
                    .update(cx, |pane, cx| pane.key(&event.keystroke, action, cx));
                // The same switch the platform checks before handing the
                // character to the input handler a second time.
                cx.stop_propagation();
            }))
            .child(element)
    }
}

fn spawn(cx: &mut TestAppContext) -> (Entity<TerminalPane>, gpui::AnyWindowHandle) {
    let pane = cx.update(|cx| {
        new_terminal(
            programs::SH,
            &["-c".into(), "cat".into()],
            None,
            &[],
            size(),
            cx,
        )
        .expect("spawn cat")
    });
    let window = cx.add_window({
        let pane = pane.clone();
        move |window, cx| Harness {
            pane,
            focus: {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                focus
            },
        }
    });
    (pane, window.into())
}

fn screen_chars(pane: &TerminalPane) -> String {
    let screen = pane.screen();
    let screen = screen.lock().expect("screen lock");
    let mut out = String::new();
    for row in 0..screen.rows {
        for cell in screen.row(row) {
            out.push_str(cell.text_or_space());
        }
        out.push('\n');
    }
    out.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// A commit reaches the child as its UTF-8 bytes.
#[gpui::test]
fn an_ime_commit_reaches_the_child(cx: &mut TestAppContext) {
    let pane = cx.update(|cx| {
        new_terminal(
            programs::SH,
            &["-c".into(), "cat".into()],
            None,
            &[],
            size(),
            cx,
        )
        .expect("spawn cat")
    });

    // A commit is `replace_text_in_range(None, text)` — no range, because the
    // terminal reports no document.
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.replace_text_in_range(None, "日本語", window, cx);
            // The child echoes in canonical mode, so close the line to get it out.
            pane.send(Command::TypeText("\n".into()), cx);
        });
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive = pane.update(cx, |pane, cx| {
            pane.read_now(cx);
            pane.is_running()
        });
        let text = pane.read_with(cx, |pane, _| screen_chars(pane));
        if text.contains("日本語") {
            return;
        }
        assert!(alive, "the child died; screen was:\n{text}");
        assert!(Instant::now() < deadline, "timed out; screen was:\n{text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Typing goes to the child once, not twice.
///
/// This is the regression the input handler introduced. `simulate_keystrokes`
/// drives the same path the platform does, including gpui's own fallback that
/// hands the character to the input handler when the key event propagates —
/// which is exactly the second copy.
#[gpui::test]
fn a_typed_letter_is_sent_once(cx: &mut TestAppContext) {
    let (pane, window) = spawn(cx);

    cx.simulate_keystrokes(window, "l s");
    pane.update(cx, |pane, cx| pane.send(Command::TypeText("\n".into()), cx));

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive = pane.update(cx, |pane, cx| {
            pane.read_now(cx);
            pane.is_running()
        });
        let text = pane.read_with(cx, |pane, _| screen_chars(pane));
        if text.contains("ls") {
            assert!(
                !text.contains("llss"),
                "the character was sent twice; screen was:\n{text}"
            );
            return;
        }
        assert!(alive, "the child died; screen was:\n{text}");
        assert!(Instant::now() < deadline, "timed out; screen was:\n{text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
