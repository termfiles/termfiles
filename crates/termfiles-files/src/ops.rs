//! What a file pane does to the files themselves, besides moving and
//! copying them (see [`mod@crate::transfer`]): moving them to the trash,
//! deleting them permanently, renaming one, and making a file or a directory.
//!
//! As with a transfer, nothing is ever written over: a name taken refuses
//! the whole operation, and the error says why.
//!
//! The trash is the freedesktop.org one, so a file manager that knows it
//! (Dolphin, Files) shows what went there and can put it back: the home
//! trash for a file on the same mount as it, and that mount's own
//! `.Trash-$UID` at its top otherwise, as the spec has it.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Where a file went in the trash, to put it back from (see [`restore`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Where it was.
    pub from: PathBuf,
    /// Where it is now, in a trash's `files`.
    pub stored: PathBuf,
    /// Its `.trashinfo`, which goes when it is put back.
    pub info: PathBuf,
}

/// Move each of `paths` to the trash, saying where each went. Each goes on
/// its own: one that cannot stops there, with those before it trashed.
pub fn trash(paths: &[PathBuf]) -> Result<Vec<Trashed>, String> {
    let home_trash = home_trash().ok_or("there is no home directory to keep a trash in")?;
    paths
        .iter()
        .map(|path| {
            trash_one(path, &home_trash)
                .map_err(|err| format!("cannot move {} to the trash: {err}", path.display()))
        })
        .collect()
}

/// Put each of `trashed` back where it was, if it is still in the trash and
/// its place is free: all are checked before any goes, so it is all or
/// nothing unless a move itself fails.
pub fn restore(trashed: &[Trashed]) -> Result<(), String> {
    for item in trashed {
        if item.stored.symlink_metadata().is_err() {
            return Err(format!("{} is no longer in the trash", item.from.display()));
        }
        if item.from.symlink_metadata().is_ok() {
            return Err(format!(
                "{} is there again; nothing was put back",
                item.from.display()
            ));
        }
    }
    for item in trashed {
        fs::rename(&item.stored, &item.from)
            .map_err(|err| format!("cannot put {} back: {err}", item.from.display()))?;
        let _ = fs::remove_file(&item.info);
    }
    Ok(())
}

/// Delete each of `paths`, a directory with everything in it. There is no
/// getting them back.
pub fn delete_permanently(paths: &[PathBuf]) -> Result<(), String> {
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
    if !is_makeable(name) {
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

/// Whether `name` is a name for something in a directory: not empty, no
/// `/`, not `.` or `..`.
pub fn is_name(name: &str) -> bool {
    !(name.is_empty() || name == "." || name == ".." || name.contains('/'))
}

/// Whether [`create`] can make `path` (its `/` at the end taken off) in a
/// directory: not empty, inside it, and not going up out of it.
pub fn is_makeable(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('/') && !path.split('/').any(|part| part == "..")
}

/// `name`, if it [`is_name`].
fn checked_name(name: &str) -> Result<&str, String> {
    if !is_name(name) {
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
///
/// The home trash takes it only when it is on the same mount as the home
/// trash, not just the same device: a bind mount (for example, `/tmp` of the disk home
/// is on) shares the device, but a rename across it still fails with
/// `EXDEV`. If the rename fails that way all the same, the file goes to its
/// mount's own trash.
fn trash_one(path: &Path, home_trash: &Path) -> io::Result<Trashed> {
    let path = std::path::absolute(path)?;
    let meta = path.symlink_metadata()?;
    let mounts = fs::read("/proc/self/mountinfo")
        .ok()
        .map(|text| mount_points(&text));
    let top = || top_trash(&path, meta.dev(), mounts.as_deref());
    let in_home = trash_dir_device(home_trash) == Some(meta.dev())
        && mounts
            .as_deref()
            .is_none_or(|mounts| same_mount(&path, home_trash, mounts));
    if !in_home {
        return trash_into(&path, &top());
    }
    match trash_into(&path, home_trash) {
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => trash_into(&path, &top()),
        done => done,
    }
}

/// Move `path`, absolute, into `trash`, making the trash if it is not there
/// yet.
fn trash_into(path: &Path, trash: &Path) -> io::Result<Trashed> {
    let files = trash.join("files");
    let info = trash.join("info");
    for dir in [trash, &files, &info] {
        if !dir.is_dir() {
            // Private from the start, as the spec asks of a trash.
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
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
        percent_encode(path),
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
                let to = files.join(&stored);
                fs::rename(path, &to).inspect_err(|_| {
                    let _ = fs::remove_file(&info_file);
                })?;
                return Ok(Trashed {
                    from: path.to_path_buf(),
                    stored: to,
                    info: info_file,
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
/// `$topdir` the mount point it is under, out of `mounts`; or, without
/// those, the highest directory above it on that device.
fn top_trash(path: &Path, device: u64, mounts: Option<&[PathBuf]>) -> PathBuf {
    let dir = path.parent().unwrap_or(path);
    let top = match mounts.and_then(|mounts| mount_of(&resolved(dir), mounts)) {
        Some(mount) => mount.to_path_buf(),
        None => {
            let mut top = dir.to_path_buf();
            while let Some(parent) = top.parent() {
                match parent.metadata() {
                    Ok(meta) if meta.dev() == device => top = parent.to_path_buf(),
                    _ => break,
                }
            }
            top
        }
    };
    let uid = rustix::process::getuid().as_raw();
    top.join(format!(".Trash-{uid}"))
}

/// Whether `path` and `home_trash` are under the same one of `mounts`.
/// `path` itself is not followed if it is a link: what moves is the link.
fn same_mount(path: &Path, home_trash: &Path, mounts: &[PathBuf]) -> bool {
    let dir = path.parent().unwrap_or(path);
    mount_of(&resolved(dir), mounts) == mount_of(&resolved(home_trash), mounts)
}

/// The mount point out of `mounts` that `path`, absolute and resolved, is
/// under: the longest that holds it.
fn mount_of<'a>(path: &Path, mounts: &'a [PathBuf]) -> Option<&'a Path> {
    mounts
        .iter()
        .filter(|mount| path.starts_with(mount))
        .max_by_key(|mount| mount.as_os_str().len())
        .map(PathBuf::as_path)
}

/// Where `path` really is, links resolved: the nearest directory at or above
/// it that is there yet, resolved, with the rest as written.
fn resolved(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|dir| {
            let real = dir.canonicalize().ok()?;
            Some(real.join(path.strip_prefix(dir).ok()?))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// The mount points `/proc/self/mountinfo` lists in `text`: the fifth field
/// of each line, its `\NNN` escapes (a space is `\040`) undone.
fn mount_points(text: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    text.split(|&byte| byte == b'\n')
        .filter_map(|line| line.split(|&byte| byte == b' ').nth(4))
        .filter(|field| field.starts_with(b"/"))
        .map(|field| PathBuf::from(std::ffi::OsString::from_vec(unescape_octal(field))))
        .collect()
}

/// `field` with each `\NNN`, three octal digits, made the byte it stands for.
fn unescape_octal(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, after)) = rest.split_first() {
        let code = after
            .get(..3)
            .filter(|digits| byte == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d)))
            .and_then(|digits| {
                let value = digits.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0'));
                u8::try_from(value).ok()
            });
        match code {
            Some(code) => {
                out.push(code);
                rest = &after[3..];
            }
            None => {
                out.push(byte);
                rest = after;
            }
        }
    }
    out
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
    jiff::Zoned::now().strftime("%Y-%m-%dT%H:%M:%S").to_string()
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

    /// What was trashed goes back where it was, its info with it; not
    /// over what has taken its place since, nor when it has left the trash.
    #[test]
    fn a_trashed_file_is_put_back() {
        let dir = TempDir::new("ops-restore");
        let trash = dir.join("Trash");
        fs::write(dir.join("note"), "kept").unwrap();
        let trashed = trash_one(&dir.join("note"), &trash).unwrap();
        assert_eq!(trashed.from, dir.join("note"));
        assert!(trashed.stored.exists() && trashed.info.exists());

        fs::write(dir.join("note"), "new").unwrap();
        assert!(
            restore(std::slice::from_ref(&trashed)).is_err(),
            "its place is taken"
        );
        fs::remove_file(dir.join("note")).unwrap();

        restore(std::slice::from_ref(&trashed)).unwrap();
        assert_eq!(fs::read_to_string(dir.join("note")).unwrap(), "kept");
        assert!(!trashed.stored.exists() && !trashed.info.exists());
        assert!(restore(&[trashed]).is_err(), "no longer in the trash");
    }

    #[test]
    fn deleting_for_good_takes_a_directory_with_everything_in_it() {
        let dir = TempDir::new("ops-delete");
        fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        fs::write(dir.join("sub/deeper/file"), "").unwrap();
        fs::write(dir.join("file"), "").unwrap();
        delete_permanently(&[dir.join("sub"), dir.join("file")]).unwrap();
        assert!(!dir.join("sub").exists());
        assert!(!dir.join("file").exists());
        assert!(delete_permanently(&[dir.join("gone")]).is_err());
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
    fn mountinfo_gives_each_mount_point_with_its_escapes_undone() {
        let text = br"22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
811 22 259:2 /home /home rw,nosuid master:1 - ext4 /dev/nvme0n1p2 rw
836 22 259:2 /tmp /tmp rw,nosuid master:1 - ext4 /dev/nvme0n1p2 rw
900 22 8:17 / /media/my\040disk rw - vfat /dev/sdb1 rw
901 22 8:18 / /media/back\134slash rw - vfat /dev/sdb2 rw

";
        assert_eq!(
            mount_points(text),
            ["/", "/home", "/tmp", "/media/my disk", r"/media/back\slash"].map(PathBuf::from)
        );
        assert_eq!(unescape_octal(br"a\040b\04"), br"a b\04");
        assert_eq!(unescape_octal(br"\777\08"), br"\777\08");
    }

    #[test]
    fn a_file_is_under_the_longest_mount_point_that_holds_it() {
        let mounts = ["/", "/zz-home", "/zz-home/me/disk"].map(PathBuf::from);
        let at = |path: &str| mount_of(Path::new(path), &mounts).map(Path::to_path_buf);
        assert_eq!(at("/zz-home/me/note"), Some(PathBuf::from("/zz-home")));
        assert_eq!(
            at("/zz-home/me/disk/a"),
            Some(PathBuf::from("/zz-home/me/disk"))
        );
        // A mount point is whole components, not a prefix of the text.
        assert_eq!(at("/zz-homework/a"), Some(PathBuf::from("/")));
        assert_eq!(mount_of(Path::new("/a"), &[]), None);
    }

    #[test]
    fn a_bind_mount_of_the_home_disk_is_a_mount_of_its_own() {
        // As on a machine whose `/tmp` is a bind mount of the disk home is
        // on: one device, but the home trash cannot take a file in `/tmp`.
        // (Paths that are not there, so that no link changes them.)
        let mounts = ["/", "/zz-home", "/zz-tmp"].map(PathBuf::from);
        let home_trash = Path::new("/zz-home/me/.local/share/Trash");
        assert!(same_mount(Path::new("/zz-home/me/a"), home_trash, &mounts));
        assert!(!same_mount(Path::new("/zz-tmp/a"), home_trash, &mounts));
        let uid = rustix::process::getuid().as_raw();
        assert_eq!(
            top_trash(Path::new("/zz-tmp/dir/a"), 0, Some(&mounts)),
            PathBuf::from(format!("/zz-tmp/.Trash-{uid}"))
        );
    }

    #[test]
    fn a_path_is_percent_encoded_as_trash_info_has_it() {
        assert_eq!(
            percent_encode(Path::new("/home/me/日記 2.txt")),
            "/home/me/%E6%97%A5%E8%A8%98%202.txt"
        );
    }
}
