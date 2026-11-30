//! The file pane's palette.
//!
//! A value the embedding application hands in, rather than constants, so the
//! application's theme can set it; [`FilesStyle::default`] is the pane's own
//! look, for an application that has none. Colors are `0xRRGGBB`, drawn with
//! gpui's `rgb()`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesStyle {
    /// Directories in the file list.
    pub directory: u32,
    /// Executables in the file list.
    pub executable: u32,
    /// The selected row's background.
    pub selection: u32,
    /// Hairline separators.
    pub border: u32,
    /// Primary text.
    pub text: u32,
    /// Secondary text (sizes), also the listing's header.
    pub text_muted: u32,
    /// The error shown in place of the list.
    pub error: u32,
}

impl Default for FilesStyle {
    fn default() -> Self {
        Self {
            directory: 0x7cb0ff,
            executable: 0x7ee0a1,
            selection: 0x1f1f1f,
            border: 0x1c1c1c,
            text: 0xe8e8e8,
            text_muted: 0x808080,
            error: 0xff6b7a,
        }
    }
}
