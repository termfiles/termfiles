//! termfiles — a file manager with a terminal built into it.
//!
//! The panes are a file listing and one or more shells, each kind a
//! self-contained crate ([`termfiles_files`], [`termfiles_terminal`]) that the
//! dock arranges. This crate owns the window, the dock, and the keys.

mod app;
mod panels;

fn main() {
    env_logger::init();
    // `gpui_platform::application()` (the `gpui-pre-platform` crate) is what
    // builds the Linux platform and picks Wayland/X11; gpui-pre's `Application`
    // has no `new()`. gpui-kit ships its own wrapper (`gpui_kit::application()`)
    // that does the same, but calling the platform crate directly keeps the app
    // usable if the dock is ever dropped.
    gpui_platform::application().run(app::open);
}
