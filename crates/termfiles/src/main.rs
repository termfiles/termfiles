//! termfiles — a file manager with a terminal built into it.
//!
//! The window is two panes: a file listing and a shell. The terminal's emulation
//! comes from the [`termfiles_terminal`] crate, which wraps Ghostty's VT engine;
//! this crate owns the window, the layout, and the file listing.

mod app;
mod files;
mod fs;
mod theme;

fn main() {
    env_logger::init();
    gpui::Application::new().run(app::open);
}
