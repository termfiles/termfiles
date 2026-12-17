//! The user's home, as a path is written from it (`~/notes`).
//!
//! The home itself is given: a protocol reads nothing of the process, so
//! the core and the UI read `HOME` (their `home_dir`) and hand it here.
//! `None` is a process with no `HOME`.

use std::path::{Path, PathBuf};

/// `input`, a path as a person writes it, with a leading `~` made `home`.
/// With no home, `~` is left as it is.
pub fn expand_user_path(input: &str, home: Option<&Path>) -> PathBuf {
    match (input.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        (None, Some(home)) if input == "~" => home.to_path_buf(),
        _ => PathBuf::from(input),
    }
}

/// Where a pane starts when nothing says where: the home, or with none, `/`.
pub fn home_or_root(home: Option<&Path>) -> PathBuf {
    home.map_or_else(|| PathBuf::from("/"), Path::to_path_buf)
}

/// `dir` as a person reads it and a layout writes it: under `home`, from
/// `~`.
pub fn home_relative(dir: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| dir.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilde_is_the_home_given() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(expand_user_path("~", home), PathBuf::from("/home/me"));
        assert_eq!(
            expand_user_path("~/notes", home),
            PathBuf::from("/home/me/notes")
        );
        assert_eq!(expand_user_path("/etc", home), PathBuf::from("/etc"));
        assert_eq!(expand_user_path("~other", home), PathBuf::from("~other"));
    }

    #[test]
    fn with_no_home_a_tilde_stays() {
        assert_eq!(expand_user_path("~/notes", None), PathBuf::from("~/notes"));
        assert_eq!(home_or_root(None), PathBuf::from("/"));
        assert_eq!(home_relative(Path::new("/srv"), None), "/srv");
    }

    #[test]
    fn a_dir_under_the_home_is_written_from_a_tilde() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(home_relative(Path::new("/home/me"), home), "~");
        assert_eq!(home_relative(Path::new("/home/me/src"), home), "~/src");
        assert_eq!(home_relative(Path::new("/home/meow"), home), "/home/meow");
    }
}
