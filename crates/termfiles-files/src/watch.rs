//! Watching a directory for changes, so a listing can follow what happens
//! to it on disk: a file made in a terminal, a download landing, a move by
//! a drop.
//!
//! Only the directory's own entries are watched, not what is below them:
//! a listing shows one level, and watching a whole tree costs a watch per
//! directory in it.

use std::path::Path;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

/// A watch on one directory, kept for as long as the value lives.
pub struct DirWatcher {
    _watcher: RecommendedWatcher,
}

impl DirWatcher {
    /// Watch `dir`, calling `changed` whenever something in it changes: an
    /// entry made, removed, renamed, or written to, or the directory itself
    /// going.
    ///
    /// `changed` is called on the watcher's own thread, once per change, so
    /// a large copy calls it many times in a row; the caller gathers them.
    /// Reading the directory is not a change, or each read of a listing
    /// would ask for another.
    pub fn new(dir: &Path, changed: impl Fn() + Send + 'static) -> Result<Self, String> {
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                match event {
                    Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
                    Ok(_) => changed(),
                    // Events lost (the kernel's queue overflowed): what changed is
                    // unknown, so read it all again.
                    Err(err) => {
                        log::debug!("watching a directory: {err}");
                        changed();
                    }
                }
            })
            .map_err(|err| format!("cannot watch {}: {err}", dir.display()))?;
        watcher
            .watch(dir, RecursiveMode::NonRecursive)
            .map_err(|err| format!("cannot watch {}: {err}", dir.display()))?;
        Ok(Self { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Duration;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termfiles-watch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        dir
    }

    fn watch(dir: &Path) -> (DirWatcher, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        let watcher = DirWatcher::new(dir, move || {
            let _ = tx.send(());
        })
        .unwrap();
        (watcher, rx)
    }

    #[test]
    fn a_new_file_is_a_change() {
        let dir = scratch("new");
        let (_watcher, rx) = watch(&dir);
        fs::write(dir.join("file"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_the_directory_or_what_is_below_it_is_not() {
        let dir = scratch("quiet");
        let (_watcher, rx) = watch(&dir);
        crate::read_listing(&dir).unwrap();
        fs::write(dir.join("sub/deeper"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
