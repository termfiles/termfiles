//! A terminal pane: its grid and cells, selecting and copying its text, and
//! handing the mouse to a child that asked for it.

use std::time::Duration;

use super::*;

/// A tab shows the program's own name, not the path it was found at.
#[test]
fn a_shell_is_labelled_by_its_program_name() {
    assert_eq!(shell_label("/bin/bash"), "bash");
    assert_eq!(shell_label("/run/current-system/sw/bin/fish"), "fish");
    // A bare name has no directory to strip, and no name to fall back to.
    assert_eq!(shell_label("bash"), "bash");
    assert_eq!(shell_label("/"), "/");
}

/// A cell grid derived from an area is the floor of the area over the cell
/// size, and never zero: the child is asked for at least one cell even in a
/// pane narrower than one.
#[test]
fn the_grid_is_the_area_over_the_cell() {
    let metrics = CellMetrics {
        advance: px(8.0),
        line_height: px(16.0),
    };
    let grid = grid_for(
        &metrics,
        gpui::Bounds {
            origin: gpui::Point::default(),
            size: size(px(800.0), px(400.0)),
        },
    );
    assert_eq!((grid.cols, grid.rows), (100, 25));
}

/// A partial cell is not a cell: the emulator would draw past the pane if the
/// remainder were kept.
#[test]
fn a_partial_cell_is_dropped() {
    let metrics = CellMetrics {
        advance: px(8.0),
        line_height: px(16.0),
    };
    let grid = grid_for(
        &metrics,
        gpui::Bounds {
            origin: gpui::Point::default(),
            size: size(px(805.0), px(407.0)),
        },
    );
    assert_eq!((grid.cols, grid.rows), (100, 25));
}

/// The pixel cell the PTY is told is whole pixels, so the child's own idea
/// of the pane matches the one it is painted into.
#[test]
fn the_cell_size_is_whole_pixels() {
    let metrics = CellMetrics {
        advance: px(8.4),
        line_height: px(15.6),
    };
    let grid = grid_for(&metrics, gpui::Bounds::default());
    assert_eq!((grid.cell_width, grid.cell_height), (8, 16));
}

/// The whole gesture through the real pointer: a drag across a word, then
/// Ctrl+Shift+C's action, puts exactly that word on the clipboard.
///
/// This is what covers the seam the emulator's own tests cannot: turning a
/// window position into the right cell, the handlers being on the panel,
/// and the copy action reaching the focused terminal.
#[gpui::test]
fn dragging_over_a_terminal_and_copying_puts_the_text_on_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let from = cell_point(&panel, 6.1, cx);
    let to = cell_point(&panel, 10.9, cx);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("world".to_string()),
    );
}

/// A drag that leaves the pane goes on selecting from its edge: dragged
/// past the window's right side, the selection reaches the end of the row.
#[gpui::test]
fn a_drag_past_the_pane_selects_to_its_edge(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let from = cell_point(&panel, 6.1, cx);
    let past = gpui::Point::new(from.x + px(10_000.0), from.y);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(past, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));

    cx.simulate_mouse_up(past, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));
}

/// Held above the pane, a selection scrolls back into the history and
/// takes in the lines it brings into view.
#[gpui::test]
fn a_selection_held_above_the_pane_scrolls_back(cx: &mut TestAppContext) {
    let text: &'static [u8] = Box::leak(
        (1..=200)
            .map(|n| format!("line {n}\r\n"))
            .collect::<String>()
            .into_bytes()
            .into_boxed_slice(),
    );
    let (panel, cx) = terminal_showing(cx, text);
    let top = visible_rows(&panel, cx)[0].trim().to_string();
    let first: u32 = top["line ".len()..].parse().expect("a line number");

    let from = cell_point(&panel, 3.0, cx);
    let above = gpui::Point::new(
        from.x,
        from.y - cx.update(|_w, cx| panel.read(cx).metrics.line_height) * 3.0,
    );
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(above, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_mouse_up(above, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    let selected = selected_text(&panel, cx).expect("a selection");
    let earlier = format!("line {}\n", first - 10);
    assert!(
        selected.contains(&earlier),
        "the view scrolled back past {earlier:?}; selected {selected:?}"
    );
    let before_top = format!("line {}\n", first - 1);
    assert!(
        selected.ends_with(&format!("{before_top}lin")),
        "it runs down to where the press was, three cells into {top:?}; selected {selected:?}"
    );

    // Released, the scrolling stops.
    let now = visible_rows(&panel, cx)[0].clone();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(visible_rows(&panel, cx)[0], now);
}

/// The rows on screen, as text.
fn visible_rows(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_window, cx| {
        let screen = panel.read(cx).pane.read(cx).screen();
        let screen = screen.lock().expect("screen lock");
        (0..screen.rows)
            .map(|row| {
                screen
                    .row(row)
                    .iter()
                    .map(|cell| cell.text_or_space())
                    .collect::<String>()
            })
            .collect()
    })
}

/// With nothing selected, a copy leaves the clipboard as it was rather than
/// emptying it.
#[gpui::test]
fn copying_with_nothing_selected_keeps_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    cx.update(|_window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".into()));
    });

    // A plain click: focuses the terminal, selects nothing.
    let at = cell_point(&panel, 2.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("kept".to_string()),
    );
}

// ---- reporting the mouse to a child that asked for it ----

/// Normal mouse tracking with SGR reports, the way vim or htop asks.
const TRACK_MOUSE: &[u8] = b"\x1b[?1000h\x1b[?1006h";

/// With the child tracking the mouse, a click goes to it as a press and a
/// release, and selects nothing.
#[gpui::test]
fn a_click_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    // Column 3, row 1, as 1-based cells; `M` is the press, `m` the release.
    let screen = wait_for_screen(&panel, "^[[<0;3;1M^[[<0;3;1m", cx)
        .unwrap_or_else(|screen| panic!("the click never reached the child:\n{screen}"));
    assert!(!screen.is_empty());
    assert_eq!(
        selected_text(&panel, cx),
        None,
        "a reported click selects nothing"
    );
}

/// The wheel goes to a tracking child as button 4/5 presses, instead of
/// scrolling the scrollback.
#[gpui::test]
fn the_wheel_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 0.5, cx);

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0.0, 1.0)),
        ..Default::default()
    });
    cx.run_until_parked();

    wait_for_screen(&panel, "^[[<64;1;1M", cx)
        .unwrap_or_else(|screen| panic!("the wheel never reached the child:\n{screen}"));
}

/// Shift keeps the mouse for the terminal: a Shift-drag selects text even
/// while the child tracks the mouse, and nothing is reported.
#[gpui::test]
fn shift_selects_in_spite_of_a_tracking_child(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"\x1b[?1000h\x1b[?1006hhello world");
    let from = cell_point(&panel, 6.1, cx);
    let to = cell_point(&panel, 10.9, cx);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::shift());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::shift());
    cx.run_until_parked();

    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));
    assert!(
        wait_for_screen(&panel, "^[[<", cx).is_err(),
        "a Shift gesture is not reported to the child"
    );
}

// ---- the terminal's context menu ----

fn terminal_has_focus(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
}

/// A right click opens the menu, and its items act on this terminal.
///
/// The menu's items have no selector to click, so it is driven the way a
/// keyboard user would: it takes the focus when it opens, Up wraps to its
/// last item that is on (Attach To…), and seven more Ups reach Select All,
/// passing over what is off for a terminal no workspace made (Show
/// Attachments, Split, Unlink). Enter runs it, which can only select the terminal's
/// text if the menu dispatched to the terminal it was opened on.
#[gpui::test]
fn a_right_click_opens_a_menu_that_acts_on_the_terminal(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert!(
        !terminal_has_focus(&panel, cx),
        "the menu opened and took focus"
    );

    cx.simulate_keystrokes("up up up up up up up up enter");
    cx.run_until_parked();

    assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello world"));
    assert!(
        terminal_has_focus(&panel, cx),
        "focus goes back to the terminal once the menu is done"
    );
}

/// While the child tracks the mouse the right button is its, so a right
/// click is reported and no menu opens.
#[gpui::test]
fn a_right_click_goes_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();

    // Button 2 is the right one.
    wait_for_screen(&panel, "^[[<2;3;1M^[[<2;3;1m", cx)
        .unwrap_or_else(|screen| panic!("the right click never reached the child:\n{screen}"));
    assert!(terminal_has_focus(&panel, cx), "and no menu took the focus");
}

/// Select All's binding selects the whole terminal, and the selection is
/// what a copy then takes.
#[gpui::test]
fn select_all_then_copy_copies_everything(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"first\r\nsecond");
    // Focus the terminal, as a click on it does.
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("first\nsecond".to_string()),
    );
}

/// A terminal showing numbered lines, with `[terminal] scroll` set to
/// `scroll`, swiped up by `quarters` touchpad events of a quarter row each.
fn swiped(
    cx: &mut TestAppContext,
    scroll: termfiles_ui::settings::Scrolling,
    quarters: usize,
) -> Swiped {
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    let (panel, cx) = terminal_showing(cx, lines.leak().as_bytes());
    cx.update(|_, cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.terminal.scroll = scroll;
        termfiles_ui::settings::install(cx, settings);
    });
    let at = cell_point(&panel, 0.5, cx);
    let number = |row: &[termfiles_terminal_protocol::Cell]| -> Option<usize> {
        let text: String = row.iter().map(|cell| cell.text_or_space()).collect();
        text.trim_end().strip_prefix("line ")?.parse().ok()
    };
    let read = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let screen = panel.read(cx).pane.read(cx).screen();
            let screen = screen.lock().expect("screen lock");
            (number(screen.row(0)), !screen.below.is_empty())
        })
    };
    let quarter = cx.update(|_, cx| panel.read(cx).metrics.line_height) / 4.0;
    let (before, _) = read(cx);
    for _ in 0..quarters {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), quarter)),
            ..Default::default()
        });
    }
    cx.run_until_parked();
    let (top, below) = read(cx);
    Swiped {
        before: before.expect("a numbered top row"),
        top: top.expect("a numbered top row"),
        below_read: below,
    }
}

/// The line number at the top before and after the swipe, and whether the
/// row below the view was read for drawing.
struct Swiped {
    before: usize,
    top: usize,
    below_read: bool,
}

/// Scrolling one row at a time, small touchpad deltas add up to one row per
/// line height swiped instead of each rounding to nothing. Less than a row
/// scrolls nothing.
#[gpui::test]
fn rows_a_slow_swipe_scrolls_one_row_per_line_height(cx: &mut TestAppContext) {
    use termfiles_ui::settings::Scrolling;
    let swiped = swiped(cx, Scrolling::Rows, 3);
    assert_eq!(swiped.top, swiped.before, "three quarters of a row");
}

#[gpui::test]
fn rows_eight_quarter_rows_scroll_two_rows(cx: &mut TestAppContext) {
    use termfiles_ui::settings::Scrolling;
    let swiped = swiped(cx, Scrolling::Rows, 8);
    assert_eq!(swiped.top, swiped.before - 2);
}

/// Smooth scrolling: a quarter row already brings the row above into view.
/// The emulator scrolls back a row, drawn three quarters of a row higher,
/// and the row below the view is read to fill the bottom.
#[gpui::test]
fn smooth_a_quarter_row_brings_the_row_above_into_view(cx: &mut TestAppContext) {
    use termfiles_ui::settings::Scrolling;
    let swiped = swiped(cx, Scrolling::Smooth, 1);
    assert_eq!(swiped.top, swiped.before - 1);
    assert!(swiped.below_read, "the row below is there to draw");
}

/// Ctrl+Shift+Up and Down go from prompt to prompt, by the marks a shell
/// puts where each starts (OSC 133).
#[gpui::test]
fn ctrl_shift_up_and_down_go_from_prompt_to_prompt(cx: &mut TestAppContext) {
    let mut text = String::new();
    for n in 0..3 {
        text += &format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd {n}\r\n\x1b]133;C\x07");
        text += &(0..100)
            .map(|line| format!("out {line}\r\n"))
            .collect::<String>();
    }
    text += "\x1b]133;A\x07$ ";
    let (panel, cx) = terminal_showing(cx, text.leak().as_bytes());
    // Every output whole, for each prompt to be more than a screenful away.
    panel.update(cx, |panel, cx| {
        panel.pane.update(cx, |pane, cx| {
            let blocks = termfiles_terminal_protocol::Blocks {
                output_rows: 0,
                trims_prompts: true,
            };
            pane.send(
                termfiles_terminal_protocol::Command::SetBlocks(Some(blocks)),
                cx,
            );
        });
    });
    // On the first row is the command kept at the top.
    let at = row_point(&panel, 2, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let top = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let screen = panel.read(cx).pane.read(cx).screen();
            let screen = screen.lock().expect("screen lock");
            let row: String = screen
                .row(0)
                .iter()
                .map(|cell| cell.text_or_space())
                .collect();
            (row.trim_end().to_owned(), screen.scroll_below)
        })
    };

    cx.simulate_keystrokes("ctrl-shift-up");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    let (row, below) = top(cx);
    assert!(below > 0 && row != "$ cmd 2", "on its way: {row}");
    // A second press while the first glides goes on from where it was going.
    cx.simulate_keystrokes("ctrl-shift-up");
    settle(cx);
    assert_eq!(top(cx).0, "$ cmd 1");
    cx.simulate_keystrokes("ctrl-shift-down");
    settle(cx);
    assert_eq!(top(cx).0, "$ cmd 2");
    cx.simulate_keystrokes("ctrl-shift-down");
    settle(cx);
    assert_eq!(top(cx).1, 0, "past the last prompt, back at the bottom");
}

/// Let a glide play out.
fn settle(cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
}

/// With smooth scrolling a mouse wheel notch glides its three rows over a
/// few frames, and leaves the view on a whole row.
#[gpui::test]
fn a_wheel_notch_glides_three_rows(cx: &mut TestAppContext) {
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    let (panel, cx) = terminal_showing(cx, lines.leak().as_bytes());
    let at = cell_point(&panel, 0.5, cx);
    let top = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let screen = panel.read(cx).pane.read(cx).screen();
            let screen = screen.lock().expect("screen lock");
            screen.scroll_above
        })
    };
    let before = top(cx);
    let notch = |cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, 1.0)),
            ..Default::default()
        });
    };
    notch(cx);
    cx.run_until_parked();
    assert_eq!(top(cx), before, "not moved before its first frame");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    let partway = top(cx);
    assert!(partway < before && partway > before - 3, "{partway}");
    settle(cx);
    assert_eq!(top(cx), before - 3);
    assert_eq!(
        cx.update(|_, cx| panel.read(cx).wheel_offset()),
        px(0.0),
        "on a whole row"
    );
    // A second notch partway through adds to the first.
    notch(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    notch(cx);
    settle(cx);
    assert_eq!(top(cx), before - 9);
}

/// Copy Last Output copies what the last command printed, set apart from
/// its prompt by the shell's marks (OSC 133).
#[gpui::test]
fn copy_last_output_copies_what_the_last_command_printed(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(
        cx,
        b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a\r\nb\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ",
    );
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(termfiles_ui::actions::terminal::CopyLastOutput);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("a\nb".to_string()),
    );
}

/// Fold Last Output folds the last command's output into one line, and a
/// click on that line unfolds it.
#[gpui::test]
fn a_folded_output_unfolds_at_a_click_on_its_line(cx: &mut TestAppContext) {
    let mut text = String::from("\x1b]133;A\x07$ \x1b]133;B\x07seq\r\n\x1b]133;C\x07");
    text += &(0..100).map(|n| format!("{n}\r\n")).collect::<String>();
    text += "\x1b]133;D;0\x07\x1b]133;A\x07$ ";
    let (panel, cx) = terminal_showing(cx, text.leak().as_bytes());
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let folded = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let screen = panel.read(cx).pane.read(cx).screen();
            let screen = screen.lock().expect("screen lock");
            screen.folded.clone()
        })
    };

    let moving = |cx: &mut VisualTestContext| cx.update(|_, cx| panel.read(cx).is_moving(cx));
    cx.dispatch_action(termfiles_ui::actions::terminal::FoldLastOutput);
    cx.run_until_parked();
    // The empty line before the block, the prompt, then the folded line.
    assert_eq!(folded(cx), [2]);
    assert!(moving(cx), "the rows move to where the fold put them");
    settle(cx);
    assert!(!moving(cx), "and are there in a moment");

    let line = cx.update(|_, cx| {
        let panel = panel.read(cx);
        at + gpui::point(gpui::px(0.0), panel.metrics.line_height * 2.0)
    });
    cx.simulate_mouse_down(line, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(line, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(folded(cx).is_empty());
    assert!(moving(cx), "unfolding moves them too");

    // Nothing left to unfold: the view stays, and nothing moves.
    settle(cx);
    cx.dispatch_action(termfiles_ui::actions::terminal::UnfoldAll);
    cx.run_until_parked();
    assert!(!moving(cx));
}

/// Copy Output, from the menu over a command's output, copies that output
/// whole, whichever row of it the menu opened on.
#[gpui::test]
fn copy_output_copies_the_output_it_was_asked_on(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(
        cx,
        b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a\r\nb\r\n\x1b]133;D;0\x07\
          \x1b]133;A\x07$ \x1b]133;B\x07pwd\r\n\x1b]133;C\x07/home\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ",
    );
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(termfiles_ui::actions::terminal::CopyOutput(2));
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("a\nb".to_string()),
    );
}

/// Five commands printing a hundred lines each, and a prompt.
fn tall_outputs(cx: &mut TestAppContext) -> (Entity<TerminalPanel>, &mut VisualTestContext) {
    let mut text = String::new();
    for n in 0..5 {
        text += &format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd {n}\r\n\x1b]133;C\x07");
        text += &(0..100)
            .map(|line| format!("out {line}\r\n"))
            .collect::<String>();
        text += "\x1b]133;D;0\x07";
    }
    text += "\x1b]133;A\x07$ ";
    terminal_showing(cx, text.leak().as_bytes())
}

fn screen_of(
    panel: &Entity<TerminalPanel>,
    cx: &mut VisualTestContext,
) -> termfiles_terminal_protocol::Screen {
    cx.update(|_, cx| {
        let screen = panel.read(cx).pane.read(cx).screen();
        let screen = screen.lock().expect("screen lock");
        screen.clone()
    })
}

/// The middle of the first cell of a row of the view.
fn row_point(
    panel: &Entity<TerminalPanel>,
    row: i32,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    let first = cell_point(panel, 0.5, cx);
    let line = cx.update(|_, cx| panel.read(cx).metrics.line_height);
    first + gpui::point(px(0.0), line * row as f32)
}

/// The wheel over a tall output scrolls it, and the view stays. Once it is
/// at its top, the gesture goes no further, and the next scrolls the view.
#[gpui::test]
fn the_wheel_scrolls_a_tall_output_then_the_view(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let before = screen_of(&panel, cx);
    let window = before.windows.last().expect("a tall output").clone();
    assert_eq!((window.above, window.below), (80, 0), "its last rows");
    let at = row_point(&panel, window.top + 2, cx);
    let turn = |notches: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, notches)),
            ..Default::default()
        });
    };

    turn(1.0, cx);
    settle(cx);
    let screen = screen_of(&panel, cx);
    let window = screen.windows.last().expect("the output").clone();
    assert_eq!((window.above, window.below), (77, 3));
    assert_eq!(screen.scroll_above, before.scroll_above, "the view stays");

    turn(100.0, cx);
    turn(1.0, cx);
    settle(cx);
    let screen = screen_of(&panel, cx);
    assert_eq!(screen.windows.last().map(|window| window.above), Some(0));
    assert_eq!(screen.scroll_above, before.scroll_above);

    turn(1.0, cx);
    settle(cx);
    let screen = screen_of(&panel, cx);
    assert_eq!(screen.scroll_above, before.scroll_above - 3);
}

/// A selection dragged out of a tall output scrolls that and not the view,
/// taking in the rows that come, and goes on beyond it once it is at its end.
#[gpui::test]
fn a_selection_held_past_a_tall_output_scrolls_it(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let before = screen_of(&panel, cx);
    let window = before.windows.last().expect("a tall output").clone();
    assert_eq!((window.above, window.below), (80, 0), "its last rows");
    let hold = |time: u64, cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(time));
        cx.run_until_parked();
    };
    let last_window = |cx: &mut VisualTestContext| {
        let screen = screen_of(&panel, cx);
        assert_eq!(screen.scroll_above, before.scroll_above, "the view stays");
        screen.windows.last().expect("the output").clone()
    };

    let from = row_point(&panel, window.top + 2, cx);
    let above = row_point(&panel, window.top - 1, cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(above, Some(MouseButton::Left), Modifiers::none());
    hold(500, cx);
    let scrolled = last_window(cx);
    assert!((1..80).contains(&scrolled.above), "{scrolled:?}");
    let selected = selected_text(&panel, cx).expect("a selection");
    let top = format!("out {}\n", scrolled.above);
    assert!(
        selected.starts_with(&top),
        "from the row at its top, {top:?}; selected {selected:?}"
    );
    assert!(selected.ends_with("\nout 81"), "to the press: {selected:?}");

    // At its start, the selection goes on to the command above.
    hold(10_000, cx);
    assert_eq!(last_window(cx).above, 0);
    let selected = selected_text(&panel, cx).expect("a selection");
    assert!(selected.contains("cmd 4\nout 0\n"), "selected {selected:?}");

    // Back over the output, it scrolls no more; below it, the other way.
    let within = row_point(&panel, window.top + 5, cx);
    cx.simulate_mouse_move(within, Some(MouseButton::Left), Modifiers::none());
    hold(500, cx);
    assert_eq!(last_window(cx).above, 0);
    let below = row_point(&panel, window.top + i32::from(window.rows), cx);
    cx.simulate_mouse_move(below, Some(MouseButton::Left), Modifiers::none());
    hold(500, cx);
    let scrolled = last_window(cx);
    assert!(scrolled.above > 0 && scrolled.below > 0, "{scrolled:?}");

    // Released, the scrolling stops.
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::none());
    hold(500, cx);
    assert_eq!(last_window(cx).above, scrolled.above);
}

/// The wheel beside the frames scrolls the view, though a tall output is at
/// that height, and even right after the output itself was scrolled.
#[gpui::test]
fn the_wheel_beside_a_tall_output_scrolls_the_view(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let before = screen_of(&panel, cx);
    let row = before.windows.last().expect("a tall output").top + 2;
    let over = row_point(&panel, row, cx);
    let lane = cx.update(|window, cx| {
        let area = panel.read(cx).area.get().expect("laid out");
        let edge = window.viewport_size().width;
        gpui::point((area.right() + edge) / 2.0, over.y)
    });
    let turn = |position, cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, 1.0)),
            ..Default::default()
        });
    };
    turn(over, cx);
    turn(lane, cx);
    settle(cx);
    let screen = screen_of(&panel, cx);
    assert_eq!(screen.scroll_above, before.scroll_above - 3);

    cx.simulate_mouse_move(lane, None, Modifiers::none());
    let hovered = cx.update(|_, cx| panel.read(cx).hovered_block(cx));
    assert_eq!(hovered, None, "in no block there");

    // The bar there is painted, and not cut off with the frames.
    cx.run_until_parked();
    let painted = cx.update(|window, cx| {
        let area = panel.read(cx).area.get().expect("laid out");
        let scale = window.scale_factor();
        let lane = area.right() + termfiles_terminal_ui::blocks::INSET;
        window.painted_quads().iter().any(|quad| {
            let seen = quad.bounds.intersect(&quad.content_mask.bounds);
            quad.bounds.left() > lane.scale(scale) && seen == quad.bounds
        })
    });
    assert!(painted, "a bar in the lane");
}

/// The time beside a command is drawn again for as long as it runs, and its
/// block has an edge in the color for that once it has for a moment.
#[gpui::test]
fn a_running_command_is_timed(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let feed = |text: &str, cx: &mut VisualTestContext| {
        let bytes = text.as_bytes().to_vec();
        cx.update(|_, cx| {
            let pane = panel.read(cx).pane.clone();
            pane.update(cx, |pane, cx| {
                pane.send(termfiles_terminal_protocol::Command::Feed(bytes), cx)
            });
        });
        cx.run_until_parked();
    };
    let is_timing = |cx: &mut VisualTestContext| cx.update(|_, cx| panel.read(cx).is_timing());
    feed("\x1b]133;B\x07make", cx);
    assert!(!is_timing(cx), "at the prompt");
    feed("\r\n\x1b]133;C\x07", cx);
    assert!(is_timing(cx));
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        assert!(is_timing(cx), "drawn again, and to be once more");
    }
    // How long it has run goes by the real clock.
    std::thread::sleep(Duration::from_millis(350));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let shown_running = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let theme = &termfiles_ui::settings::get(cx).theme;
            let running: gpui::Hsla = gpui::rgba(theme.terminal_command_running).into();
            { window.painted_quads().into_iter() }
                .filter(|quad| quad.border_color == running)
                .count()
        })
    };
    assert_eq!(shown_running(cx), 1);
    feed("\x1b]133;D;0\x07", cx);
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(!is_timing(cx));
    assert_eq!(shown_running(cx), 0, "it has ended");
}

/// The block under the pointer has buttons for what can be done with it,
/// which a press on selects nothing.
#[gpui::test]
fn a_block_has_buttons(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let button = |label: &str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds(format!("block {label}").leak())
            .map(|bounds| bounds.center())
    };
    let hover = |cx: &mut VisualTestContext| {
        let frames = screen_of(&panel, cx).frames;
        let at = row_point(&panel, frames[frames.len() - 2].bottom - 1, cx);
        cx.simulate_mouse_move(at, None, Modifiers::none());
    };
    let click = |label: &str, cx: &mut VisualTestContext| {
        let at = button(label, cx).unwrap_or_else(|| panic!("no {label}"));
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_click(at, Modifiers::none());
        settle(cx);
    };
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    assert_eq!(button("Copy Command", cx), None, "the pointer is in none");

    hover(cx);
    click("Copy Command", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("cmd 4"));
    click("Copy Output", cx);
    let output = clipboard(cx).expect("the output");
    assert!(output.starts_with("out 0\n") && output.ends_with("out 99"));

    let shown = |cx: &mut VisualTestContext| {
        let frames = screen_of(&panel, cx).frames;
        let frame = frames[frames.len() - 2];
        frame.output.map(|output| output.shown)
    };
    click("Show Whole Output", cx);
    assert_eq!(shown(cx), Some(100));
    hover(cx);
    click("Limit Output Height", cx);
    assert_eq!(shown(cx), Some(20));
    hover(cx);
    click("Fold Output", cx);
    assert_eq!(shown(cx), None);
    hover(cx);
    assert_eq!(button("Show Whole Output", cx), None);
    click("Unfold Output", cx);
    assert_eq!(shown(cx), Some(20));
    let selected = cx.update(|_, cx| panel.read(cx).pane.read(cx).has_selection());
    assert!(!selected);

    // The prompt, with nothing run at it, has none.
    let frames = screen_of(&panel, cx).frames;
    let at = row_point(&panel, frames[frames.len() - 1].top, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    assert_eq!(button("Copy Command", cx), None);
    assert_eq!(button("Copy Output", cx), None);
}

/// Dragged by its bottom edge, a block shows as many more or fewer rows of its
/// output as the pointer moves by, the view staying at its top; let go of,
/// the view follows the output again.
#[gpui::test]
fn the_edge_of_a_block_is_dragged(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let before = screen_of(&panel, cx);
    let index = before.frames.len() - 2;
    let frame = before.frames[index];
    assert_eq!(frame.output.expect("an output").shown, 20);
    let shown = |cx: &mut VisualTestContext| {
        let frame = screen_of(&panel, cx).frames[index];
        (
            frame.top,
            frame.bottom,
            frame.output.expect("an output").shown,
        )
    };
    // A little into the empty row under the last, whose middle this is.
    let edge = |row: i32, cx: &mut VisualTestContext| {
        row_point(&panel, row, cx) - gpui::point(px(0.0), px(6.0))
    };
    let resizes = |cx: &mut VisualTestContext| cx.update(|_, cx| panel.read(cx).resizes_output(cx));
    let (none, left) = (Modifiers::none(), MouseButton::Left);

    let last_row = row_point(&panel, frame.bottom - 1, cx);
    cx.simulate_mouse_move(last_row, None, none);
    assert!(!resizes(cx), "text is selected there");
    let at = edge(frame.bottom, cx);
    cx.simulate_mouse_move(at, None, none);
    assert!(resizes(cx));

    cx.simulate_mouse_down(at, left, none);
    cx.run_until_parked();
    let to = edge(frame.bottom - 8, cx);
    cx.simulate_mouse_move(to, left, none);
    assert_eq!(shown(cx), (frame.top, frame.bottom - 8, 12));
    let top = row_point(&panel, 0, cx) - gpui::point(px(0.0), px(300.0));
    cx.simulate_mouse_move(top, left, none);
    assert_eq!(shown(cx).2, 1, "never none");
    let to = edge(frame.bottom + 1, cx);
    cx.simulate_mouse_move(to, left, none);
    assert_eq!(shown(cx), (frame.top, frame.bottom + 1, 21));
    let to = edge(frame.bottom - 5, cx);
    cx.simulate_mouse_move(to, left, none);
    cx.simulate_mouse_up(to, left, none);
    settle(cx);
    let after = screen_of(&panel, cx);
    assert_eq!(after.scroll_below, 0);
    let frame = after.frames[after.frames.len() - 2];
    assert_eq!(frame.output.expect("an output").shown, 15);
    let last = after.frames.last().expect("the prompt");
    assert_eq!(last.bottom, before.frames.last().expect("one").bottom);
    cx.simulate_mouse_move(top, None, none);
    assert_eq!(screen_of(&panel, cx).frames, after.frames, "let go of");
    let selected = cx.update(|_, cx| panel.read(cx).pane.read(cx).has_selection());
    assert!(!selected);
}

/// A tall output fades out at its top while it is at its end, and at both
/// edges once scrolled into its middle.
#[gpui::test]
fn a_tall_output_fades_out_where_it_is_cut_off(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let window = screen_of(&panel, cx).windows.last().expect("one").clone();
    let first = row_point(&panel, window.top, cx);
    let last = row_point(&panel, window.top + i32::from(window.rows) - 1, cx);
    // The quads over each of these rows and as wide as the frame: the frame,
    // and what fades the row out.
    let over = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let area = panel.read(cx).area.get().expect("laid out");
            let scale = window.scale_factor();
            let quads = window.painted_quads();
            [first, last].map(|at| {
                let of_frame = |quad: &&gpui::Quad| {
                    quad.bounds.left() < area.left().scale(scale)
                        && quad.bounds.size.width < (area.size.width + px(20.0)).scale(scale)
                        && quad.bounds.contains(&at.scale(scale))
                };
                quads.iter().filter(of_frame).count()
            })
        })
    };
    assert_eq!(over(cx), [2, 1]);
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: last,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(200.0))),
        ..Default::default()
    });
    assert_eq!(over(cx), [2, 2]);
}

/// Dragged to the top of the lane and back past its bottom, the terminal's bar
/// scrolls to the first row and to the last; a press in the lane off the
/// bar goes there. The drag goes on with the pointer out of the lane.
#[gpui::test]
fn the_bar_in_the_lane_is_dragged(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let end = screen_of(&panel, cx).scroll_above;
    let (area, x) = cx.update(|window, cx| {
        let area = panel.read(cx).area.get().expect("laid out");
        (area, (area.right() + window.viewport_size().width) / 2.0)
    });
    let above = |cx: &mut VisualTestContext| screen_of(&panel, cx).scroll_above;
    let left = MouseButton::Left;
    let bottom = gpui::point(x, area.bottom() - px(2.0));
    cx.simulate_mouse_down(bottom, left, Modifiers::none());
    assert_eq!(above(cx), end, "held where it is");

    cx.run_until_parked();
    let middle = gpui::point(area.left(), bottom.y - area.size.height * 0.15);
    cx.simulate_mouse_move(middle, left, Modifiers::none());
    assert!((1..end).contains(&above(cx)), "{} of {end}", above(cx));
    let past_top = gpui::point(x, area.top() - px(50.0));
    cx.simulate_mouse_move(past_top, left, Modifiers::none());
    assert_eq!(above(cx), 0);
    cx.simulate_mouse_move(bottom, left, Modifiers::none());
    assert_eq!(above(cx), end);
    cx.simulate_mouse_up(bottom, left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(past_top, None, Modifiers::none());
    assert_eq!(above(cx), end, "let go of");

    let top = gpui::point(x, area.top() + px(1.0));
    cx.simulate_mouse_down(top, left, Modifiers::none());
    cx.simulate_mouse_up(top, left, Modifiers::none());
    assert_eq!(above(cx), 0, "a press off the bar goes there");
    let selected = cx.update(|_, cx| panel.read(cx).pane.read(cx).has_selection());
    assert!(!selected, "and selects nothing");
}

/// The bar of a tall output scrolls that output, and the view stays; one row
/// at a time too, with `[terminal] scroll = "rows"`.
#[gpui::test]
fn the_bar_of_a_tall_output_is_dragged(cx: &mut TestAppContext) {
    use termfiles_ui::settings::{Scrolling, Settings, TerminalSettings, install};
    for scroll in [Scrolling::Smooth, Scrolling::Rows] {
        let terminal = TerminalSettings {
            scroll,
            ..Default::default()
        };
        let settings = Settings {
            terminal,
            ..Default::default()
        };
        cx.update(|cx| install(cx, settings));
        let (panel, cx) = tall_outputs(cx);
        let before = screen_of(&panel, cx);
        let window = before.windows.last().expect("a tall output").clone();
        assert_eq!((window.above, window.below), (80, 0));
        let right = cx.update(|_, cx| panel.read(cx).area.get().expect("laid out").right());
        let at = |row: i32, cx: &mut VisualTestContext| {
            gpui::point(right + px(4.0), row_point(&panel, row, cx).y)
        };
        let shown = |cx: &mut VisualTestContext| {
            let screen = screen_of(&panel, cx);
            assert_eq!(screen.scroll_above, before.scroll_above, "the view stays");
            screen.windows.last().map(|it| (it.above, it.below))
        };
        let left = MouseButton::Left;
        let (last, middle) = (window.top + 19, window.top + 9);
        let from = at(last, cx);
        cx.simulate_mouse_down(from, left, Modifiers::none());
        cx.run_until_parked();
        let to = at(middle, cx);
        cx.simulate_mouse_move(to, left, Modifiers::none());
        let (above, below) = shown(cx).expect("the output");
        assert!((20..60).contains(&above) && below > 0, "{above}");
        let to = at(window.top - 3, cx);
        cx.simulate_mouse_move(to, left, Modifiers::none());
        assert_eq!(shown(cx), Some((0, 80)));
        cx.simulate_mouse_move(from, left, Modifiers::none());
        assert_eq!(shown(cx), Some((80, 0)));
        cx.simulate_mouse_up(from, left, Modifiers::none());
    }
}

/// A touchpad moves a tall output pixel by pixel, and a press selects the
/// row drawn under the pointer.
#[gpui::test]
fn a_touchpad_scrolls_a_tall_output_smoothly(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let window = screen_of(&panel, cx).windows.last().cloned();
    let window = window.expect("a tall output");
    let at = row_point(&panel, window.top + 2, cx);
    let line = cx.update(|_, cx| panel.read(cx).metrics.line_height);
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), line * 0.25)),
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = screen_of(&panel, cx).windows.last().cloned();
    assert_eq!(scrolled.map(|window| window.above), Some(79));
    let (_, offset) = cx
        .update(|_, cx| panel.read(cx).output_offset())
        .expect("scrolled on its own");
    assert!((offset - line * 0.75).abs() < px(0.1), "{offset:?}");
    let row = |at, cx: &mut VisualTestContext| {
        cx.update(|_, cx| panel.read(cx).pointer_at(at, cx).map(|pos| pos.row))
    };
    // Rows are drawn three quarters of one higher, but not past the window.
    assert_eq!(row(at, cx), Some(window.top as u16 + 3));
    let last = row_point(&panel, window.top + 19, cx);
    assert_eq!(row(last, cx), Some(window.top as u16 + 19));
    let command = row_point(&panel, window.top - 1, cx);
    assert_eq!(row(command, cx), Some(window.top as u16 - 1));
}

/// The block under the pointer is the one highlighted; none between two.
#[gpui::test]
fn the_pointer_highlights_the_block_it_is_in(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let frames = screen_of(&panel, cx).frames;
    let last = frames.len() - 1;
    for (row, expected) in [
        (frames[last].top, Some(last)),
        (frames[last].top - 1, None),
        (frames[last].top - 2, Some(last - 1)),
    ] {
        let at = row_point(&panel, row, cx);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        let hovered = cx.update(|_, cx| panel.read(cx).hovered_block(cx));
        assert_eq!(hovered, expected, "row {row}");
    }
}

/// Shown whole, an output taller than the pane keeps its command at the top
/// of the view; a click on it goes back to where it is.
#[gpui::test]
fn the_command_kept_at_the_top_is_gone_back_to(cx: &mut TestAppContext) {
    let (panel, cx) = tall_outputs(cx);
    let window = screen_of(&panel, cx).windows.last().cloned();
    let row = window.expect("a tall output").top as u16;
    let at = cell_point(&panel, 0.5, cx);
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_output_height(
            &termfiles_ui::actions::terminal::ToggleOutputHeight(row),
            window,
            cx,
        );
    });
    settle(cx);
    let screen = screen_of(&panel, cx);
    let text = |cells: &[termfiles_terminal_protocol::Cell]| -> String {
        let text: String = cells.iter().map(|cell| cell.text_or_space()).collect();
        text.trim_end().to_owned()
    };
    assert_eq!(screen.pinned.as_deref().map(text), Some("$ cmd 4".into()));

    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    settle(cx);
    let screen = screen_of(&panel, cx);
    assert_eq!(text(screen.row(0)), "$ cmd 4");
    assert_eq!(screen.pinned, None);
}
