//! What a preview's UI and core share (see AGENTS.md, "How the crates are
//! split"): the command to show a path, and what is shown of it.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The most of a text file read: past this, the start is shown.
pub const TEXT_LIMIT: usize = 256 * 1024;
/// The most entries of a folder or an archive listed.
pub const ENTRY_LIMIT: usize = 2000;
/// The largest PDF drawn: one is read whole.
pub const PDF_LIMIT: u64 = 64 * 1024 * 1024;
/// The most pixels a PDF's page is drawn across. In a pane wider than that, it
/// is stretched.
pub const PAGE_WIDTH: u32 = 2400;

/// What a preview's UI asks of its core.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Show this path, reading it unless it is the one shown already.
    Show(PathBuf),
    /// Show nothing, stopping what is played.
    Clear,
    /// These strips of the PDF shown are in view, `width` pixels wide: draw
    /// them, and those next to them. The others are let go of.
    ShowStrips { strips: Range<usize>, width: u32 },
    /// A video's picture, or a song's cover, has this many pixels to be shown
    /// in: draw it to fit.
    FitPicture { width: u32, height: u32 },
    /// Play the sound or video shown, or pause it.
    TogglePlay,
    /// Go to this long after its start, playing on if it is.
    Seek(Duration),
    /// Silence it, or let it be heard again. Those shown next are as well.
    ToggleMute,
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
    /// A PDF, drawn as it comes into view.
    Pdf(Pdf),
    /// A sound or a video, to be played.
    Media(Box<Media>),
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

/// A PDF's pages, cut into strips: each is drawn by itself, so that a page many
/// screens high is drawn as sharp as any other, and only where it is looked at.
#[derive(Clone, Debug, PartialEq)]
pub struct Pdf {
    /// How many pages it has.
    pub pages: usize,
    /// The strips of them all, from the top of the first page.
    pub strips: Arc<[Strip]>,
    /// Those drawn, by their index: the ones in view and next to it.
    pub drawn: BTreeMap<usize, DrawnStrip>,
}

/// A part of a page, as wide as the page. Most pages are one strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// The page's index.
    pub page: usize,
    /// Where on the page it starts and ends, in widths of the page.
    pub top: f32,
    pub bottom: f32,
    /// Whether the page ends with it.
    pub last: bool,
}

impl Strip {
    /// The rows of pixels it takes of its page, drawn `width` pixels wide. The
    /// next strip starts right where it ends.
    pub fn rows(&self, width: u32) -> Range<u32> {
        let row = |at: f32| (at * width as f32).round() as u32;
        let top = row(self.top);
        top..row(self.bottom).max(top + 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawnStrip {
    Drawn(Bitmap),
    /// It could not be drawn.
    Failed,
}

/// A sound or a video, as far as it has been played.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    /// How large its picture is, in pixels: a video's, or `None` for a sound.
    pub size: Option<(u32, u32)>,
    /// What it says it is called, and by whom.
    pub title: Option<String>,
    pub artist: Option<String>,
    /// How long it is, if it says.
    pub duration: Option<Duration>,
    /// How far it has been played.
    pub position: Duration,
    pub playing: bool,
    /// Whether it is silenced, or `None` if there is no sound in it.
    pub muted: Option<bool>,
    /// The picture at `position`, or a sound's cover. `None` until drawn, and
    /// for a sound with no cover.
    pub picture: Option<Bitmap>,
    /// Whether there is a picture to draw, once it is known how large.
    pub pictured: bool,
    /// What went wrong, if something did: no sound to be heard, say.
    pub note: Option<String>,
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
