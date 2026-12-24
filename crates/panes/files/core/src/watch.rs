//! Watching directories for changes, so a listing can follow what happens
//! to it on disk: a file made in a terminal, a download landing, a move by
//! a drop.
//!
//! Only a directory's own entries are watched, not what is below them:
//! a listing shows one level, and watching a whole tree costs a watch per
//! directory in it.

use std::collections::BTreeSet;
use std::path::PathBuf;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

/// A watch on the directories a pane shows, kept for as long as the value lives:
/// one for them all, since each takes a thread, and a user may only have so many
/// (`fs.inotify.max_user_instances`).
pub struct DirWatcher {
    watcher: RecommendedWatcher,
    /// Those it was last told to watch, even if it cannot.
    dirs: BTreeSet<PathBuf>,
}

impl DirWatcher {
    /// Watch nothing yet, calling `changed` whenever something in a directory
    /// watched changes: an entry made, removed, renamed, or written to, or the
    /// directory itself going. It is told the paths that changed, or none where
    /// what changed is unknown.
    ///
    /// `changed` is called on the watcher's own thread, once per change, so
    /// a large copy calls it many times in a row; the caller gathers them.
    /// Reading a directory is not a change, or each read of a listing
    /// would ask for another.
    pub fn new(changed: impl Fn(Vec<PathBuf>) + Send + 'static) -> Result<Self, String> {
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            match event {
                Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
                Ok(event) => changed(event.paths),
                // Events lost (the kernel's queue overflowed): what changed is
                // unknown, so read it all again.
                Err(err) => {
                    log::debug!("watching a directory: {err}");
                    changed(Vec::new());
                }
            }
        })
        .map_err(|err| format!("cannot watch directories: {err}"))?;
        Ok(Self {
            watcher,
            dirs: BTreeSet::new(),
        })
    }

    /// Watch `dirs`, and no others. One that cannot be watched is logged, once,
    /// and not followed.
    pub fn watch(&mut self, dirs: BTreeSet<PathBuf>) {
        for gone in self.dirs.difference(&dirs) {
            // It may never have been watched, or be gone from the disk.
            let _ = self.watcher.unwatch(gone);
        }
        for new in dirs.difference(&self.dirs) {
            if let Err(err) = self.watcher.watch(new, RecursiveMode::NonRecursive) {
                let dir = new.display();
                log::warn!("cannot watch {dir}: {err}; its listing will not follow changes");
            }
        }
        self.dirs = dirs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    use crate::scratch::TempDir;

    /// A scratch directory with `sub` in it.
    fn scratch(name: &str) -> TempDir {
        let dir = TempDir::new(&format!("watch-{name}"));
        fs::create_dir_all(dir.join("sub")).unwrap();
        dir
    }

    fn watch(dirs: &[&Path]) -> (DirWatcher, mpsc::Receiver<Vec<PathBuf>>) {
        let (tx, rx) = mpsc::channel();
        let mut watcher = DirWatcher::new(move |paths| {
            let _ = tx.send(paths);
        })
        .unwrap();
        watcher.watch(dirs.iter().map(|dir| dir.to_path_buf()).collect());
        (watcher, rx)
    }

    #[test]
    fn a_new_file_is_a_change_and_is_named() {
        let dir = scratch("new");
        let sub = dir.join("sub");
        let (_watcher, rx) = watch(&[&dir, &sub]);
        for path in [dir.join("file"), sub.join("deeper")] {
            fs::write(&path, "x").unwrap();
            let told = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(told, [path]);
            while rx.recv_timeout(Duration::from_millis(100)).is_ok() {}
        }
    }

    #[test]
    fn reading_the_directory_or_what_is_below_it_is_not() {
        let dir = scratch("quiet");
        let (_watcher, rx) = watch(&[&dir]);
        crate::read_listing(&dir).unwrap();
        fs::write(dir.join("sub/deeper"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn a_directory_no_longer_asked_for_is_not_watched() {
        let dir = scratch("moved");
        let (mut watcher, rx) = watch(&[&dir]);
        watcher.watch(BTreeSet::from([dir.join("sub")]));
        fs::write(dir.join("file"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        fs::write(dir.join("sub/deeper"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
