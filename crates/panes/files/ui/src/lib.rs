//! A file pane's drawing and input (see AGENTS.md, "How the crates are
//! split"): what a person sees of a folder, and what they do to it, sent to
//! the pane's core as commands.
//!
//! The application places it, frames it and tells it its colors; what a
//! drop or a double click does is the application's, told by handlers.

mod drag;
mod icon;
mod pane;
mod style;
pub mod text;
mod view;
mod viewport;

pub use drag::{
    Carried, CarriedKind, DragPreview, Dragged, Dropped, Origin, mark_drops, take_drops,
};
pub use icon::{FILES_ICON, icon_path};
pub use pane::{CursorMoved, FilesPane, SendCommand};
pub use style::FilesStyle;
pub use text::{format_size, format_time, format_time_of_day, home_dir, home_relative};
pub use view::FilesPaneElement;
