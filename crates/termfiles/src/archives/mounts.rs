//! What is mounted, and being mounted: a gpui global the panes ask where an
//! archive is mounted, and what a path in a mount stands for.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::Shared;
use gpui::{App, Global, Task};

use super::mounter::{ArchiveMount, MountError, Mounter};
use super::{READ_ONLY_ENDINGS, backup_of, ending_in};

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
    pub(super) had_backup: bool,
    /// What was in it when it was mounted (see [`super::fingerprint`]), to tell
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
