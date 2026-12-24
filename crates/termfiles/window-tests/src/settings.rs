//! The settings reach the panes they describe.

use super::*;
use std::borrow::Cow;
use termfiles_terminal_protocol::CursorShape;
use termfiles_ui::keymap::Binding;
use termfiles_ui::settings::{CursorSettings, FontSettings, Settings, TerminalSettings};

/// Install `settings` the way startup does, before anything reads
/// them: the keymap is built from them too.
fn install(cx: &mut TestAppContext, settings: Settings) {
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
}

#[gpui::test]
fn a_terminal_starts_with_the_theme_the_font_and_the_cursor(cx: &mut TestAppContext) {
    install(
        cx,
        Settings {
            terminal: TerminalSettings {
                font: FontSettings {
                    family: "Configured Mono".into(),
                    ..FontSettings::default()
                },
                cursor: CursorSettings {
                    shape: CursorShape::Bar,
                    blink: 500,
                },
                ..TerminalSettings::default()
            },
            theme: Theme {
                terminal_background: 0x112233,
                terminal_foreground: 0x445566,
                ..Theme::default()
            },
            ..Settings::default()
        },
    );
    let (panel, cx) = terminal_showing(cx, b"");
    let (background, foreground, cursor, font) = cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let screen = panel.pane.read(cx).screen();
        let screen = screen.lock().expect("screen lock");
        (
            screen.background.to_hex(),
            screen.foreground.to_hex(),
            screen.cursor.map(|cursor| (cursor.shape, cursor.blinking)),
            panel.style.font_family.to_string(),
        )
    });
    assert_eq!((background, foreground), (0x112233, 0x445566));
    assert_eq!(cursor, Some((CursorShape::Bar, true)));
    assert_eq!(font, "Configured Mono");
}

/// The grid is what is left inside the padding: its first cell starts there,
/// its rows and columns are those that fit, and a press on the padding is on
/// the nearest cell.
#[gpui::test]
fn the_padding_is_kept_clear_around_the_grid(cx: &mut TestAppContext) {
    let [top, right, bottom, left] = [40.0, 30.0, 20.0, 10.0];
    install(
        cx,
        Settings {
            terminal: TerminalSettings {
                padding: [top, right, bottom, left],
                ..TerminalSettings::default()
            },
            ..Settings::default()
        },
    );
    let (panel, cx) = terminal_showing(cx, b"hello");
    let window = cx.update(|window, _cx| window.viewport_size());
    let (area, fits, size) = cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let area = panel.area.get().expect("the grid was laid out");
        let fits = panel.metrics.grid_size(area.size);
        (area, fits, panel.pane.read(cx).size())
    });
    // The frames around commands have a place of their own at the sides.
    let inset = termfiles_terminal_ui::blocks::INSET;
    let lane = termfiles_terminal_ui::blocks::LANE;
    assert_eq!(area.origin, gpui::point(px(left) + inset, px(top)));
    assert_eq!(area.right(), window.width - px(right) - inset - lane);
    assert_eq!(area.bottom(), window.height - px(bottom));
    assert_eq!((size.cols, size.rows), fits);

    let corner = gpui::point(px(1.0), px(1.0));
    let at = cx.update(|_window, cx| panel.read(cx).pointer_at(corner, cx));
    assert_eq!(at.map(|at| (at.col, at.row)), Some((0, 0)));
}

/// With `blocks = false` a terminal is plain: no frames, nor a place for them
/// at the sides, a tall output at its full height, and no command kept at
/// the top.
#[gpui::test]
fn without_blocks_a_terminal_is_plain(cx: &mut TestAppContext) {
    for blocks in [true, false] {
        install(
            cx,
            Settings {
                terminal: TerminalSettings {
                    blocks,
                    output_rows: 5,
                    ..TerminalSettings::default()
                },
                ..Settings::default()
            },
        );
        let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
        let output = format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07cmd\r\n\x1b]133;C\x07{lines}\x1b]133;D;0\x07\
             \x1b]133;A\x07$ \x1b]133;B\x07"
        );
        let (panel, cx) = terminal_showing(cx, output.leak().as_bytes());
        cx.update(|_window, cx| {
            let panel = panel.read(cx);
            let area = panel.area.get().expect("the grid was laid out");
            let screen = panel.pane.read(cx).screen();
            let screen = screen.lock().expect("the screen");
            assert_eq!(area.origin.x > px(0.0), blocks);
            assert_eq!(!screen.frames.is_empty(), blocks);
            assert_eq!(!screen.windows.is_empty(), blocks);
            if !blocks {
                assert!(screen.pinned.is_none());
                assert!(screen.scroll_above > 100, "{}", screen.scroll_above);
            }
        });
    }
}

#[gpui::test]
fn the_configured_shell_wins_over_shell(cx: &mut TestAppContext) {
    install(
        cx,
        Settings {
            terminal: TerminalSettings {
                shell: Some("/configured/shell".into()),
                ..TerminalSettings::default()
            },
            ..Settings::default()
        },
    );
    assert_eq!(
        cx.update(|cx| termfiles_ui::panels::terminal::default_shell(cx)),
        "/configured/shell"
    );
}

/// A `[[keymap]]` row is bound like a built-in one.
#[gpui::test]
fn a_user_keymap_row_is_bound(cx: &mut TestAppContext) {
    install(
        cx,
        Settings {
            keymap: vec![Binding {
                keys: Cow::Borrowed("ctrl-shift-x"),
                action: Cow::Borrowed("terminal::SelectAll"),
                context: Cow::Borrowed("Terminal"),
                args: None,
                steps: Vec::new(),
            }],
            ..Settings::default()
        },
    );
    let (panel, cx) = terminal_showing(cx, b"hello");
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.simulate_keystrokes("ctrl-shift-x");
    assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello"));
}

/// In the dock, which keeps what a panel last drew until it says it changed,
/// the focused terminal's cursor goes on blinking, and the other's stays.
#[gpui::test]
fn the_cursor_blinks_in_the_focused_terminal_alone(cx: &mut TestAppContext) {
    install(
        cx,
        Settings {
            terminal: TerminalSettings {
                cursor: CursorSettings {
                    blink: 500,
                    ..CursorSettings::default()
                },
                ..TerminalSettings::default()
            },
            ..Settings::default()
        },
    );
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { shell = "@cat@" } }], focus = true },
          { tabs = [{ terminal = { shell = "@cat@" } }] },
        ]
        "#,
    );
    let panes: Vec<_> = terminals(&workspace, cx)
        .iter()
        .map(|panel| panel.read_with(cx, |panel, _| panel.pane.clone()))
        .collect();
    cx.update(|window, cx| {
        window.activate_window();
        for pane in &panes {
            let output = termfiles_terminal_protocol::Command::Feed(b"hello".to_vec());
            pane.update(cx, |pane, cx| pane.send(output, cx));
        }
    });
    cx.run_until_parked();
    for out in [false, true, false, true, false] {
        let cursors_out: Vec<_> = panes
            .iter()
            .map(|pane| pane.read_with(cx, |pane, _| pane.cursor_is_out()))
            .collect();
        assert_eq!(cursors_out, [out, false]);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
    }
}

/// A dialog that notes the font it is drawn in.
struct FontNoted(std::rc::Rc<std::cell::RefCell<String>>);

impl gpui::EventEmitter<termfiles_ui::panels::modal::Answered<()>> for FontNoted {}

impl termfiles_ui::panels::modal::Modal for FontNoted {
    type Answer = ();

    fn submit(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

impl Render for FontNoted {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        *self.0.borrow_mut() = window.text_style().font_family.to_string();
        gpui::div()
    }
}

/// What is drawn in the window is in the font of `[font]`.
#[gpui::test]
fn the_window_is_drawn_in_the_font_set(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, "version = 1\n[root]\ntabs = [{ preview = {} }]");
    let settings = Settings {
        font_family: Some("Configured Sans".into()),
        ..Settings::default()
    };
    let drawn = std::rc::Rc::default();
    cx.update(|window, cx| {
        termfiles::app::set_theme(&settings, cx);
        let noted = FontNoted(std::rc::Rc::clone(&drawn));
        workspace.update(cx, |workspace, cx| {
            workspace.ask_in_modal(|_, _| noted, window, cx, |_, _, _, _| {});
        });
    });
    cx.run_until_parked();
    assert_eq!(*drawn.borrow(), "Configured Sans");
}
