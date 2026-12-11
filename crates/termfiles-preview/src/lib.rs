//! The preview pane: what one file or folder holds, read off the UI thread
//! and drawn — a folder's or an archive's entries, an image, Markdown as a
//! document, or text highlighted by what its name says it is.
//!
//! Self-contained like its file pane and terminal siblings: it owns the
//! read, the state and the pixels, so the embedding application only has to
//! place it, give it paths and tell it its colors. Nothing here reaches back
//! into the application; what only the application knows (whether a file
//! holds an archive) it is handed.

pub mod content;
mod pane;
#[cfg(test)]
mod scratch;
mod view;

pub use content::Content;
pub use pane::PreviewPane;
pub use view::{PreviewStyle, PreviewView};
