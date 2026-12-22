//! What the app's UI and core share (see AGENTS.md, "How the crates are
//! split"): the settings and a layout, as types, with reading them from
//! their text and writing a layout back; a keymap's rows; and what is
//! told by a name alone (an archive's, a new name for one taken), and
//! the folders and drives a places pane lists.
//!
//! Nothing here reads a file: the core finds the text and hands it in.

pub mod apps;
pub mod archive_names;
pub mod archives;
pub mod change;
pub mod compress;
pub mod drives;
pub mod extract;
pub mod keymap;
pub mod layout;
pub mod new_names;
pub mod picking;
pub mod places;
pub mod settings;
pub mod shells;
pub mod undo;
pub mod work;

/// The program that opens a file with the desktop's application for it.
pub const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// Whether an icon of this name can be drawn. Only a UI knows the icons, so
/// whoever reads a config or layout file passes this in.
pub type IsIcon = fn(&str) -> bool;

/// `name`, given as the key `at` of a config or layout file, checked to be
/// one of Lucide's icons.
pub fn check_icon(name: &str, at: &str, is_icon: IsIcon) -> Result<(), String> {
    if is_icon(name) {
        return Ok(());
    }
    Err(format!(
        "`{at}`: {name:?} is not one of Lucide's icons (lucide.dev/icons names them, as \
         \"square-terminal\")"
    ))
}

/// The icons the tests name, standing in for a UI's.
#[cfg(test)]
pub(crate) fn test_icons(name: &str) -> bool {
    matches!(name, "app-window" | "bot" | "folder" | "square-terminal")
}
