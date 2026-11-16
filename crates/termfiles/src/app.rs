//! The window: a dock holding the file pane and the terminals, plus the theme
//! and keys that go with it.
//!
//! The panes and their arrangement live in [`crate::panels`]. What is here is
//! the shell around them — the entry point, the theme, and the key bindings.
//!
//! The bindings are declared here but handled on the workspace element, not
//! through a global `Application::on_action`: an action dispatched on the view's
//! path already carries the window, while a global listener would have to reach
//! one with `WindowHandle::update` — and calling that from inside the action
//! re-enters the window and is refused (`update` returns `Err`, silently doing
//! nothing). Wire an action on the element that owns the state.

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, QuitMode, SharedString, TitlebarOptions,
    WindowBounds, WindowOptions, actions, px, size,
};

use crate::panels::Workspace;

actions!(termfiles, [NewTerminal, NewFiles, Copy, Paste, SelectAll]);

/// Open the window and put a workspace in it.
pub fn open(cx: &mut App) {
    // gpui-kit draws through its own theme. Without this the dock comes up in
    // its light palette, which does not match the panes.
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);

    cx.bind_keys([
        KeyBinding::new("ctrl-shift-t", NewTerminal, None),
        KeyBinding::new("ctrl-shift-f", NewFiles, None),
        // The terminal's copy, paste and select-all: plain Ctrl+C, Ctrl+V and
        // Ctrl+A are keystrokes of their own there (interrupt, readline's
        // quoted insert, start of line), so the shifted chords are the
        // convention. Handled by the focused terminal, so they do nothing
        // elsewhere.
        KeyBinding::new("ctrl-shift-c", Copy, None),
        KeyBinding::new("ctrl-shift-v", Paste, None),
        KeyBinding::new("ctrl-shift-a", SelectAll, None),
    ]);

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
