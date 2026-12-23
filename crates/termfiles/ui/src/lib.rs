//! The app's drawing and input: the window, the dock and the panels in it,
//! the palette, the actions and the keys (see AGENTS.md, "How the crates
//! are split").
//!
//! Every change to files and every program run is asked of the app's core
//! through [`work`], and panes are made through [`pane_makers`]; the app's
//! joining crate, `termfiles`, installs both before a window opens.
//!
//! With the `testing` feature the panels and the palette are public, so that
//! the window's tests, a crate of their own, can reach what is in them. What
//! is `pub` in those modules is otherwise seen nowhere outside this crate.

// The docs are built with the private items, so a link to one resolves; and
// the panels are private only without `testing`.
#![allow(rustdoc::private_intra_doc_links)]

pub mod actions;
pub mod keymap;
pub mod pane_makers;
pub mod places;
pub mod settings;
pub mod work;

#[cfg(not(feature = "testing"))]
mod palette;
#[cfg(feature = "testing")]
pub mod palette;
#[cfg(not(feature = "testing"))]
mod panels;
#[cfg(feature = "testing")]
pub mod panels;
mod shortcut;

pub use panels::hiding::HideableWindow;
pub use panels::{Workspace, is_icon};
use termfiles_protocol::layout;
