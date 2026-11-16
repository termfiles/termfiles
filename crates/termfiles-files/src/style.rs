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
            directory: 0x8ab4f8,
            executable: 0x9ece6a,
            selection: 0x1f2f46,
            border: 0x232a35,
            text: 0xd7dee9,
            text_muted: 0x7d8899,
            error: 0xe06c75,
        }
    }
}
