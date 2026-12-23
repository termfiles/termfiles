//! Searching a terminal: the bar what to search for is typed in, the keys that
//! go from match to match, and what of the typing goes to the program instead.

use super::*;
use gpui::{Modifiers, MouseButton};
use termfiles_terminal_protocol::Matches;
use termfiles_ui::actions::terminal::{NextMatch, Paste, Search};

const TEXT: &[u8] = b"an Error here\r\nfine\r\nerror two\r\nerr\r\n";

fn focused<'a>(
    cx: &'a mut TestAppContext,
    text: &'static [u8],
) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
    let (panel, cx) = terminal_showing(cx, text);
    cx.update(|window, cx| {
        window.activate_window();
        panel.read(cx).focus.clone().focus(window, cx);
    });
    cx.run_until_parked();
    (panel, cx)
}

/// Which match is gone to, and how many there are.
fn counted(
    panel: &Entity<TerminalPanel>,
    cx: &mut VisualTestContext,
) -> Option<(Option<usize>, usize)> {
    let matches = cx.update(|_, cx| panel.read(cx).pane.read(cx).matches());
    matches.map(|Matches { current, count }| (current, count))
}

fn has_focus(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
}

#[gpui::test]
fn what_is_typed_is_searched_for_and_gone_through(cx: &mut TestAppContext) {
    let (panel, cx) = focused(cx, TEXT);
    cx.simulate_keystrokes("ctrl-shift-r");
    assert_eq!(counted(&panel, cx), Some((None, 0)));
    cx.simulate_input("err");
    assert_eq!(counted(&panel, cx), Some((Some(3), 3)));
    cx.simulate_input("or");
    assert_eq!(counted(&panel, cx), Some((Some(2), 2)));
    cx.simulate_keystrokes("enter");
    assert_eq!(counted(&panel, cx), Some((Some(1), 2)));
    cx.simulate_keystrokes("up");
    assert_eq!(counted(&panel, cx), Some((Some(2), 2)));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(counted(&panel, cx), Some((Some(1), 2)));
    cx.simulate_keystrokes("down");
    assert_eq!(counted(&panel, cx), Some((Some(2), 2)));

    // The bar is closed, and what is typed after goes to the program, alone.
    cx.simulate_keystrokes("escape");
    assert_eq!(counted(&panel, cx), None);
    assert!(has_focus(&panel, cx));
    cx.simulate_keystrokes("x y z enter");
    let screen = wait_for_screen(&panel, "xyz", cx).expect("what was typed");
    assert_eq!(screen.matches("or").count(), 2, "{screen}");
    assert!(!screen.contains("^["), "{screen}");
}

/// With the terminal focused again the bar stays, and its keys are the
/// program's; the actions still go from match to match.
#[gpui::test]
fn the_terminal_is_typed_in_with_the_bar_open(cx: &mut TestAppContext) {
    let (panel, cx) = focused(cx, TEXT);
    cx.simulate_keystrokes("ctrl-shift-r");
    cx.simulate_input("error");
    let below = cell_point(&panel, 2.0, cx) + gpui::point(px(0.0), px(150.0));
    cx.simulate_mouse_down(below, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
    assert!(has_focus(&panel, cx));
    cx.simulate_keystrokes("e r r o r enter");
    wait_for_screen(&panel, "error\n", cx).ok();
    cx.run_until_parked();
    let (current, count) = counted(&panel, cx).expect("still searching");
    assert_eq!(current, Some(2), "stays on the one gone to");
    assert!(count > 2, "what the program printed is found too");
    cx.dispatch_action(NextMatch);
    assert_eq!(counted(&panel, cx).unwrap().0, Some(3));

    cx.dispatch_action(Search);
    assert!(!has_focus(&panel, cx), "back in the bar, as it was");
    assert_eq!(counted(&panel, cx).unwrap().1, count);
}

/// The terminal's own key for pasting pastes into the bar while it is typed in.
#[gpui::test]
fn a_paste_goes_where_the_typing_does(cx: &mut TestAppContext) {
    let (panel, cx) = focused(cx, TEXT);
    cx.dispatch_action(Search);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("two\nmore".into()));
    cx.dispatch_action(Paste);
    assert_eq!(counted(&panel, cx), Some((Some(1), 1)));
}

/// The bar takes the pointer: a press on it is not one on the text under it.
#[gpui::test]
fn a_press_on_the_bar_selects_nothing(cx: &mut TestAppContext) {
    let (panel, cx) = focused(cx, TEXT);
    cx.dispatch_action(Search);
    cx.run_until_parked();
    let area = cx
        .update(|_, cx| panel.read(cx).area.get())
        .expect("laid out");
    let on_bar = area.top_right() + gpui::point(px(-150.0), px(16.0));
    for _ in 0..2 {
        cx.simulate_mouse_down(on_bar, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(on_bar, MouseButton::Left, Modifiers::default());
    }
    assert!(!has_focus(&panel, cx));
    assert_eq!(selected_text(&panel, cx), None);
}
