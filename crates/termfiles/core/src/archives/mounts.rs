//! What is mounted: where an archive is mounted, and what a path in a mount
//! stands for. Which are being mounted is the UI's, which waits on them.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use termfiles_protocol::archives::Mount;

use super::mounter::{ArchiveMount, Mounter};
use super::{Kind, backup_of, kind_of};

/// The archives mounted, and where new ones go.
pub struct Archives {
    /// This process's directory of mounts.
    root: PathBuf,
    mounts: Vec<Mount>,
    mounter: Arc<dyn Mounter>,
}

impl Archives {
    pub fn new(root: PathBuf, mounter: Arc<dyn Mounter>) -> Self {
        Self {
            root,
            mounts: Vec::new(),
            mounter,
        }
    }

    /// Where every process's mounts go: `$XDG_RUNTIME_DIR/termfiles/archives`.
    pub fn base() -> Option<PathBuf> {
        crate::ipc::socket_dir().map(|dir| dir.join("archives"))
    }

    /// This process's, with archivemount; `None` without a runtime
    /// directory to mount in.
    pub fn for_this_process() -> Option<Self> {
        let root = Self::base()?.join(std::process::id().to_string());
        Some(Self::new(root, Arc::new(ArchiveMount::default())))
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
            read_only: had_backup || kind_of(archive) == Some(Kind::ReadOnly),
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
    /// are), no other mount's archive, and no archive of `mounting` (being
    /// mounted); nor one panes still wait on to go into.
    pub fn unused(&self, dirs: &[PathBuf], mounting: &[PathBuf]) -> Vec<Mount> {
        self.mounts
            .iter()
            .filter(|mount| {
                let in_use = dirs.iter().any(|dir| dir.starts_with(&mount.at))
                    || self
                        .mounts
                        .iter()
                        .any(|other| other.archive.starts_with(&mount.at))
                    || mounting
                        .iter()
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
