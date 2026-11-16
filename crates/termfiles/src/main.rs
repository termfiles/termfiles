//! termfiles — a file manager with a terminal built into it.
//!
//! The panes are a file listing and one or more shells, each kind a
//! self-contained crate ([`termfiles_files`], [`termfiles_terminal`]) that the
//! dock arranges. This crate owns the window, the dock, and the keys.

mod actions;
mod app;
mod keymap;
mod panels;
mod settings;

fn main() {
    env_logger::init();
    // `gpui_platform::application()` (the `gpui-pre-platform` crate) is what
    // builds the Linux platform and picks Wayland/X11; gpui-pre's `Application`
    // has no `new()`. gpui-kit ships its own wrapper (`gpui_kit::application()`)
    // that does the same, but calling the platform crate directly keeps the app
    // usable if the dock is ever dropped.
    //
    // `with_assets` is what makes the kit's icons draw at all: an `IconName`
    // resolves to a path, and without a source nothing answers, so every one —
    // the dock's own ellipsis and zoom glyphs included — renders blank. The
    // bundled set carries the whole Lucide catalog gpui-kit names.
    gpui_platform::application()
        .with_assets(gpui_kit::assets::Assets::new(""))
        .run(app::open);
}
