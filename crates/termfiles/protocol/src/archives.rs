//! An archive mounted as a folder, as the UI and the core both know it (the
//! mounting itself is the core's `archives`).

use std::path::PathBuf;

/// One archive mounted.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    /// The archive's file. For one inside another archive, that is in the
    /// other's mount, and the UI shows the path through that archive.
    pub archive: PathBuf,
    /// Where it is mounted.
    pub at: PathBuf,
    /// Mounted read-only: a format that cannot be written, or one with a
    /// backup beside it.
    pub read_only: bool,
    /// A `<name>.orig` was there before the mount, so is not this mount's to
    /// remove.
    pub had_backup: bool,
    /// What was in it when it was mounted (a fingerprint of its files), to tell
    /// on leaving whether anything changed: kept only when that is to be
    /// asked about (`[confirm] archive`), and never for a read-only mount.
    pub contents: Option<u64>,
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
