//! termfiles — a file manager with a terminal built into it.
//!
//! The window is two panes: a file listing and a shell, each one a self-contained
//! crate ([`termfiles_files`], [`termfiles_terminal`]). This crate owns the
//! window, the layout, and the keys that move between them.

mod app;
mod theme;

fn main() {
    env_logger::init();
    gpui::Application::new().run(app::open);
}
