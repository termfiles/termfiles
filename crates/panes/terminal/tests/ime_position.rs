//! Where the IME's candidate window goes.
//!
//! The platform asks the input handler for the caret's rectangle and hands it to
//! the input method, which is what positions the candidate list. A terminal used
//! to answer with the whole pane, so the list sat in the corner no matter where
//! the user was typing.
//!
//! These tests drive the real element through a real paint (so the caret quad is
//! computed the way the app computes it) and then ask the real input handler,
//! rather than checking arithmetic on made-up numbers.

#[path = "../core/tests/programs/mod.rs"]
mod programs;

use std::time::{Duration, Instant};

use gpui::{
    Context, Entity, EntityInputHandler, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
};
use termfiles_terminal::{
    CellMetrics, KeyAction, Size, TerminalElement, TerminalPane, TerminalStyle, new_terminal,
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

/// The terminal inside a window, wired the way `Root` wires it.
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
                cx.stop_propagation();
            }))
            .child(element)
    }
}

/// Spawn the pane and render it once, so the caret quad is recorded.
fn painted(cx: &mut TestAppContext) -> (Entity<TerminalPane>, VisualTestContext) {
    // A child that writes something and stays alive: the emulator reports a
    // cursor only once it has parsed output, and `cat` with no input is silent.
    let pane = cx.update(|cx| {
        new_terminal(
            programs::SH,
            &["-c".into(), r"printf '\033[6 qhello'; sleep 30".into()],
            None,
            &[],
            size(),
            cx,
        )
        .expect("spawn")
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
    let mut window = VisualTestContext::from_window(window.into(), cx);
    window.run_until_parked();
    // A fresh screen has no cursor at all: the emulator only reports one once it
    // has parsed the child's output. Pump until it has both appeared and moved
    // off the origin, then draw — painting is what records the caret.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let taken = pane.read_with(cx, |pane, _| {
            let screen = pane.screen();
            let screen = screen.lock().unwrap();
            screen.cursor.map(|c| (c.col, c.row))
        });
        if taken == Some((5, 0)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the child printed five columns but the cursor is at {taken:?}"
        );
        pane.update(cx, |pane, cx| pane.read_now(cx));
        std::thread::sleep(Duration::from_millis(10));
    }
    window.update(|window, cx| {
        let _ = window.draw(cx);
    });
    (pane, window)
}

/// The candidate window is anchored to the caret, not to the pane's corner.
#[gpui::test]
fn the_caret_rectangle_follows_the_cursor(cx: &mut TestAppContext) {
    let (pane, mut window) = painted(cx);

    let (bounds, element_bounds) = window.update(|window, cx| {
        let bounds = pane.update(cx, |pane, cx| {
            pane.bounds_for_range(0..0, window.bounds(), window, cx)
        });
        (bounds, window.bounds())
    });

    let bounds = bounds.expect("the caret has been drawn, so it has a rectangle");
    let metrics = window.update(|_, cx| CellMetrics::measure_in(&style(), cx));
    // One cell, not the pane: the candidate list is at the cursor. The whole
    // cell, though the child asked for a cursor that is only a line.
    assert_eq!(bounds.size.width, metrics.advance);
    assert_eq!(bounds.size.height, metrics.line_height);
    assert!(
        bounds.size.width < element_bounds.size.width,
        "the rectangle covers the pane, which puts the candidate list in the corner"
    );

    // And it tracks the cursor rather than sitting at the origin.
    let cursor = pane.read_with(&window, |pane, _| {
        let screen = pane.screen();
        let screen = screen.lock().unwrap();
        screen.cursor.map(|c| c.col).unwrap_or(0)
    });
    assert!(
        cursor > 0,
        "the child printed five columns, so the cursor moved"
    );
    assert!(
        bounds.origin.x > element_bounds.origin.x,
        "the rectangle ignores the cursor column: cursor={cursor}, caret={bounds:?}, element={element_bounds:?}"
    );
}

/// Wayland only asks for a caret rectangle while there is marked text, so a
/// terminal with no document has to report *some* range or it never gets one.
#[gpui::test]
fn the_caret_range_is_reported_so_wayland_asks_for_a_position(cx: &mut TestAppContext) {
    let (pane, mut window) = painted(cx);

    let range =
        window.update(|window, cx| pane.update(cx, |pane, cx| pane.marked_text_range(window, cx)));

    assert!(
        range.is_some(),
        "no marked range means Wayland never asks for a caret rectangle"
    );
}

/// With no caret drawn (a pane that has never painted), there is nothing to
/// anchor to and the rectangle is absent rather than wrong.
#[gpui::test]
fn no_caret_means_no_rectangle(cx: &mut TestAppContext) {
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
    let window = cx.add_empty_window();
    let bounds = window.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.bounds_for_range(0..0, window.bounds(), window, cx)
        })
    });
    assert!(
        bounds.is_none(),
        "a caret that was never drawn has no rectangle"
    );
}
