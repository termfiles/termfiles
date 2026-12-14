//! Text being composed in an input method: kept by the pane and drawn at the
//! cursor, through real paints, and sent to the child only once committed.

#[path = "../core/tests/programs/mod.rs"]
mod programs;

use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Entity, EntityInputHandler as _, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window,
};
use termfiles_terminal::{
    CellMetrics, Command, Size, TerminalElement, TerminalPane, TerminalStyle, new_terminal,
};

struct Harness {
    pane: Entity<TerminalPane>,
    focus: FocusHandle,
}

impl Render for Harness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = TerminalStyle::default();
        let metrics = CellMetrics::measure_in(&style, cx);
        gpui::div().size_full().track_focus(&self.focus).child(
            TerminalElement::new(self.pane.read(cx).screen(), style, metrics)
                .with_input(self.pane.clone(), self.focus.clone()),
        )
    }
}

/// A focused terminal in the active window running `cat`, which has shown
/// `output`.
fn terminal(output: &str, cx: &mut TestAppContext) -> (Entity<TerminalPane>, VisualTestContext) {
    let pane = cx.update(|cx| {
        let args = ["-c".into(), "cat".into()];
        new_terminal(programs::SH, &args, None, &[], Size::default(), cx).expect("spawn")
    });
    pane.update(cx, |pane, cx| {
        pane.send(Command::Feed(output.as_bytes().to_vec()), cx);
    });
    let window = cx.add_window({
        let pane = pane.clone();
        |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Harness { pane, focus }
        }
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (pane, cx)
}

/// Have the input method say that `text` is composed now, and draw it.
fn compose(pane: &Entity<TerminalPane>, text: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
    });
    draw(cx);
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.run_until_parked();
}

fn composing(pane: &Entity<TerminalPane>, cx: &mut VisualTestContext) -> String {
    pane.read_with(cx, |pane, _| pane.composing().to_owned())
}

/// Where the input method is told to put its candidates.
fn caret(pane: &Entity<TerminalPane>, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    pane.read_with(cx, |pane, _| pane.ime_caret())
}

/// The screen's text once `needle` is in it, without its spaces.
fn wait_for(pane: &Entity<TerminalPane>, needle: &str, cx: &mut VisualTestContext) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = pane.update(cx, |pane, cx| {
            pane.read_now(cx);
            let screen = pane.screen();
            let screen = screen.lock().expect("screen lock");
            let cells = screen.cells.iter().map(|cell| cell.text_or_space());
            cells.collect::<String>().replace(' ', "")
        });
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "no {needle:?} on screen:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn the_child_gets_only_what_is_committed(cx: &mut TestAppContext) {
    let (pane, mut cx) = terminal("", cx);
    let cx = &mut cx;
    compose(&pane, "にほ", cx);
    compose(&pane, "にほんご", cx);
    assert_eq!(composing(&pane, cx), "にほんご");

    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.replace_text_in_range(None, "日本語", window, cx);
        });
    });
    assert_eq!(composing(&pane, cx), "");
    let text = wait_for(&pane, "日本語", cx);
    assert!(!text.contains('に'), "what was composed was sent: {text}");
}

/// Given up in the input method, it goes as Wayland says so: the marked range
/// is replaced by nothing.
#[gpui::test]
fn a_composition_given_up_is_gone(cx: &mut TestAppContext) {
    let (pane, mut cx) = terminal("", cx);
    let cx = &mut cx;
    compose(&pane, "にほ", cx);
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            let marked = pane.marked_text_range(window, cx);
            assert!(marked.is_some(), "else the platform leaves it there");
            pane.replace_text_in_range(marked, "", window, cx);
        });
    });
    assert_eq!(composing(&pane, cx), "");
}

/// The candidates go by the start of what is composed, which does not move as
/// it grows; once it wraps, by its last row, so that they cover none of it.
#[gpui::test]
fn the_candidates_stay_by_the_composed_text(cx: &mut TestAppContext) {
    let (pane, mut cx) = terminal("hello", cx);
    let cx = &mut cx;
    draw(cx);
    let cursor = caret(&pane, cx).expect("the cursor's cell");
    compose(&pane, "にほ", cx);
    assert_eq!(caret(&pane, cx), Some(cursor));

    let cols = pane.read_with(cx, |pane, _| pane.screen().lock().unwrap().cols);
    let wrapped = "あ".repeat(usize::from(cols) / 2);
    compose(&pane, &wrapped, cx);
    let below = caret(&pane, cx).expect("a cell");
    assert_eq!(below.origin.y, cursor.bottom());
    assert!(below.origin.x < cursor.origin.x);
}

/// A program that draws its own cursor hides the terminal's.
#[gpui::test]
fn it_is_placed_by_a_hidden_cursor_too(cx: &mut TestAppContext) {
    let (pane, mut cx) = terminal("hello\x1b[?25l", cx);
    let cx = &mut cx;
    compose(&pane, "にほ", cx);
    assert!(caret(&pane, cx).is_some());
}

#[gpui::test]
fn a_pane_that_loses_focus_drops_it(cx: &mut TestAppContext) {
    let (pane, mut cx) = terminal("", cx);
    let cx = &mut cx;
    compose(&pane, "にほ", cx);
    assert_eq!(composing(&pane, cx), "にほ");
    cx.update(|window, cx| window.blur(cx));
    draw(cx);
    assert_eq!(composing(&pane, cx), "");
}
