//! A layout: what it is, and reading and writing its text, are the
//! protocol's; its files, and checking the command line's paths against
//! it, the core's.

pub use termfiles_core::layout::{check_args, layouts_dir, list, path_for_name, resolve, write};
pub use termfiles_protocol::layout::*;
