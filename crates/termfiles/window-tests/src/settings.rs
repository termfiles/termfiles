//! The settings reach the panes they describe.

use super::*;
use std::borrow::Cow;
use termfiles_ui::keymap::Binding;
use termfiles_ui::settings::{Settings, TerminalSettings};

/// Install `settings` the way startup does, before anything reads
/// them: the keymap is built from them too.
fn install(cx: &mut TestAppContext, settings: Settings) {
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
}

#[gpui::test]
fn a_terminal_starts_with_the_theme_and_the_font(cx: &mut TestAppContext) {
    install(
        cx,
        Settings {
            terminal: TerminalSettings {
                font_family: "Configured Mono".into(),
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
    let (background, foreground, font) = cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let screen = panel.pane.read(cx).screen();
        let screen = screen.lock().expect("screen lock");
        (
            screen.background.to_hex(),
            screen.foreground.to_hex(),
            panel.style.font_family.to_string(),
        )
    });
    assert_eq!((background, foreground), (0x112233, 0x445566));
    assert_eq!(font, "Configured Mono");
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
