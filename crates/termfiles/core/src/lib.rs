//! The app's work (see AGENTS.md, "How the crates are split"): reading the
//! config file and layout files, finding applications and their icons,
//! opening a file, starting a shell, the socket `termfiles msg` talks to,
//! the file manager service, writing out what a file chooser chose, the
//! folders and drives a places pane lists, mounting archives, and making and
//! extracting them.

pub mod apps;
pub mod archives;
pub mod bsdtar;
pub mod change;
pub mod compress;
pub mod drives;
pub mod extract;
pub mod file_manager;
pub mod icons;
pub mod ipc;
pub mod layout;
pub mod mime;
pub mod opener;
pub mod outputs;
pub mod picking;
pub mod places;
pub mod settings;
pub mod shells;
pub mod undo;
pub mod work;

pub use work::Core;

#[cfg(test)]
mod scratch;
#[cfg(test)]
mod test_programs;

/// The icons the tests name, standing in for a UI's.
#[cfg(test)]
pub(crate) fn test_icons(name: &str) -> bool {
    matches!(name, "app-window" | "bot" | "folder" | "square-terminal")
}
