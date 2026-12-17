//! What a preview's UI and core share (see AGENTS.md, "How the crates are
//! split"): the command to show a path, and what is shown of it.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most of a text file read: past this, the start is shown.
pub const TEXT_LIMIT: usize = 256 * 1024;
/// The most entries of a folder or an archive listed.
pub const ENTRY_LIMIT: usize = 2000;
/// The largest PDF read to draw its first page: one is read whole.
pub const PDF_LIMIT: u64 = 64 * 1024 * 1024;
/// The most pixels on a drawn page's longer side.
pub const PAGE_PIXELS: u32 = 1600;

/// What a preview's UI asks of its core.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Show this path, reading it unless it is the one shown already.
    Show(PathBuf),
}

/// What a preview shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The path shown, if any, and what of it has been read.
    pub shown: Option<Shown>,
}

impl State {
    /// The path shown, if any.
    pub fn path(&self) -> Option<&Path> {
        self.shown.as_ref().map(|shown| shown.path.as_path())
    }

    /// What is shown of it, once read.
    pub fn content(&self) -> Option<&Content> {
        self.shown.as_ref()?.content.as_ref()
    }
}

/// A path shown, and what of it has been read.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub path: PathBuf,
    /// `None` while it is being read.
    pub content: Option<Content>,
}

/// What is shown of a path.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A folder's entries, folders first, each with whether it is one.
    Folder {
        entries: Vec<(String, bool)>,
        cut: bool,
    },
    /// An archive's entries, by their path inside it.
    Archive { entries: Vec<String>, cut: bool },
    /// An image, drawn from the file.
    Image,
    /// A PDF: its first page, drawn, and how many pages it has.
    Pdf { page: Bitmap, pages: usize },
    /// Markdown, drawn as a document.
    Markdown { text: String, cut: bool },
    /// Text, highlighted as `language` (a Markdown code block's name) when
    /// one is known for its name.
    Text {
        text: String,
        language: Option<&'static str>,
        cut: bool,
    },
    /// Anything else: what kind of file it is, and its size.
    Other { kind: String, size: u64 },
    /// It could not be read.
    Unreadable(String),
}

/// An image the core drew, as the UI draws it: `width` × `height` pixels,
/// four bytes each in the order blue, green, red, alpha, row by row.
/// Shared, as a state is cloned to the UI each time it is asked.
#[derive(Clone, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
}

impl fmt::Debug for Bitmap {
    // Its pixels would fill a test's failure with numbers.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bitmap({}×{})", self.width, self.height)
    }
}
