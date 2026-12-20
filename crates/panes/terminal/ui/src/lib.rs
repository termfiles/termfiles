//! A terminal's drawing and input (see AGENTS.md, "How the crates are
//! split"): the grid its core fills, painted, and the keys, the mouse and
//! the input method, sent to the core as commands.
//!
//! [`TerminalElement`] paints a `Screen` and knows nothing about the rest.
//!
//! ## Why this paints the grid itself
//!
//! Attaching Ghostty's own GPU surface (as `gpui-libghostty` does) gives
//! pixel-exact rendering, but the terminal then becomes a native child surface:
//! a hole GPUI cannot clip, round, or overlay. Rendering through GPUI keeps a
//! terminal usable as one pane among many. If the fidelity gaps start to matter
//! (ligatures, inline images), [`TerminalElement`] is the only thing that needs
//! replacing — the `Screen` is already the boundary everything else reads.

pub mod blink;
pub mod blocks;
mod composing;
mod images;
pub mod input_handler;
pub mod metrics;
pub mod motion;
pub mod pane;
mod selection;
pub mod view;

pub use input_handler::handle_ime;
pub use metrics::{CellMetrics, TerminalStyle};
pub use pane::{Exited, OutputTaken, SendCommand, TerminalPane, keystroke_from, mods_from};
pub use view::TerminalElement;
