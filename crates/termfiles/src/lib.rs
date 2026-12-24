//! termfiles: a file manager with a terminal built into it.
//!
//! The app's core ([`termfiles_core`]) and its UI ([`termfiles_ui`]) made
//! and connected (see AGENTS.md, "How the crates are split"): opening the
//! window, the command line, and checking files. A library beside the
//! binary, so that the window's tests make panes as the app does.

pub mod app;
mod app_icon;
pub mod checking;
pub mod cli;
pub mod logging;
#[cfg(test)]
mod scratch;
