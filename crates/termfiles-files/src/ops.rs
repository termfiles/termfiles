//! What a file pane does to the files themselves, besides moving and
//! copying them (see [`mod@crate::transfer`]): moving them to the trash,
//! deleting them for good, renaming one, and making a file or a directory.
//!
//! As with a transfer, nothing is ever written over: a name taken refuses
//! the whole operation, and the error says why.
//!
//! The trash is the freedesktop.org one, so a file manager that knows it
//! (Dolphin, Files) shows what went there and can put it back: the home
//! trash for a file on the same filesystem as it, and that filesystem's own
//! `.Trash-$UID` at its top otherwise, as the spec has it.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Move each of `paths` to the trash. Each goes on its own: one that cannot
/// stops there, with those before it trashed.
pub fn trash(paths: &[PathBuf]) -> Result<(), String> {
    let home_trash = home_trash().ok_or("there is no home directory to keep a trash in")?;
    for path in paths {
        trash_one(path, &home_trash)
            .map_err(|err| format!("cannot move {} to the trash: {err}", path.display()))?;
    }
    Ok(())
}

/// Delete each of `paths`, a directory with everything in it. There is no
/// getting them back.
pub fn delete_for_good(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        let gone = match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
            Ok(_) => fs::remove_file(path),
            Err(err) => Err(err),
        };
        gone.map_err(|err| format!("cannot delete {}: {err}", path.display()))?;
    }
    Ok(())
}

/// Rename `path` to `name` in the same directory, if that name is free.
/// Returns where it is now.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let name = checked_name(name)?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} cannot be renamed", path.display()))?;
    let to = parent.join(name);
    if to == path {
        return Ok(to);
    }
    if to.symlink_metadata().is_ok() {
        return Err(format!(
            "{} already has {name}; nothing was renamed",
            parent.display()
        ));
    }
    fs::rename(path, &to).map_err(|err| format!("cannot rename {}: {err}", path.display()))?;
    Ok(to)
}

/// Make `name` in `dir`: a directory when it ends in `/`, else an empty
/// file. A name with `/` inside makes the directories on the way too
/// (`src/new.rs`). Returns the first thing made directly in `dir`, for the
/// cursor to go to.
pub fn create(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let as_dir = name.ends_with('/');
    let name = name.trim_end_matches('/');
    if name.is_empty() || name.starts_with('/') || name.split('/').any(|part| part == "..") {
        return Err(format!("“{name}” is not a name to make"));
    }
    let path = dir.join(name);
    if path.symlink_metadata().is_ok() {
        return Err(format!(
            "{} already has {name}; nothing was made",
            dir.display()
        ));
    }
    let made = if as_dir {
        fs::create_dir_all(&path)
    } else {
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::File::create_new(&path).map(drop))
    };
    made.map_err(|err| format!("cannot make {name}: {err}"))?;
    let first = name.split('/').next().unwrap_or(name);
    Ok(dir.join(first))
}

/// A name for something in a directory: not empty, no `/`, not `.` or
/// `..`.
fn checked_name(name: &str) -> Result<&str, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(format!("“{name}” is not a name"));
    }
    Ok(name)
}

thread_local! {
    /// The home trash for this thread, if not the user's: see
    /// [`use_trash_on_this_thread`].
    static THREAD_TRASH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Keep what this thread trashes in `trash` rather than the user's home
/// trash, or with `None` go back to it: for a test, which must not fill the
/// user's trash. (A gpui test runs its background work on its own thread.)
#[doc(hidden)]
pub fn use_trash_on_this_thread(trash: Option<PathBuf>) {
    THREAD_TRASH.with(|cell| *cell.borrow_mut() = trash);
}

/// `$XDG_DATA_HOME/Trash`, `~/.local/share/Trash` by default.
fn home_trash() -> Option<PathBuf> {
    if let Some(trash) = THREAD_TRASH.with(|cell| cell.borrow().clone()) {
        return Some(trash);
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| crate::fs::home_dir().map(|home| home.join(".local/share")))?;
    Some(data.join("Trash"))
}

/// Move `path` to the trash on its filesystem.
fn trash_one(path: &Path, home_trash: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    let meta = path.symlink_metadata()?;
    let trash = match trash_dir_device(home_trash) {
        Some(device) if device == meta.dev() => home_trash.to_path_buf(),
        _ => top_trash(&path, meta.dev())?,
    };
    let files = trash.join("files");
    let info = trash.join("info");
    for dir in [&trash, &files, &info] {
        if !dir.is_dir() {
            fs::create_dir_all(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("it has no name"))?
        .to_string_lossy()
        .into_owned();
    // Claim a name in the trash by making its info file, which only one
    // can: the same name trashed twice is `name`, then `name.2`, and on.
    let record = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(&path),
        local_time_now()
    );
    for n in 1.. {
        let stored = if n == 1 {
            name.clone()
        } else {
            format!("{name}.{n}")
        };
        let info_file = info.join(format!("{stored}.trashinfo"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_file)
        {
            Ok(mut file) => {
                use std::io::Write as _;
                file.write_all(record.as_bytes())?;
                if files.join(&stored).symlink_metadata().is_ok() {
                    // A file left without its info: not this one's place.
                    let _ = fs::remove_file(&info_file);
                    continue;
                }
                return fs::rename(&path, files.join(&stored)).inspect_err(|_| {
                    let _ = fs::remove_file(&info_file);
                });
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    unreachable!("a name is found before the numbers run out")
}

/// The device the home trash is on: the trash itself if it is there yet,
/// else the nearest directory above it that is.
fn trash_dir_device(trash: &Path) -> Option<u64> {
    trash
        .ancestors()
        .find_map(|dir| dir.metadata().ok())
        .map(|meta| meta.dev())
}

/// `$topdir/.Trash-$UID` for the filesystem `path` (on `device`) is on:
/// `$topdir` the highest directory above it on that device.
fn top_trash(path: &Path, device: u64) -> io::Result<PathBuf> {
    let mut top = path.parent().unwrap_or(path).to_path_buf();
    while let Some(parent) = top.parent() {
        match parent.metadata() {
            Ok(meta) if meta.dev() == device => top = parent.to_path_buf(),
            _ => break,
        }
    }
    // SAFETY: getuid cannot fail and touches nothing.
    let uid = unsafe { libc::getuid() };
    Ok(top.join(format!(".Trash-{uid}")))
}

/// `path` as a trash info file writes it: each byte outside the unreserved
/// set and `/` as `%XX`.
fn percent_encode(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut out = String::new();
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The time now, local, as `YYYY-MM-DDThh:mm:ss`.
fn local_time_now() -> String {
    // SAFETY: `time` with a null pointer only returns the time; `localtime_r`
    // fills the `tm` given it, which is plain data.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::scratch::TempDir;

    #[test]
    fn a_trashed_file_goes_with_its_info_and_a_second_of_its_name_numbered() {
        let dir = TempDir::new("ops-trash");
        let trash = dir.join("Trash");
        for round in ["first", "second"] {
            fs::write(dir.join("a note"), round).unwrap();
            trash_one(&dir.join("a note"), &trash).unwrap();
            assert!(!dir.join("a note").exists());
        }
        assert_eq!(
            fs::read_to_string(trash.join("files/a note")).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(trash.join("files/a note.2")).unwrap(),
            "second"
        );
        let info = fs::read_to_string(trash.join("info/a note.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="), "{info}");
        assert!(info.contains("a%20note\n"), "{info}");
        assert!(info.contains("\nDeletionDate=20"), "{info}");
        let mode = fs::metadata(trash.join("files"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn deleting_for_good_takes_a_directory_with_everything_in_it() {
        let dir = TempDir::new("ops-delete");
        fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        fs::write(dir.join("sub/deeper/file"), "").unwrap();
        fs::write(dir.join("file"), "").unwrap();
        delete_for_good(&[dir.join("sub"), dir.join("file")]).unwrap();
        assert!(!dir.join("sub").exists());
        assert!(!dir.join("file").exists());
        assert!(delete_for_good(&[dir.join("gone")]).is_err());
    }

    #[test]
    fn a_rename_takes_only_a_free_name() {
        let dir = TempDir::new("ops-rename");
        fs::write(dir.join("old"), "x").unwrap();
        fs::write(dir.join("taken"), "y").unwrap();
        let err = rename(&dir.join("old"), "taken").unwrap_err();
        assert!(err.contains("already has taken"), "{err}");
        assert!(rename(&dir.join("old"), "a/b").is_err());
        assert!(rename(&dir.join("old"), "..").is_err());
        assert_eq!(rename(&dir.join("old"), "new").unwrap(), dir.join("new"));
        assert_eq!(fs::read_to_string(dir.join("new")).unwrap(), "x");
    }

    #[test]
    fn creating_makes_a_file_or_with_a_slash_a_directory() {
        let dir = TempDir::new("ops-create");
        assert_eq!(create(&dir, "note.txt").unwrap(), dir.join("note.txt"));
        assert!(dir.join("note.txt").is_file());
        assert_eq!(create(&dir, "folder/").unwrap(), dir.join("folder"));
        assert!(dir.join("folder").is_dir());
        assert_eq!(create(&dir, "src/lib.rs").unwrap(), dir.join("src"));
        assert!(dir.join("src/lib.rs").is_file());
        let err = create(&dir, "note.txt").unwrap_err();
        assert!(err.contains("already has note.txt"), "{err}");
        assert!(create(&dir, "../out").is_err());
        assert!(create(&dir, "/").is_err());
    }

    #[test]
    fn a_path_is_percent_encoded_as_trash_info_has_it() {
        assert_eq!(
            percent_encode(Path::new("/home/me/日記 2.txt")),
            "/home/me/%E6%97%A5%E8%A8%98%202.txt"
        );
    }
}
