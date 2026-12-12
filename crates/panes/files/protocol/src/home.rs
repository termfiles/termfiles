//! The user's home, as a path is written from it (`~/notes`).

use std::path::PathBuf;

/// The user's home, by `HOME`.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// `input`, a path as a person writes it, with a leading `~` made the
/// home.
pub fn expand_user_path(input: &str) -> PathBuf {
    if let Some(rest) = input.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    } else if input == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    PathBuf::from(input)
}
