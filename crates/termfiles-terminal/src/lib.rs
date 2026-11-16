//! A terminal pane for GPUI applications.
//!
//! This crate supplies the process, the placement, and the pixels; the emulator
//! is Ghostty's, via [`libghostty_vt`]. Put together:
//!
//! - [`Pty`] runs the child process and moves bytes to and from it.
//! - [`Vt`] owns the emulator and refreshes a [`Screen`] from it.
//! - [`KeyEncoder`] translates GPUI keystrokes into the bytes the child expects.
//! - [`TerminalPane`] owns the three of them and is what an application drives.
//! - [`TerminalElement`] paints a [`Screen`] and knows nothing about the rest.
//!
//! The [`Screen`] in the middle is the seam that makes the crate testable and the
//! emulator replaceable: it is plain data, with no GPUI and no libghostty in it.
//!
//! ```no_run
//! use termfiles_terminal::{CellMetrics, TerminalElement, TerminalPane, TerminalStyle};
//! # fn example(cx: &mut gpui::App) -> anyhow::Result<()> {
//! let style = TerminalStyle::default();
//! let metrics = CellMetrics::measure(&style, cx.text_system());
//! let mut pane = TerminalPane::new("bash", &[], None, Default::default())?;
//!
//! // Once per frame:
//! pane.pump();
//! let element = TerminalElement::new(pane.screen(), style, metrics);
//! # let _ = element;
//! # Ok(())
//! # }
//! ```
//!
//! ## Why this paints the grid itself
//!
//! Attaching Ghostty's own GPU surface (as `gpui-libghostty` does) gives
//! pixel-exact rendering, but the terminal then becomes a native child surface:
//! a hole GPUI cannot clip, round, or overlay. Rendering through GPUI keeps a
//! terminal usable as one pane among many. If the fidelity gaps start to matter
//! (ligatures, inline images), [`TerminalElement`] is the only thing that needs
//! replacing — [`Screen`] is already the boundary everything else reads.

pub mod input;
pub mod input_handler;
pub mod metrics;
pub mod mouse;
pub mod pane;
pub mod png;
pub mod pty;
pub mod screen;
pub mod view;
pub mod vt;

pub use input::{KeyAction, KeyEncoder};
pub use input_handler::handle_ime;
pub use metrics::{CellMetrics, TerminalStyle};
pub use mouse::{MouseAction, MouseButton, MouseInput};
pub use pane::TerminalPane;
pub use pty::{Pty, Size};
pub use screen::{Attrs, Cell, Cursor, Image, PixelFormat, Placement, Rgb8, Screen};
pub use view::TerminalElement;
pub use vt::{PointerPos, Vt};
