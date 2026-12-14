//! The cursor blinking, through real paints: each turn is drawn because the
//! one before it was, so what matters is what sets the timer going, and
//! what leaves it stopped.

#[path = "../core/tests/programs/mod.rs"]
mod programs;

use std::time::Duration;

use gpui::{
    Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window,
};
use termfiles_terminal::{
    CellMetrics, Command, CursorShape, Size, TerminalElement, TerminalPane, TerminalStyle,
    new_terminal,
};

/// How long the cursor is shown, and then hidden.
const TURN: Duration = Duration::from_millis(300);

/// A terminal in a window, drawn while `shown`.
struct Harness {
    pane: Entity<TerminalPane>,
    focus: FocusHandle,
    shown: bool,
    turn: Duration,
}

impl Render for Harness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = TerminalStyle {
            cursor_blink: self.turn,
            ..TerminalStyle::default()
        };
        let metrics = CellMetrics::measure_in(&style, cx);
        gpui::div()
            .size_full()
            .track_focus(&self.focus)
            .children(self.shown.then(|| {
                TerminalElement::new(self.pane.read(cx).screen(), style, metrics)
                    .with_input(self.pane.clone(), self.focus.clone())
            }))
    }
}

/// A focused terminal in the active window, its cursor blinking or not,
/// which has shown `hello`.
fn terminal(
    blinking: bool,
    cx: &mut TestAppContext,
) -> (Entity<Harness>, Entity<TerminalPane>, VisualTestContext) {
    let pane = cx.update(|cx| {
        let args = ["-c".into(), "sleep 30".into()];
        let pane = new_terminal(programs::SH, &args, None, &[], Size::default(), cx);
        pane.expect("spawn")
    });
    let shape = CursorShape::Bar;
    pane.update(cx, |pane, cx| {
        pane.send(Command::SetDefaultCursor { shape, blinking }, cx);
        pane.send(Command::Feed(b"hello".to_vec()), cx);
    });
    let window = cx.add_window({
        let pane = pane.clone();
        move |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Harness {
                pane,
                focus,
                shown: true,
                turn: TURN,
            }
        }
    });
    let harness = window.root(cx).expect("the window is open");
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (harness, pane, cx)
}

/// Let `turns` of the cursor's turns go by, and say whether it is drawn.
fn drawn_after(turns: f32, pane: &Entity<TerminalPane>, cx: &mut VisualTestContext) -> bool {
    cx.executor().advance_clock(TURN.mul_f32(turns));
    cx.run_until_parked();
    pane.read_with(cx, |pane, _| !pane.cursor_is_out())
}

fn is_blinking(pane: &Entity<TerminalPane>, cx: &mut VisualTestContext) -> bool {
    pane.read_with(cx, |pane, _| pane.is_blinking())
}

#[gpui::test]
fn the_cursor_is_shown_and_hidden_by_turns(cx: &mut TestAppContext) {
    let (_, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    assert!(drawn_after(0.5, &pane, cx), "shown to begin with");
    let caret = pane.read_with(cx, |pane, _| pane.ime_caret());
    assert!(caret.is_some());
    for shown in [false, true, false, true] {
        assert_eq!(drawn_after(1.0, &pane, cx), shown);
        assert_eq!(
            pane.read_with(cx, |pane, _| pane.ime_caret()),
            caret,
            "the IME's candidates stay where they are"
        );
    }
}

#[gpui::test]
fn a_steady_cursor_has_no_timer(cx: &mut TestAppContext) {
    let (_, pane, mut cx) = terminal(false, cx);
    let cx = &mut cx;
    assert!(!is_blinking(&pane, cx));
    assert!(drawn_after(1.5, &pane, cx));

    // Nor has one that a program stops, in the middle of a turn, or hides.
    for (on, off) in [("\x1b[5 q", "\x1b[6 q"), ("\x1b[5 q", "\x1b[?25l")] {
        let feed = |output: &str, cx: &mut VisualTestContext| {
            let output = Command::Feed(output.into());
            pane.update(cx, |pane, cx| pane.send(output, cx));
            cx.run_until_parked();
        };
        feed(on, cx);
        assert!(is_blinking(&pane, cx), "{on:?}");
        assert!(!drawn_after(1.0, &pane, cx));
        feed(off, cx);
        assert!(!is_blinking(&pane, cx), "{off:?}");
        assert!(drawn_after(1.0, &pane, cx), "{off:?}");
    }
}

#[gpui::test]
fn typing_or_moving_shows_the_cursor_for_a_whole_turn(cx: &mut TestAppContext) {
    let (_, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    // Typing that moves nothing, as at a password, and output that does.
    for command in [
        Command::TypeText("a".into()),
        Command::Feed(b" world".to_vec()),
    ] {
        assert!(!drawn_after(1.0, &pane, cx));
        assert!(!drawn_after(0.8, &pane, cx));
        pane.update(cx, |pane, cx| pane.send(command, cx));
        assert!(drawn_after(0.0, &pane, cx), "at once");
        assert!(drawn_after(0.8, &pane, cx), "its turn starts again");
        assert!(!drawn_after(0.2, &pane, cx));
        assert!(drawn_after(1.0, &pane, cx));
    }
}

/// Output that leaves the cursor where it is does not hold it lit: a program
/// drawing a clock elsewhere has a cursor that blinks all the same.
#[gpui::test]
fn drawing_again_does_not_start_the_turn_again(cx: &mut TestAppContext) {
    let (_, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    assert!(drawn_after(0.8, &pane, cx));
    let clock = Command::Feed(b"\x1b7\x1b[5;1H12:00\x1b8".to_vec());
    pane.update(cx, |pane, cx| pane.send(clock, cx));
    assert!(!drawn_after(0.2, &pane, cx));
}

#[gpui::test]
fn the_cursor_stays_shown_without_focus(cx: &mut TestAppContext) {
    let (harness, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    assert!(!drawn_after(1.0, &pane, cx));
    cx.update(|window, cx| window.blur(cx));
    assert!(drawn_after(0.0, &pane, cx), "at once");
    assert!(!is_blinking(&pane, cx));
    assert!(drawn_after(1.0, &pane, cx));

    let focus = harness.read_with(cx, |harness, _| harness.focus.clone());
    cx.update(|window, cx| focus.focus(window, cx));
    assert!(drawn_after(0.0, &pane, cx));
    assert!(!drawn_after(1.0, &pane, cx), "it blinks again");

    cx.deactivate_window();
    assert!(drawn_after(0.0, &pane, cx), "the window left");
    assert!(!is_blinking(&pane, cx));
}

/// A pane in a tab behind another is not drawn: its timer is not set again.
#[gpui::test]
fn a_pane_not_drawn_has_no_timer(cx: &mut TestAppContext) {
    let (harness, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    let show = |shown, cx: &mut VisualTestContext| {
        harness.update(cx, |harness, cx| {
            harness.shown = shown;
            cx.notify();
        });
        cx.run_until_parked();
    };
    show(false, cx);
    drawn_after(1.0, &pane, cx);
    assert!(!is_blinking(&pane, cx));
    show(true, cx);
    assert!(is_blinking(&pane, cx));
}

/// With turns of no length nothing blinks, though the child asks for it.
#[gpui::test]
fn no_cursor_blinks_with_no_time_to_blink_in(cx: &mut TestAppContext) {
    let (harness, pane, mut cx) = terminal(true, cx);
    let cx = &mut cx;
    harness.update(cx, |harness, cx| {
        harness.turn = Duration::ZERO;
        cx.notify();
    });
    let asked = Command::Feed(b"\x1b[5 q".to_vec());
    pane.update(cx, |pane, cx| pane.send(asked, cx));
    assert!(drawn_after(1.0, &pane, cx));
    assert!(!is_blinking(&pane, cx));
}
