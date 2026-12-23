//! Grid geometry, derived from the terminal font.
//!
//! Cell metrics live here rather than in [`crate::view`] because the pane needs
//! them to size the PTY and the painter needs them to place glyphs; both must
//! agree, or the child ends up believing it has a different window than it does.

use std::time::Duration;

use gpui::{
    App, Font, FontStyle, FontWeight, Hsla, Pixels, SharedString, Size, TextSystem, px, rgba,
};

/// Terminal appearance. The cell size is derived from the font's own metrics so
/// the grid never drifts away from the glyphs.
#[derive(Debug, Clone)]
pub struct TerminalStyle {
    pub font_family: SharedString,
    pub font_size: Pixels,
    /// Multiplier applied to the font's natural line height.
    pub line_height_factor: f32,
    /// Extra horizontal space between cells, as a fraction of the advance width.
    pub letter_spacing: f32,
    /// How long a blinking cursor is shown, and then hidden; zero for one
    /// that stays, though it is asked to blink.
    pub cursor_blink: Duration,
    /// What is drawn over the cells selected, under their text.
    pub selection: Hsla,
    /// The corners of a selection.
    pub selection_radius: Pixels,
    /// What is drawn under what a search has found, and under the match gone
    /// to.
    pub found: Hsla,
    pub found_current: Hsla,
    /// The frame around a command in a block while it runs, once it has
    /// succeeded and once it has failed, as opaque as each is; what is
    /// written in the frame's bottom edge is in the same color, opaque.
    pub running: Hsla,
    pub succeeded: Hsla,
    pub failed: Hsla,
    /// The same of the other blocks; `None` for the foreground, faintly.
    pub other: Option<Hsla>,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            // A Nerd Font with CJK coverage; GPUI's fallback stack covers the
            // rest. The embedding application is expected to override this.
            font_family: "Maple Mono NF CN".into(),
            font_size: px(13.0),
            line_height_factor: 1.4,
            letter_spacing: 0.0,
            cursor_blink: Duration::ZERO,
            selection: rgba(0x7cb0ff4d).into(),
            selection_radius: px(4.0),
            found: rgba(0xedb21d4d).into(),
            found_current: rgba(0xf2701ab3).into(),
            running: rgba(0xedb21d99).into(),
            succeeded: rgba(0x43b26259).into(),
            failed: rgba(0xd94e4e59).into(),
            other: None,
        }
    }
}

/// Measured cell geometry, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    pub advance: Pixels,
    pub line_height: Pixels,
}

impl CellMetrics {
    /// Measure the terminal font. Everything the painter and the PTY sizing do
    /// derives from this; nothing hard-codes a cell size.
    pub fn measure(style: &TerminalStyle, text_system: &TextSystem) -> Self {
        let font_id = text_system.resolve_font(&build_font(
            style.font_family.clone(),
            FontWeight::NORMAL,
            false,
        ));
        let advance = text_system
            .advance(font_id, style.font_size, 'm')
            .map(|size| size.width)
            // A missing 'm' should not be fatal; fall back to a plausible
            // monospace ratio and keep going.
            .unwrap_or(style.font_size * 0.6);
        Self {
            advance: advance + advance * style.letter_spacing,
            line_height: style.font_size * style.line_height_factor,
        }
    }

    /// Convenience wrapper for callers that already have an [`App`].
    pub fn measure_in(style: &TerminalStyle, cx: &App) -> Self {
        Self::measure(style, cx.text_system())
    }

    /// How many columns and rows fit in `size`.
    pub fn grid_size(&self, size: Size<Pixels>) -> (u16, u16) {
        let cols = (size.width / self.advance).floor().max(1.0) as u32;
        let rows = (size.height / self.line_height).floor().max(1.0) as u32;
        (clamp_u16(cols), clamp_u16(rows))
    }

    /// The cell size as whole pixels, for the PTY's pixel dimensions.
    pub fn cell_size_px(&self) -> (u16, u16) {
        (
            f32::from(self.advance).round() as u16,
            f32::from(self.line_height).round() as u16,
        )
    }
}

fn clamp_u16(value: u32) -> u16 {
    value.min(u32::from(u16::MAX)) as u16
}

pub(crate) fn build_font(family: SharedString, weight: FontWeight, italic: bool) -> Font {
    Font {
        family,
        features: Default::default(),
        fallbacks: None,
        weight,
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}
