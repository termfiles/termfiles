//! termfiles — a file manager with a terminal built into it.
//!
//! The window is two panes: a file listing and a shell, each one a self-contained
//! crate ([`termfiles_files`], [`termfiles_terminal`]). This crate owns the
//! window, the layout, and the keys that move between them.

mod app;
mod theme;

fn main() {
    env_logger::init();
    // `gpui_platform::application()` (the `gpui-pre-platform` crate) is what
    // builds the Linux platform and picks Wayland/X11; gpui-pre's `Application`
    // has no `new()`. gpui-kit ships its own wrapper (`gpui_kit::application()`)
    // that does the same, but calling the platform crate directly keeps the app
    // usable if the dock is ever dropped.
    gpui_platform::application().run(app::open);
}
