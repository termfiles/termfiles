//! The file pane: reading a directory and drawing the listing.
//!
//! Self-contained like its terminal sibling: it owns the read, the state, and
//! the pixels, so the embedding application only has to place it and forward
//! input. Nothing here reaches back into the application.

mod drag;
mod fs;
mod fuzzy;
mod icon;
mod listing;
mod ops;
#[cfg(test)]
mod scratch;
mod style;
mod transfer;
mod view;
mod view_options;
mod watch;

pub use drag::{DraggedFiles, FileDrop};
pub use fs::{
    Entry, Kind, expand_user_path, format_size, format_time, format_time_of_day, home_dir,
};
pub use fuzzy::{Match, fuzzy_match};
pub use icon::{FILES_ICON, icon_path};
pub use listing::{FilesPane, Listing, Row, read_listing};
pub use ops::{
    Trashed, create, delete_permanently, is_makeable, is_name, rename, restore, trash,
    use_trash_on_this_thread,
};
pub use style::FilesStyle;
pub use transfer::{Transfer, destinations, transfer, transfer_each};
pub use view::FilesPaneElement;
pub use view_options::{Columns, Sort, SortKey, ViewOptions};
pub use watch::DirWatcher;
