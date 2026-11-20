//! Moving and copying files into a directory, as a drop onto a file pane
//! does.
//!
//! Nothing is ever written over: when a name is taken in the directory, or
//! a directory would go inside itself, nothing at all is done, and the
//! error says why. A file already in the directory, moved there, stays as
//! it is.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What a transfer does with the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// Take them out of where they are. Across filesystems they are copied,
    /// then the originals removed.
    Move,
    /// Leave them where they are, and put a copy in the directory.
    Copy,
}

/// Move or copy each of `paths` into the directory `into`, keeping its
/// name. Checked first and then done: a refusal touches nothing, while an
/// error halfway (a full disk, a file that cannot be read) stops there,
/// with what was done before it kept.
pub fn transfer(paths: &[PathBuf], into: &Path, how: Transfer) -> Result<(), String> {
    let mut work = Vec::new();
    for path in paths {
        let Some(name) = path.file_name() else {
            return Err(format!("{} has no name to keep", path.display()));
        };
        // A pane dropped back on itself, or a file moved to where it is.
        if path == into || (how == Transfer::Move && path.parent() == Some(into)) {
            continue;
        }
        if into.starts_with(path) {
            return Err(format!("{} cannot go inside itself", path.display()));
        }
        let to = into.join(name);
        if to.symlink_metadata().is_ok() {
            return Err(format!(
                "{} already has {}; nothing was {}",
                into.display(),
                name.to_string_lossy(),
                match how {
                    Transfer::Move => "moved",
                    Transfer::Copy => "copied",
                }
            ));
        }
        work.push((path, to));
    }
    for (from, to) in work {
        let done = match how {
            Transfer::Move => move_path(from, &to),
            Transfer::Copy => copy_path(from, &to),
        };
        done.map_err(|err| format!("{} → {}: {err}", from.display(), to.display()))?;
    }
    Ok(())
}

/// Rename `from` to `to`; on another filesystem, where a rename cannot
/// reach, copy it and remove the original.
fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            copy_path(from, to)?;
            if from.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(from)
            } else {
                fs::remove_file(from)
            }
        }
        done => done,
    }
}

/// Copy `from` to `to`, a directory with everything in it. A symbolic link
/// is copied as a link, not as what it points to.
fn copy_path(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if kind.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory for one test, gone again when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("termfiles-transfer-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("a")).unwrap();
            fs::create_dir_all(dir.join("b")).unwrap();
            Self(dir)
        }

        fn path(&self, rest: &str) -> PathBuf {
            self.0.join(rest)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_moves_into_a_directory() {
        let dir = Scratch::new("move");
        fs::write(dir.path("a/note"), "hi").unwrap();
        transfer(&[dir.path("a/note")], &dir.path("b"), Transfer::Move).unwrap();
        assert!(!dir.path("a/note").exists());
        assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");
    }

    #[test]
    fn a_directory_is_copied_with_what_is_in_it() {
        let dir = Scratch::new("copy");
        fs::create_dir_all(dir.path("a/sub/deeper")).unwrap();
        fs::write(dir.path("a/sub/deeper/file"), "x").unwrap();
        std::os::unix::fs::symlink("deeper/file", dir.path("a/sub/link")).unwrap();
        transfer(&[dir.path("a/sub")], &dir.path("b"), Transfer::Copy).unwrap();
        assert!(dir.path("a/sub/deeper/file").exists(), "the original stays");
        assert_eq!(
            fs::read_to_string(dir.path("b/sub/deeper/file")).unwrap(),
            "x"
        );
        assert_eq!(
            fs::read_link(dir.path("b/sub/link")).unwrap(),
            PathBuf::from("deeper/file"),
            "a link is copied as a link"
        );
    }

    #[test]
    fn a_taken_name_stops_everything() {
        let dir = Scratch::new("taken");
        fs::write(dir.path("a/one"), "1").unwrap();
        fs::write(dir.path("a/two"), "new").unwrap();
        fs::write(dir.path("b/two"), "old").unwrap();
        let err = transfer(
            &[dir.path("a/one"), dir.path("a/two")],
            &dir.path("b"),
            Transfer::Move,
        )
        .unwrap_err();
        assert!(err.contains("already has two"), "{err}");
        assert!(dir.path("a/one").exists(), "nothing was moved");
        assert_eq!(fs::read_to_string(dir.path("b/two")).unwrap(), "old");
    }

    #[test]
    fn a_directory_cannot_go_inside_itself() {
        let dir = Scratch::new("itself");
        fs::create_dir_all(dir.path("a/inner")).unwrap();
        let err = transfer(&[dir.path("a")], &dir.path("a/inner"), Transfer::Move).unwrap_err();
        assert!(err.contains("inside itself"), "{err}");
        assert!(dir.path("a/inner").exists());
    }

    #[test]
    fn moving_to_where_it_is_or_onto_itself_does_nothing() {
        let dir = Scratch::new("noop");
        fs::write(dir.path("a/file"), "").unwrap();
        transfer(&[dir.path("a/file")], &dir.path("a"), Transfer::Move).unwrap();
        transfer(&[dir.path("b")], &dir.path("b"), Transfer::Copy).unwrap();
        assert!(dir.path("a/file").exists());
        assert!(!dir.path("b/b").exists());
    }

    #[test]
    fn a_copy_into_its_own_directory_finds_its_name_taken() {
        let dir = Scratch::new("selfcopy");
        fs::write(dir.path("a/file"), "").unwrap();
        let err = transfer(&[dir.path("a/file")], &dir.path("a"), Transfer::Copy).unwrap_err();
        assert!(err.contains("nothing was copied"), "{err}");
    }
}
