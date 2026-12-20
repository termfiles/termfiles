//! A mount from start to end: made, looked into for changes, and taken
//! down again, writing back what changed or discarding it. Each blocks,
//! so it is run off the UI thread.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use super::backup_of;
use termfiles_protocol::archives::{Mount, MountError};

use super::mounter::Mounter;

/// Mount `mount`, making its directory first. Blocks.
pub fn mount(mounter: &dyn Mounter, mount: &Mount) -> Result<(), MountError> {
    if !mount.archive.exists() {
        return Err(MountError::Failed("it is no longer there".into()));
    }
    std::fs::create_dir_all(&mount.at)
        .map_err(|err| MountError::Failed(format!("{}: {err}", mount.at.display())))?;
    let mounted = mounter.mount(&mount.archive, &mount.at, mount.read_only);
    if mounted.is_err() {
        let _ = std::fs::remove_dir(&mount.at);
    }
    mounted
}

/// Unmount `mount`, writing back what changed in it, and take away its
/// directory and the backup the write left. Blocks. Whether anything was
/// written back: archivemount leaves a backup only when it writes.
pub fn unmount(mounter: &dyn Mounter, mount: &Mount, lazy: bool) -> Result<bool, String> {
    mounter.unmount(&mount.at, lazy)?;
    let _ = std::fs::remove_dir(&mount.at);
    let backup = backup_of(&mount.archive);
    let written = !mount.read_only && !mount.had_backup && backup.is_file();
    if written {
        let _ = std::fs::remove_file(backup);
    }
    Ok(written)
}

/// Unmount `mount` and discard what changed in it: archivemount writes
/// the archive back regardless, leaving the one from before as its backup,
/// which is put back in its place. Blocks. `Err` is that it is still
/// mounted; `Ok(Some(why))` that it is not, but the archive from before
/// could not be put back.
pub fn discard_changes(mounter: &dyn Mounter, mount: &Mount) -> Result<Option<String>, String> {
    mounter.unmount(&mount.at, false)?;
    let _ = std::fs::remove_dir(&mount.at);
    let backup = backup_of(&mount.archive);
    // A read-only mount, or one with a backup of someone else's beside it,
    // was written into by no one.
    if !mount.read_only && !mount.had_backup && backup.is_file() {
        return Ok(std::fs::rename(&backup, &mount.archive).err().map(|err| {
            format!(
                "the changes were written, and the archive from before is left as {}: {err}",
                backup.display()
            )
        }));
    }
    Ok(None)
}

/// What is in the directory `at`, as one number that changes when anything
/// in it does: each entry's path, kind, permissions, size and modification
/// time. Blocks, reading every directory in it.
pub fn fingerprint(at: &Path) -> u64 {
    fn walk(dir: &Path, top: &Path, hasher: &mut DefaultHasher) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            path.strip_prefix(top).unwrap_or(&path).hash(hasher);
            (meta.mode(), meta.len(), meta.mtime(), meta.mtime_nsec()).hash(hasher);
            if meta.is_dir() {
                walk(&path, top, hasher);
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    walk(at, at, &mut hasher);
    hasher.finish()
}

/// Unmount what a termfiles that has exited left mounted (it crashed, or was
/// killed), writing back what was changed in it. Blocks. The backups such a
/// write leaves stay: whether one was there before is not known.
pub fn clean_up_after_others(base: &Path, mounter: &dyn Mounter) {
    let Ok(processes) = std::fs::read_dir(base) else {
        return;
    };
    for process in processes.flatten() {
        let pid = process.file_name();
        let alive = Path::new("/proc").join(&pid).exists();
        if alive || pid.to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        if let Ok(mounts) = std::fs::read_dir(process.path()) {
            for at in mounts.flatten() {
                let _ = mounter.unmount(&at.path(), true);
                let _ = std::fs::remove_dir(at.path());
            }
        }
        let _ = std::fs::remove_dir(process.path());
    }
}
