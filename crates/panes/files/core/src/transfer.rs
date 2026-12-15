//! Moving and copying files into a directory, as a drop onto a file pane
//! does.
//!
//! Nothing is ever written over: when a name is taken in the directory, or
//! a directory would go inside itself, nothing at all is done, and the
//! error says why. A file already in the directory, moved there, stays as
//! it is.

use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

pub use termfiles_files_protocol::{Transfer, destinations};

/// The pairs moved or copied, and why it stopped, if it did.
pub type Transferred = (Vec<(PathBuf, PathBuf)>, Result<(), String>);

/// Move or copy each pair's first to its second, whatever the names.
/// Checked first and then done: a refusal touches nothing, while an error
/// halfway (a full disk, a file that cannot be read) stops there, with
/// what was done before it kept, and nothing of the one that failed.
pub fn transfer_each(pairs: &[(PathBuf, PathBuf)], how: Transfer) -> Transferred {
    if let Err(why) = check(pairs, how) {
        return (Vec::new(), Err(why));
    }
    for (n, (from, to)) in pairs.iter().enumerate() {
        let done = match how {
            Transfer::Move => move_path(from, to),
            Transfer::Copy => copy_path(from, to),
        };
        if let Err(err) = done {
            let why = format!("{} → {}: {err}", from.display(), to.display());
            return (pairs[..n].to_vec(), Err(why));
        }
    }
    (pairs.to_vec(), Ok(()))
}

/// Whether each of `pairs` can go, or why not.
fn check(pairs: &[(PathBuf, PathBuf)], how: Transfer) -> Result<(), String> {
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
    Ok(())
}

/// Rename `from` to `to`, if nothing is at `to`: an `AlreadyExists` error
/// otherwise. Looked at and done as one, so that what comes there meanwhile is
/// not written over; but one after the other where the filesystem cannot do
/// that (FUSE ones may not).
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        done => done.map_err(io::Error::from),
    }
}

/// Move `from` to `to`, nothing written over: a rename, or on another
/// filesystem, where a rename cannot reach, a copy, and the original
/// removed.
pub fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match rename_new(from, to) {
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            copy_path(from, to)?;
            if from.symlink_metadata()?.is_dir() {
                // It may be gone in part: the copy is the whole one.
                return fs::remove_dir_all(from).map_err(|err| {
                    io::Error::other(format!("copied, but the original is still there: {err}"))
                });
            }
            fs::remove_file(from).inspect_err(|_| {
                let _ = fs::remove_file(to);
            })
        }
        done => done,
    }
}

/// Copy `from` to `to`, a directory with everything in it, nothing written
/// over. A symbolic link is copied as a link, not as what it points to. A
/// failure takes away what it made.
fn copy_path(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if kind.is_dir() {
        fs::create_dir(to)?;
        let copied = fs::read_dir(from).and_then(|entries| {
            for entry in entries {
                let entry = entry?;
                copy_path(&entry.path(), &to.join(entry.file_name()))?;
            }
            Ok(())
        });
        copied.inspect_err(|_| {
            let _ = fs::remove_dir_all(to);
        })
    } else if kind.is_file() {
        copy_file(from, to)
    } else {
        // Opening a named pipe would wait for whoever writes to it.
        Err(io::Error::other("it is not a file that can be copied"))
    }
}

/// Copy the file `from` to `to`, with its permissions: as `fs::copy` does,
/// which would write over what is there.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut read = fs::File::open(from)?;
    let permissions = read.metadata()?.permissions();
    // Nobody else's to read until it has the permissions of the original.
    let mut write = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    let copied = io::copy(&mut read, &mut write).and_then(|_| write.set_permissions(permissions));
    copied.inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::scratch::TempDir;

    /// Move or copy each of `paths` into `into`, as a drop there does.
    fn transfer(paths: &[PathBuf], into: &Path, how: Transfer) -> Result<(), String> {
        transfer_each(&destinations(paths, into, how)?, how).1
    }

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

    /// A copy that fails leaves nothing of the one it failed on, and says
    /// which were done.
    #[test]
    fn a_failure_leaves_nothing_half_copied() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("halfway");
        fs::write(dir.join("a/one"), "1").unwrap();
        fs::set_permissions(dir.join("a/one"), fs::Permissions::from_mode(0o750)).unwrap();
        fs::create_dir(dir.join("a/two")).unwrap();
        fs::write(dir.join("a/two/file"), "2").unwrap();
        std::os::unix::net::UnixListener::bind(dir.join("a/two/socket")).unwrap();
        let pairs: Vec<_> = ["one", "two"]
            .map(|name| (dir.join("a").join(name), dir.join("b").join(name)))
            .into();
        let (done, outcome) = transfer_each(&pairs, Transfer::Copy);
        assert!(outcome.unwrap_err().contains("two"));
        assert_eq!(done, pairs[..1]);
        let mode = fs::metadata(dir.join("b/one"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o750, "with its permissions");
        assert!(!dir.join("b/two").exists());
    }

    #[test]
    fn a_rename_and_a_copy_write_over_nothing() {
        let dir = scratch("over");
        fs::write(dir.join("a/new"), "new").unwrap();
        fs::write(dir.join("b/old"), "old").unwrap();
        // What a plain rename would replace: an empty directory.
        fs::create_dir(dir.join("a/full")).unwrap();
        fs::create_dir(dir.join("b/empty")).unwrap();
        let taken = |done: io::Result<()>| done.unwrap_err().kind() == io::ErrorKind::AlreadyExists;
        assert!(taken(rename_new(&dir.join("a/new"), &dir.join("b/old"))));
        assert!(taken(rename_new(&dir.join("a/full"), &dir.join("b/empty"))));
        assert!(taken(copy_path(&dir.join("a/new"), &dir.join("b/old"))));
        assert_eq!(fs::read_to_string(dir.join("b/old")).unwrap(), "old");
        assert!(dir.join("a/new").exists() && dir.join("a/full").exists());
    }
}
