//! The file pane's palette.
//!
//! A value the embedding application hands in, rather than constants, so the
//! application's theme can set it; [`FilesStyle::default`] is the pane's own
//! look, for an application that has none. Colors are `0xRRGGBB`, drawn with
//! gpui's `rgb()`.
//!
//! What is raised off the pane (the header, a selection, a dragged card) is
//! edged in [`FilesStyle::border`], a shade lighter than its own color, and
//! nothing else but the line under the column names is drawn in it.

use gpui::{Rgba, rgba};
use termfiles_files_protocol::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesStyle {
    /// Directories in the file list.
    pub directory: u32,
    /// Executables in the file list.
    pub executable: u32,
    /// The selected row's background.
    pub selection: u32,
    /// The faint line around what is raised, and under the column names.
    pub border: u32,
    /// Primary text.
    pub text: u32,
    /// Secondary text (sizes), also the listing's header.
    pub text_muted: u32,
    /// The error shown in place of the list.
    pub error: u32,
}

impl FilesStyle {
    /// A wash of the text's color, which lifts what it is drawn over off the
    /// pane: the header, and the row under the pointer.
    pub(crate) fn wash(&self) -> Rgba {
        rgba(self.text << 8 | 0x0f)
    }

    /// The color a name of `kind` is drawn in, and its icon.
    pub fn name_color(&self, kind: Kind) -> u32 {
        match kind {
            Kind::Directory => self.directory,
            Kind::Executable => self.executable,
            _ => self.text,
        }
    }
}

impl Default for FilesStyle {
    fn default() -> Self {
        Self {
            directory: 0x7cb0ff,
            executable: 0x7ee0a1,
            selection: 0x1f1f1f,
            border: 0x3a3a3a,
            text: 0xe8e8e8,
            text_muted: 0x808080,
            error: 0xff6b7a,
        }
    }
}
