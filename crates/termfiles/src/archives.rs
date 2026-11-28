//! Archives as folders: a tar, zip, 7z (and the rest libarchive reads)
//! opened like a directory, and changed like one.
//!
//! An archive is mounted with archivemount, a FUSE file system over
//! libarchive, under `$XDG_RUNTIME_DIR/termfiles/archives/<pid>/`, and a
//! file pane goes into the mount. The mount is a real directory, so a
//! terminal can `cd` into it and everything that works on files works there.
//! What is changed in it is written back into the archive when it is
//! unmounted, which happens once no pane is inside it any more, and at quit.
//!
//! [`Archives`] (a gpui global) keeps what is mounted, and maps a path in a
//! mount back to the path through the archive the UI shows (`~/a.zip/sub`).
//! Mounting and unmounting block, on a large archive for seconds, so they
//! are run off the UI thread, through a [`Mounter`]; the tests give one that
//! makes a directory in place of a mount.
//!
//! Three things archivemount 1b does that this works around:
//! - Entries a zip or 7z records no owner for are root's in the mount, and
//!   cannot be changed; the mount is made with the user's `uid` and `gid`.
//! - `-o nobackup` is not heeded: writing back leaves the old archive beside
//!   it as `<name>.orig`. The backup is removed once the archive is written,
//!   unless a file of that name was there before; then the archive is
//!   mounted read-only, so that file is not overwritten.
//! - A format libarchive reads but does not write (rar, iso, cab) is
//!   mounted read-only.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use futures::future::Shared;
use gpui::{App, Global, Task};

/// archivemount, at the path the flake built in, or else on `PATH`.
const ARCHIVEMOUNT: &str = match option_env!("TERMFILES_ARCHIVEMOUNT") {
    Some(path) => path,
    None => "archivemount",
};

/// The name endings an archive is known by, compared without case.
const ARCHIVE_ENDINGS: &[&str] = &[
    ".tar",
    ".tar.gz",
    ".tgz",
    ".tar.bz2",
    ".tbz",
    ".tbz2",
    ".tar.xz",
    ".txz",
    ".tar.zst",
    ".tzst",
    ".tar.lz",
    ".tar.lzma",
    ".tlz",
    ".zip",
    ".7z",
    ".rar",
    ".iso",
    ".cpio",
    ".cab",
];

/// The endings of the formats libarchive reads but cannot write.
const READ_ONLY_ENDINGS: &[&str] = &[".rar", ".iso", ".cab"];

/// The ending of `path`'s name among `endings`, if it has one.
fn ending_in(path: &Path, endings: &[&'static str]) -> Option<&'static str> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    endings
        .iter()
        .copied()
        .find(|ending| name.len() > ending.len() && name.ends_with(ending))
}

/// Whether `path` is named as an archive is. Only the name is looked at:
/// whether it is a file, and an archive at all, is for the mount to find.
pub fn is_archive(path: &Path) -> bool {
    ending_in(path, ARCHIVE_ENDINGS).is_some()
}

/// The backup archivemount leaves beside an archive it wrote back.
fn backup_of(archive: &Path) -> PathBuf {
    let mut name = archive.file_name().unwrap_or_default().to_os_string();
    name.push(".orig");
    archive.with_file_name(name)
}

/// Why an archive could not be mounted.
#[derive(Clone, Debug, PartialEq)]
pub enum MountError {
    /// There is no archivemount to mount it with.
    NotInstalled,
    /// archivemount ran and said why not.
    Failed(String),
}

impl std::fmt::Display for MountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "archivemount is not installed"),
            Self::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// What mounts an archive and unmounts it. Both block until done.
pub trait Mounter: Send + Sync {
    fn mount(&self, archive: &Path, at: &Path, read_only: bool) -> Result<(), MountError>;
    /// `lazy` detaches a mount still in use, to go once nothing is.
    fn unmount(&self, at: &Path, lazy: bool) -> Result<(), String>;
}

/// archivemount, and fusermount to unmount.
pub struct ArchiveMount;

impl Mounter for ArchiveMount {
    fn mount(&self, archive: &Path, at: &Path, read_only: bool) -> Result<(), MountError> {
        // As the user, so entries with no owner recorded are theirs.
        let mut options = std::fs::metadata("/proc/self")
            .map(|me| format!("uid={},gid={}", me.uid(), me.gid()))
            .unwrap_or_default();
        if read_only {
            if !options.is_empty() {
                options.push(',');
            }
            options.push_str("readonly");
        }
        let mut command = Command::new(ARCHIVEMOUNT);
        if !options.is_empty() {
            command.arg("-o").arg(options);
        }
        let ran = command
            .arg(archive)
            .arg(at)
            .args(["-o", "nobackup"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();
        match ran {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(MountError::NotInstalled),
            Err(err) => Err(MountError::Failed(format!("archivemount: {err}"))),
            Ok(done) if done.status.success() => Ok(()),
            Ok(done) => Err(MountError::Failed(said(&done.stderr, "archivemount"))),
        }
    }

    fn unmount(&self, at: &Path, lazy: bool) -> Result<(), String> {
        let mut last = String::new();
        // fuse 3's, or fuse 2's where only that is installed.
        for program in ["fusermount3", "fusermount"] {
            let mut command = Command::new(program);
            command.arg(if lazy { "-uz" } else { "-u" }).arg(at);
            match command.stdin(Stdio::null()).stdout(Stdio::null()).output() {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(format!("{program}: {err}")),
                Ok(done) if done.status.success() => {
                    // Unmounted, but archivemount writes the archive back
                    // after: done once it has exited. A lazy unmount waits
                    // for nothing, as what holds the mount may hold it long.
                    if !lazy {
                        wait_for_archivemount(at);
                    }
                    return Ok(());
                }
                Ok(done) => last = said(&done.stderr, program),
            }
        }
        Err(if last.is_empty() {
            "fusermount is not installed".to_string()
        } else {
            last
        })
    }
}

/// Wait until the archivemount for the mount at `at` has exited, having
/// written its archive back: the one process whose arguments name `at`.
/// Gives up after ten minutes, a write back that long being stuck.
fn wait_for_archivemount(at: &Path) {
    let at = at.as_os_str().as_encoded_bytes();
    let running = || {
        let Ok(processes) = std::fs::read_dir("/proc") else {
            return false;
        };
        processes.flatten().any(|process| {
            std::fs::read(process.path().join("cmdline"))
                .is_ok_and(|line| line.split(|&byte| byte == 0).any(|arg| arg == at))
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while running() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// What a program wrote to stderr, its last line, or that it failed.
fn said(stderr: &[u8], program: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(line) => line.trim().to_string(),
        None => format!("{program} failed"),
    }
}

/// One archive mounted.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    /// The archive's file. For one inside another archive, that is in the
    /// other's mount; [`Archives::shown`] gives the path the UI shows.
    pub archive: PathBuf,
    /// Where it is mounted.
    pub at: PathBuf,
    /// Mounted read-only (see the module).
    pub read_only: bool,
    /// A `<name>.orig` was there before the mount, so is not this mount's to
    /// remove.
    had_backup: bool,
    /// What was in it when it was mounted (see [`fingerprint`]), to tell
    /// on leaving whether anything changed: kept only when that is to be
    /// asked about (`[confirm] archive`), and never for a read-only mount.
    pub contents: Option<u64>,
}

/// The archives mounted, and where new ones go.
pub struct Archives {
    /// This process's directory of mounts.
    root: PathBuf,
    mounts: Vec<Mount>,
    /// The archives being mounted, each with its mount to come and how many
    /// panes wait on it: one mount, however many go in while it is made.
    mounting: HashMap<PathBuf, (Mounting, usize)>,
    mounter: Arc<dyn Mounter>,
}

/// An archive being mounted, off the UI thread: the mount, or why not.
pub type Mounting = Shared<Task<Result<Mount, MountError>>>;

impl Global for Archives {}

impl Archives {
    pub fn new(root: PathBuf, mounter: Arc<dyn Mounter>) -> Self {
        Self {
            root,
            mounts: Vec::new(),
            mounting: HashMap::new(),
            mounter,
        }
    }

    /// Wait on `archive`'s mount too, if it is being made.
    pub fn join_mounting(&mut self, archive: &Path) -> Option<Mounting> {
        let (mounting, waiting) = self.mounting.get_mut(archive)?;
        *waiting += 1;
        Some(mounting.clone())
    }

    /// `archive` is being mounted by `mounting`, waited on by one.
    pub fn start_mounting(&mut self, archive: PathBuf, mounting: Mounting) {
        self.mounting.insert(archive, (mounting, 1));
    }

    /// One waiting on `archive`'s mount is done with it, `mounted` being
    /// what came of it: added once it is there. Whether it was the last to
    /// wait, after whom the mount is left to the panes in it.
    pub fn done_waiting(&mut self, archive: &Path, mounted: &Result<Mount, MountError>) -> bool {
        if let Ok(mount) = mounted {
            self.add(mount.clone());
        }
        let Some((_, waiting)) = self.mounting.get_mut(archive) else {
            return true;
        };
        *waiting -= 1;
        let last = *waiting == 0;
        if last {
            self.mounting.remove(archive);
        }
        last
    }

    /// Where every process's mounts go: `$XDG_RUNTIME_DIR/termfiles/archives`.
    pub fn base() -> Option<PathBuf> {
        crate::ipc::socket_dir().map(|dir| dir.join("archives"))
    }

    /// This process's, with archivemount; `None` without a runtime
    /// directory to mount in.
    pub fn for_this_process() -> Option<Self> {
        let root = Self::base()?.join(std::process::id().to_string());
        Some(Self::new(root, Arc::new(ArchiveMount)))
    }

    /// The archives, if termfiles is set up to mount them.
    pub fn get(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    pub fn mounter(&self) -> Arc<dyn Mounter> {
        self.mounter.clone()
    }

    /// The mount of `archive`, if it is mounted.
    pub fn mount_of(&self, archive: &Path) -> Option<&Mount> {
        self.mounts.iter().find(|mount| mount.archive == archive)
    }

    /// The mount `path` is in, the innermost one if archives nest.
    pub fn mount_holding(&self, path: &Path) -> Option<&Mount> {
        self.mounts
            .iter()
            .filter(|mount| path.starts_with(&mount.at))
            .max_by_key(|mount| mount.at.components().count())
    }

    /// The mount whose top `dir` is.
    pub fn mount_at(&self, dir: &Path) -> Option<&Mount> {
        self.mounts.iter().find(|mount| mount.at == dir)
    }

    /// Where a move from `from` to `to` is meant to go, when that is not
    /// `to`: up (`cd ..`) from the top of a mount lands in the directory
    /// the mounts are in, and is meant for the one the archive is in.
    pub fn meant_by(&self, from: &Path, to: &Path) -> Option<PathBuf> {
        if to != self.root {
            return None;
        }
        let mount = self.mount_at(from)?;
        mount.archive.parent().map(Path::to_path_buf)
    }

    /// `path` as the UI shows it: through the archive, not its mount.
    pub fn shown(&self, path: &Path) -> PathBuf {
        match self.mount_holding(path) {
            Some(mount) => {
                let rest = path.strip_prefix(&mount.at).unwrap_or(Path::new(""));
                let archive = self.shown(&mount.archive);
                if rest.as_os_str().is_empty() {
                    archive
                } else {
                    archive.join(rest)
                }
            }
            None => path.to_path_buf(),
        }
    }

    /// How `archive` would be mounted: where, and whether read-only.
    pub fn plan(&self, archive: &Path) -> Mount {
        let mut hasher = DefaultHasher::new();
        archive.hash(&mut hasher);
        let had_backup = backup_of(archive).exists();
        Mount {
            archive: archive.to_path_buf(),
            at: self.root.join(format!("{:016x}", hasher.finish())),
            read_only: had_backup || ending_in(archive, READ_ONLY_ENDINGS).is_some(),
            had_backup,
            contents: None,
        }
    }

    pub fn add(&mut self, mount: Mount) {
        if self.mount_of(&mount.archive).is_none() {
            self.mounts.push(mount);
        }
    }

    pub fn remove(&mut self, at: &Path) {
        self.mounts.retain(|mount| mount.at != at);
    }

    /// The mounts nothing is in: no directory of `dirs` (where the panes
    /// are), no other mount's archive, and no archive being mounted; nor
    /// one panes still wait on to go into.
    pub fn unused(&self, dirs: &[PathBuf]) -> Vec<Mount> {
        self.mounts
            .iter()
            .filter(|mount| {
                let in_use = dirs.iter().any(|dir| dir.starts_with(&mount.at))
                    || self
                        .mounts
                        .iter()
                        .any(|other| other.archive.starts_with(&mount.at))
                    || self
                        .mounting
                        .keys()
                        .any(|archive| *archive == mount.archive || archive.starts_with(&mount.at));
                !in_use
            })
            .cloned()
            .collect()
    }

    /// Every mount, innermost first, to unmount them all.
    pub fn take_all(&mut self) -> Vec<Mount> {
        // Every mount is directly under the root, so nesting shows not in
        // where it is but in its archive being in another mount: each time,
        // take one no other mount's archive is in.
        let mut all = std::mem::take(&mut self.mounts);
        let mut ordered = Vec::with_capacity(all.len());
        while !all.is_empty() {
            let ix = all
                .iter()
                .position(|mount| {
                    !all.iter()
                        .any(|other| other != mount && other.archive.starts_with(&mount.at))
                })
                .unwrap_or(0);
            ordered.push(all.remove(ix));
        }
        ordered
    }
}

/// Mount `mount`, making its directory first. Blocks.
pub fn mount(mounter: &dyn Mounter, mount: &Mount) -> Result<(), MountError> {
    std::fs::create_dir_all(&mount.at)
        .map_err(|err| MountError::Failed(format!("{}: {err}", mount.at.display())))?;
    let mounted = mounter.mount(&mount.archive, &mount.at, mount.read_only);
    if mounted.is_err() {
        let _ = std::fs::remove_dir(&mount.at);
    }
    mounted
}

/// Unmount `mount`, writing back what changed in it, and take away its
/// directory and the backup the write left. Blocks.
pub fn unmount(mounter: &dyn Mounter, mount: &Mount, lazy: bool) -> Result<(), String> {
    mounter.unmount(&mount.at, lazy)?;
    let _ = std::fs::remove_dir(&mount.at);
    let backup = backup_of(&mount.archive);
    if !mount.read_only && !mount.had_backup && backup.is_file() {
        let _ = std::fs::remove_file(backup);
    }
    Ok(())
}

/// Unmount `mount` and throw away what changed in it: archivemount writes
/// the archive back regardless, leaving the one from before as its backup,
/// which is put back in its place. Blocks. `Err` is that it is still
/// mounted; `Ok(Some(why))` that it is not, but the archive from before
/// could not be put back.
pub fn throw_away(mounter: &dyn Mounter, mount: &Mount) -> Result<Option<String>, String> {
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

/// Where `path` goes into an archive: the first ancestor of it that is an
/// archive file, and the rest of the path inside it. `None` when it goes
/// through none.
pub fn through_archive(path: &Path) -> Option<(PathBuf, PathBuf)> {
    // Ancestors come innermost first: the first going in is the last.
    path.ancestors()
        .filter(|ancestor| is_archive(ancestor) && ancestor.is_file())
        .last()
        .map(|archive| {
            let rest = path.strip_prefix(archive).unwrap_or(Path::new(""));
            (archive.to_path_buf(), rest.to_path_buf())
        })
}

/// The nearest of `path` and its ancestors that is a directory: where a
/// terminal saved inside an archive starts, the archive not yet mounted.
pub fn nearest_dir(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| ancestor.is_dir())
        .map(Path::to_path_buf)
}

/// Unmount what a termfiles that is gone left mounted (it crashed, or was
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

#[cfg(test)]
mod tests {
    use super::*;

    struct NoMounts;

    impl Mounter for NoMounts {
        fn mount(&self, _: &Path, _: &Path, _: bool) -> Result<(), MountError> {
            Ok(())
        }
        fn unmount(&self, _: &Path, _: bool) -> Result<(), String> {
            Ok(())
        }
    }

    fn archives() -> Archives {
        Archives::new(PathBuf::from("/run/t/archives/1"), Arc::new(NoMounts))
    }

    #[test]
    fn an_archive_is_known_by_its_name() {
        for name in ["a.zip", "a.TAR.GZ", "a.tgz", "a.7z", "a.tar.zst", "a.iso"] {
            assert!(is_archive(Path::new(name)), "{name}");
        }
        for name in ["a.gz", "zip", ".zip", "a.txt", "a.zipx"] {
            assert!(!is_archive(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_format_libarchive_cannot_write_is_mounted_read_only() {
        let archives = archives();
        assert!(archives.plan(Path::new("/nowhere/a.rar")).read_only);
        assert!(!archives.plan(Path::new("/nowhere/a.zip")).read_only);
        let at = archives.plan(Path::new("/nowhere/a.zip")).at;
        assert!(at.starts_with("/run/t/archives/1"));
        assert_eq!(
            at,
            archives.plan(Path::new("/nowhere/a.zip")).at,
            "the same place"
        );
    }

    #[test]
    fn a_backup_already_there_makes_the_mount_read_only() {
        let dir = crate::scratch::TempDir::new("archives-backup");
        let archive = dir.join("a.zip");
        std::fs::write(&archive, "").unwrap();
        assert!(!archives().plan(&archive).read_only);
        std::fs::write(dir.join("a.zip.orig"), "mine").unwrap();
        let plan = archives().plan(&archive);
        assert!(plan.read_only && plan.had_backup);
    }

    #[test]
    fn a_path_in_a_mount_is_shown_through_its_archive_nested_too() {
        let mut archives = archives();
        let outer = archives.plan(Path::new("/home/u/a.zip"));
        archives.add(outer.clone());
        let inner = archives.plan(&outer.at.join("in/b.tar"));
        archives.add(inner.clone());

        assert_eq!(archives.shown(&outer.at), Path::new("/home/u/a.zip"));
        assert_eq!(
            archives.shown(&outer.at.join("in")),
            Path::new("/home/u/a.zip/in")
        );
        assert_eq!(
            archives.shown(&inner.at.join("deep")),
            Path::new("/home/u/a.zip/in/b.tar/deep")
        );
        assert_eq!(archives.shown(Path::new("/tmp")), Path::new("/tmp"));
        assert_eq!(archives.mount_at(&outer.at), Some(&outer));
        assert_eq!(archives.mount_holding(&inner.at.join("x")), Some(&inner));
    }

    #[test]
    fn a_mount_is_unused_once_nothing_is_in_it_and_nested_ones_go_first() {
        let mut archives = archives();
        let outer = archives.plan(Path::new("/home/u/a.zip"));
        archives.add(outer.clone());
        let inner = archives.plan(&outer.at.join("b.tar"));
        archives.add(inner.clone());

        let in_inner = vec![inner.at.join("sub")];
        assert!(
            archives.unused(&in_inner).is_empty(),
            "the outer holds the inner"
        );
        assert_eq!(
            archives.unused(std::slice::from_ref(&outer.at)),
            vec![inner.clone()]
        );
        assert_eq!(archives.unused(&[]), vec![inner.clone()], "inner first");
        assert_eq!(archives.take_all(), vec![inner, outer]);
    }

    #[test]
    fn a_path_through_an_archive_is_split_where_it_goes_in() {
        let dir = crate::scratch::TempDir::new("archives-through");
        std::fs::write(dir.join("a.zip"), "").unwrap();
        let inside = dir.join("a.zip/sub/deep");
        assert_eq!(
            through_archive(&inside),
            Some((dir.join("a.zip"), PathBuf::from("sub/deep")))
        );
        assert_eq!(
            through_archive(&dir.join("a.zip")),
            Some((dir.join("a.zip"), PathBuf::new()))
        );
        assert_eq!(through_archive(&dir), None);
        assert_eq!(nearest_dir(&inside), Some(dir.to_path_buf()));
    }

    #[test]
    fn a_fingerprint_changes_with_what_is_in_the_mount() {
        let dir = crate::scratch::TempDir::new("archives-fingerprint");
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a"), "a").unwrap();
        let before = fingerprint(&dir);
        assert_eq!(fingerprint(&dir), before, "the same, read again");
        std::fs::write(dir.join("sub/a"), "longer").unwrap();
        let written = fingerprint(&dir);
        assert_ne!(written, before, "a file written");
        std::fs::write(dir.join("b"), "").unwrap();
        assert_ne!(fingerprint(&dir), written, "a file made");
    }

    #[test]
    fn unmounting_takes_away_the_backup_it_left_but_not_one_there_before() {
        let dir = crate::scratch::TempDir::new("archives-unmount");
        let root = dir.join("mounts");
        let archives = Archives::new(root, Arc::new(NoMounts));
        let archive = dir.join("a.zip");
        std::fs::write(&archive, "").unwrap();

        let plan = archives.plan(&archive);
        mount(&NoMounts, &plan).unwrap();
        assert!(plan.at.is_dir());
        // The write back leaves one.
        std::fs::write(dir.join("a.zip.orig"), "old").unwrap();
        unmount(&NoMounts, &plan, false).unwrap();
        assert!(!dir.join("a.zip.orig").exists(), "this mount's backup goes");
        assert!(!plan.at.exists());

        std::fs::write(dir.join("a.zip.orig"), "mine").unwrap();
        let plan = archives.plan(&archive);
        mount(&NoMounts, &plan).unwrap();
        unmount(&NoMounts, &plan, false).unwrap();
        assert!(dir.join("a.zip.orig").exists(), "one there before stays");
    }
}
