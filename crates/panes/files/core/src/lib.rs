//! A file pane's core (see AGENTS.md, "How the crates are split"): reading
//! a directory, the cursor, the selection and the filter in its listing,
//! and the operations on files — making, renaming, moving, copying, the
//! trash.
//!
//! Nothing here reaches back into the application.

mod fs;
mod fuzzy;
mod listing;
pub mod mounts;
mod ops;
#[cfg(test)]
mod scratch;
mod transfer;
mod view_options;
mod watch;

pub use fs::{config_home, data_home, entry_for, expand_user_path, home_dir};
pub use fuzzy::{Match, fuzzy_match};
pub use listing::{Changed, Files, Listed, read_listing};
pub use ops::{
    Trashed, create, delete_permanently, is_makeable, is_name, rename, restore, trash,
    use_trash_on_this_thread, write_new,
};
pub use transfer::{Transfer, destinations, move_path, rename_new, transfer_each};
pub use watch::DirWatcher;
