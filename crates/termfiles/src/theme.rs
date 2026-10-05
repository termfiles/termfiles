//! Color palette.
//!
//! GPUI's `rgb()` is not `const`, so the palette is a set of `u32` literals and
//! call sites go through `rgb(theme::BG)`. Keeping the literals in one place
//! means a theme switch is a one-file change.

/// Window chrome / app background.
pub const BG: u32 = 0x0d1017;
/// Panel and header surfaces.
pub const SURFACE: u32 = 0x14181f;
/// Sidebar / list background.
pub const SURFACE_ALT: u32 = 0x11151c;
/// Hovered row.
pub const HOVER: u32 = 0x1c222c;
/// Selected row.
pub const SELECTION: u32 = 0x1f2f46;
/// Hairline separators.
pub const BORDER: u32 = 0x232a35;
/// Primary text.
pub const TEXT: u32 = 0xd7dee9;
/// Secondary text (metadata, sizes, dates).
pub const TEXT_MUTED: u32 = 0x7d8899;
/// Accent for interactive affordances.
pub const ACCENT: u32 = 0x62a0ea;
/// Directories in the file list.
pub const DIR: u32 = 0x8ab4f8;
/// Executables in the file list.
pub const EXEC: u32 = 0x9ece6a;

// The terminal does not read its colors from here: libghostty reports the
// terminal's own background, foreground, and palette, and the painter uses
// those. `Screen`'s fallback values cover the window between opening the pane
// and the child's first paint.
