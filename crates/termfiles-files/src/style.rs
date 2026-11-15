//! The file pane's palette.
//!
//! Separate from the application's chrome colors: the pane is usable on its own,
//! so its appearance cannot depend on the embedding application defining them.
//! GPUI's `rgb()` is not `const`, so these are `u32` literals and call sites go
//! through `rgb(color)`.

/// Directories in the file list.
pub const DIR: u32 = 0x8ab4f8;
/// Executables in the file list.
pub const EXEC: u32 = 0x9ece6a;
/// Selected row.
pub const SELECTION: u32 = 0x1f2f46;
/// Hairline separators.
pub const BORDER: u32 = 0x232a35;
/// Primary text.
pub const TEXT: u32 = 0xd7dee9;
/// Secondary text (metadata, sizes, dates), also the listing's header.
pub const TEXT_MUTED: u32 = 0x7d8899;
/// The error shown in place of the list.
pub const ERROR: u32 = 0xe06c75;
