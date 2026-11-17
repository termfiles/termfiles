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

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, CursorHideMode, Menu, MenuItem, QuitMode, SharedString,
    TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

use crate::actions::workspace::{NewFiles, NewTerminal};
use crate::keymap;
use crate::layout::Layout;
use crate::panels::Workspace;
use crate::settings::Settings;

/// The window's size when a layout does not give one.
const DEFAULT_WINDOW: (f32, f32) = (1200.0, 760.0);

/// Open the window, arranged as `layout` says, with the settings in `config`
/// (`--config`) or else the usual config file.
pub fn open(layout: Layout, config: Option<PathBuf>, cx: &mut App) {
    // gpui-kit draws through its own theme. Without this the dock comes up in
    // its light palette, which does not match the panes.
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);

    // Settings first: the keymap and every pane read them.
    let (settings, problems) = config
        .or_else(Settings::path)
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

    // A percentage is of the screen the window opens on; with no screen to
    // measure, of the default size.
    let screen = cx
        .primary_display()
        .map(|display| display.bounds().size)
        .map(|screen| (f32::from(screen.width), f32::from(screen.height)))
        .unwrap_or(DEFAULT_WINDOW);
    let width = layout
        .width
        .map_or(DEFAULT_WINDOW.0, |width| width.resolve(screen.0));
    let height = layout
        .height
        .map_or(DEFAULT_WINDOW.1, |height| height.resolve(screen.1));
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Small, so a layout of one pane can make a small window.
            window_min_size: Some(size(px(320.0), px(200.0))),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from("termfiles")),
                ..Default::default()
            }),
            // What desktops group windows and pick icons by: a layout can
            // name its own, to stand as an app of its own.
            app_id: Some(layout.app_id.clone()),
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| Workspace::new(&layout.root, window, cx)),
    )
    .expect("failed to open window");
    cx.activate(true);
}
