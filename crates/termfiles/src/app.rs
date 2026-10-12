//! The window: a dock holding the file pane and the terminals, plus the theme
//! and keys that go with it.
//!
//! The panes and their arrangement live in [`crate::panels`]. What is here is
//! the shell around them — the entry point, the theme, and the key bindings.

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, SharedString, TitlebarOptions,
    WindowBounds, WindowOptions, actions, px, size,
};

use crate::panels::Workspace;

actions!(termfiles, [NewTerminal, NewFiles]);

/// Open the window and put a workspace in it.
pub fn open(cx: &mut App) {
    // gpui-kit draws through its own theme. Without this the dock comes up in
    // its light palette, which does not match the panes.
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);

    cx.bind_keys([
        KeyBinding::new("ctrl-shift-t", NewTerminal, None),
        KeyBinding::new("ctrl-shift-f", NewFiles, None),
    ]);
    cx.on_action(|_: &NewTerminal, cx: &mut App| with_workspace(cx, |workspace, window, cx| {
        workspace.new_terminal(window, cx);
    }));
    cx.on_action(|_: &NewFiles, cx: &mut App| with_workspace(cx, |workspace, window, cx| {
        workspace.new_files(window, cx);
    }));

    cx.set_menus(vec![Menu {
        name: "Termfiles".into(),
        items: vec![
            MenuItem::action("New Terminal", NewTerminal),
            MenuItem::action("New File Pane", NewFiles),
        ],
        disabled: false,
    }]);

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

/// Run `f` against the workspace of the active window, if there is one.
///
/// The actions above are global, but a terminal or a file pane belongs to one
/// window's workspace, so each is routed to the window that has the keyboard.
fn with_workspace(
    cx: &mut App,
    f: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>),
) {
    let Some(window) = cx.active_window() else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        let Some(workspace) = window.root::<Workspace>().flatten() else {
            return;
        };
        workspace.update(cx, |workspace, cx| f(workspace, window, cx));
    });
}
