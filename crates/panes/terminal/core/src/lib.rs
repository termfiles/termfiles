//! A terminal's core (see AGENTS.md, "How the crates are split"): the child
//! process and its pty, and Ghostty's VT engine, which turns what the child
//! writes into a screen.
//!
//! - [`Pty`] runs the child process and moves bytes to and from it.
//! - [`Vt`] owns the emulator and refreshes a `Screen` from it.
//! - [`KeyEncoder`] translates keystrokes into the bytes the child expects.
//! - [`Terminal`] owns the three of them and is what the joining crate drives.
//!
//! The `Screen` in the middle (in the protocol) is the seam that keeps the
//! drawing apart: it is plain data, with no gpui and no libghostty in it.
//!
//! The pty's reader is a thread of the core's own, unlike the rest of its
//! work: it blocks on the child for the pane's whole life, which a job
//! would hold a thread of gpui's for. Nothing waits on what it reads until
//! the UI asks (`Command::StartReading`), so a test never has it wake the
//! UI.

mod cursor_blink;
mod escapes;
mod hyperlink;
pub mod input;
pub mod layout;
mod marks;
pub mod mouse;
pub mod png;
mod prompts;
pub mod pty;
mod reprint;
mod runs;
mod search;
mod shell_marks;
pub mod terminal;
mod trim;
pub mod vt;

pub use input::KeyEncoder;
pub use pty::Pty;
pub use terminal::Terminal;
pub use vt::Vt;
