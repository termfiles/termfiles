//! The file pane: reading a directory and drawing the listing.
//!
//! Self-contained like its terminal sibling: it owns the read, the state, and
//! the pixels, so the embedding application only has to place it and forward
//! input. Nothing here reaches back into the application.

mod fs;
mod listing;
mod style;
mod view;

pub use fs::{Entry, Kind, expand_user_path, format_size, format_time, home_dir};
pub use listing::{FilesPane, Listing, read_listing};
pub use style::FilesStyle;
pub use view::FilesPaneElement;
