//! What a pick of many has added to be chosen (`termfiles pick
//! --multiple`): each path once, in the order it was added.

use std::path::{Path, PathBuf};

pub use termfiles_chosen_protocol::{Command, State};

/// The paths added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Added {
    paths: Vec<PathBuf>,
}

impl Added {
    /// The paths, in the order they were added.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// Add those of `now` not added yet.
    pub fn add(&mut self, now: Vec<PathBuf>) {
        self.paths = self.with(now);
    }

    /// What was added, then those of `now` not in it.
    pub fn with(&self, now: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut paths = self.paths.clone();
        for path in now {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// Take `path` back.
    pub fn remove(&mut self, path: &Path) {
        self.paths.retain(|added| added != path);
    }

    /// Take everything back.
    pub fn clear(&mut self) {
        self.paths.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_path_is_added_once_in_the_order_it_came() {
        let mut added = Added::default();
        added.add(vec!["/a".into(), "/b".into()]);
        added.add(vec!["/b".into(), "/c".into()]);
        assert_eq!(
            added.paths(),
            [PathBuf::from("/a"), "/b".into(), "/c".into()]
        );
        added.remove(Path::new("/b"));
        assert_eq!(added.paths(), [PathBuf::from("/a"), "/c".into()]);
        added.clear();
        assert!(added.is_empty());
    }
}
