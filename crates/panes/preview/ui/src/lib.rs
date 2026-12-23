//! A preview's drawing (see AGENTS.md, "How the crates are split"): what
//! one file or folder holds, as its core has read it — a folder's or an
//! archive's entries, an image, a PDF's pages, Markdown as a document, or text highlighted
//! by what its name says it is.
//!
//! The application places it, gives it paths and tells it its colors.

mod pages;
mod pane;
mod view;

pub use pane::{PreviewPane, SendCommand};
pub use view::{PreviewStyle, PreviewView};
