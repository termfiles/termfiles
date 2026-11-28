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
    transfer_each(&destinations(paths, into, how)?, how)
}

/// Where each of `paths` lands, moved or copied into `into` with its name:
/// a pair of where it is and where it goes. One dropped back on itself, or
/// moved to where it is already, is left out, as there is nothing to do.
pub fn destinations(
    paths: &[PathBuf],
    into: &Path,
    how: Transfer,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut pairs = Vec::new();
    for path in paths {
        let Some(name) = path.file_name() else {
            return Err(format!("{} has no name to keep", path.display()));
        };
        if path == into || (how == Transfer::Move && path.parent() == Some(into)) {
            continue;
        }
        pairs.push((path.clone(), into.join(name)));
    }
    Ok(pairs)
}

/// Move or copy each pair's first to its second, as [`transfer`] does,
/// whatever the names: checked first, nothing written over.
pub fn transfer_each(pairs: &[(PathBuf, PathBuf)], how: Transfer) -> Result<(), String> {
    for (from, to) in pairs {
        if to != from && to.starts_with(from) {
            return Err(format!("{} cannot go inside itself", from.display()));
        }
        if to.symlink_metadata().is_ok() {
            return Err(format!(
                "{} already has {}; nothing was {}",
                to.parent().unwrap_or(Path::new("/")).display(),
                to.file_name().unwrap_or_default().to_string_lossy(),
                match how {
                    Transfer::Move => "moved",
                    Transfer::Copy => "copied",
                }
            ));
        }
    }
    for (from, to) in pairs {
        let done = match how {
            Transfer::Move => move_path(from, to),
            Transfer::Copy => copy_path(from, to),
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

    use crate::scratch::TempDir;

    /// A scratch directory with `a` and `b` in it.
    fn scratch(name: &str) -> TempDir {
        let dir = TempDir::new(&format!("transfer-{name}"));
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        dir
    }

    #[test]
    fn a_file_moves_into_a_directory() {
        let dir = scratch("move");
        fs::write(dir.join("a/note"), "hi").unwrap();
        transfer(&[dir.join("a/note")], &dir.join("b"), Transfer::Move).unwrap();
        assert!(!dir.join("a/note").exists());
        assert_eq!(fs::read_to_string(dir.join("b/note")).unwrap(), "hi");
    }

    #[test]
    fn a_directory_is_copied_with_what_is_in_it() {
        let dir = scratch("copy");
        fs::create_dir_all(dir.join("a/sub/deeper")).unwrap();
        fs::write(dir.join("a/sub/deeper/file"), "x").unwrap();
        std::os::unix::fs::symlink("deeper/file", dir.join("a/sub/link")).unwrap();
        transfer(&[dir.join("a/sub")], &dir.join("b"), Transfer::Copy).unwrap();
        assert!(dir.join("a/sub/deeper/file").exists(), "the original stays");
        assert_eq!(
            fs::read_to_string(dir.join("b/sub/deeper/file")).unwrap(),
            "x"
        );
        assert_eq!(
            fs::read_link(dir.join("b/sub/link")).unwrap(),
            PathBuf::from("deeper/file"),
            "a link is copied as a link"
        );
    }

    #[test]
    fn a_taken_name_stops_everything() {
        let dir = scratch("taken");
        fs::write(dir.join("a/one"), "1").unwrap();
        fs::write(dir.join("a/two"), "new").unwrap();
        fs::write(dir.join("b/two"), "old").unwrap();
        let err = transfer(
            &[dir.join("a/one"), dir.join("a/two")],
            &dir.join("b"),
            Transfer::Move,
        )
        .unwrap_err();
        assert!(err.contains("already has two"), "{err}");
        assert!(dir.join("a/one").exists(), "nothing was moved");
        assert_eq!(fs::read_to_string(dir.join("b/two")).unwrap(), "old");
    }

    #[test]
    fn a_directory_cannot_go_inside_itself() {
        let dir = scratch("itself");
        fs::create_dir_all(dir.join("a/inner")).unwrap();
        let err = transfer(&[dir.join("a")], &dir.join("a/inner"), Transfer::Move).unwrap_err();
        assert!(err.contains("inside itself"), "{err}");
        assert!(dir.join("a/inner").exists());
    }

    #[test]
    fn moving_to_where_it_is_or_onto_itself_does_nothing() {
        let dir = scratch("noop");
        fs::write(dir.join("a/file"), "").unwrap();
        transfer(&[dir.join("a/file")], &dir.join("a"), Transfer::Move).unwrap();
        transfer(&[dir.join("b")], &dir.join("b"), Transfer::Copy).unwrap();
        assert!(dir.join("a/file").exists());
        assert!(!dir.join("b/b").exists());
    }

    #[test]
    fn a_copy_into_its_own_directory_finds_its_name_taken() {
        let dir = scratch("selfcopy");
        fs::write(dir.join("a/file"), "").unwrap();
        let err = transfer(&[dir.join("a/file")], &dir.join("a"), Transfer::Copy).unwrap_err();
        assert!(err.contains("nothing was copied"), "{err}");
    }
}
