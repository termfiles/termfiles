//! The window: a dock holding the file pane and the terminals, plus the theme
//! and keys that go with it.
//!
//! The panes and their arrangement live in [`crate::panels`], the actions in
//! [`crate::actions`] and the keys in [`crate::keymap`]. What is here is the
//! shell around them — the entry point and the theme.
//!
//! Actions are handled on the element that owns the state, not through a
//! global `Application::on_action`: an action dispatched on the view's path
//! already carries the window, while a global listener would have to reach
//! one with `WindowHandle::update` — and calling that from inside the action
//! re-enters the window and is refused (`update` returns `Err`, silently
//! doing nothing).

use gpui::{
    App, AppContext, Bounds, CursorHideMode, Menu, MenuItem, QuitMode, SharedString,
    TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

use crate::actions::workspace::{NewFiles, NewTerminal};
use crate::keymap;
use crate::panels::Workspace;
use crate::settings::Settings;

/// Open the window and put a workspace in it.
pub fn open(cx: &mut App) {
    // gpui-kit draws through its own theme. Without this the dock comes up in
    // its light palette, which does not match the panes.
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);

    // Settings first: the keymap and every pane read them.
    let (settings, problems) = Settings::path()
        .map(|path| Settings::load(&path))
        .unwrap_or_default();
    for problem in problems {
        log::warn!("config: {problem}");
    }
    cx.set_global(settings);

    keymap::install(cx);

    // gpui hides the mouse pointer on a key press until the mouse moves, and
    // by default also on any key that runs an action. In a file manager the
    // keys that run actions are navigation — the arrows, Enter — between
    // which the pointer is still in use, so at most typing (a key that
    // produces text) hides it.
    cx.set_cursor_hide_mode(if Settings::get(cx).mouse.hide_while_typing {
        CursorHideMode::OnTyping
    } else {
        CursorHideMode::Never
    });

    cx.set_menus(vec![Menu {
        name: "Termfiles".into(),
        items: vec![
            MenuItem::action("New Terminal", NewTerminal),
            MenuItem::action("New File Pane", NewFiles),
        ],
        disabled: false,
    }]);

    // Closing the last pane takes the window with it, so quitting has to come
    // from that window going away, not from the platform's own count.
    cx.set_quit_mode(QuitMode::LastWindowClosed);

    let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(600.0), px(360.0))),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from("termfiles")),
                ..Default::default()
            }),
            app_id: Some("termfiles".into()),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Workspace::new(window, cx)),
    )
    .expect("failed to open window");
    cx.activate(true);
}
