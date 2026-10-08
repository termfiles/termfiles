//! Window chrome colors.
//!
//! Only what the window itself draws. A pane's own colors live with the pane —
//! `termfiles_files::style` for the file list, libghostty's reported palette for
//! the terminal — so a pane stays usable without this module.
//!
//! GPUI's `rgb()` is not `const`, so the palette is a set of `u32` literals and
//! call sites go through `rgb(theme::BG)`.

/// Window chrome / app background.
pub const BG: u32 = 0x0d1017;
/// Hairline separators.
pub const BORDER: u32 = 0x232a35;
/// Primary text.
pub const TEXT: u32 = 0xd7dee9;
/// Secondary text (metadata, sizes, dates).
pub const TEXT_MUTED: u32 = 0x7d8899;
/// A live terminal in the pane header.
pub const EXEC: u32 = 0x9ece6a;
/// Background of a pane toggle that is on.
pub const TOGGLE_ON: u32 = 0x1f2f46;
/// The divider between panes, while the pointer is on it.
///
/// The band is invisible at rest (only its hairline shows) and lights up when
/// the pointer is over it, which is the only cue that it can be dragged.
pub const SPLITTER_HOVER: u32 = 0x2f3947;
