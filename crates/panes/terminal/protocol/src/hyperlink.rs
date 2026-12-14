//! A link on the screen: an address the child printed, or text it marked
//! as one with OSC 8. Called a hyperlink in the code, as a link there is
//! what ties panes together.

/// The kinds of address that are opened; no other is, whatever the child
/// prints, since what handles an address is a program started with it.
pub const HYPERLINK_SCHEMES: [&str; 5] = ["http", "https", "ftp", "mailto", "file"];

/// A hyperlink, as found under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hyperlink {
    /// Where it goes: printable ASCII without spaces, whatever the child
    /// sent, so that what is shown of it is what is opened.
    pub address: String,
    /// The cells on screen it is drawn in, a span a row.
    pub spans: Vec<HyperlinkSpan>,
    /// Whether the text on screen is something other than the address
    /// (OSC 8), so that where it goes has to be shown.
    pub hidden: bool,
    /// Whether it may be opened: its scheme is in [`HYPERLINK_SCHEMES`].
    /// One that may not can still be copied.
    pub opens: bool,
}

/// Some cells of one row of the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HyperlinkSpan {
    pub row: u16,
    pub start: u16,
    /// The column after the last.
    pub end: u16,
}

impl HyperlinkSpan {
    pub fn contains(&self, row: u16, col: u16) -> bool {
        self.row == row && (self.start..self.end).contains(&col)
    }
}
