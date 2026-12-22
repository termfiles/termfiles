//! The drives a places pane lists under its folders, and what comes of
//! mounting and ejecting one.

use std::path::PathBuf;

/// A drive that can be taken out: a USB stick, an external disk, a card, a
/// disc; one part of it, where it is in several.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// What it is called; `None` for one with no name, which its size tells
    /// from others.
    pub label: Option<String>,
    /// In bytes; 0 where it is not known, which is only of one with a label.
    pub size: u64,
    /// The Lucide icon it is shown with.
    pub icon: String,
    /// Where it is mounted; `None` while it is not.
    pub at: Option<PathBuf>,
    /// What udisks calls it, to mount and eject it by; `None` where udisks is
    /// not there, or does not know it.
    pub id: Option<String>,
}

/// What came of ejecting a drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ejected {
    /// It can be unplugged, or the disc or card taken out.
    Safe,
    /// It is unmounted, but other parts of the same drive are not: where
    /// those are mounted.
    PartStillMounted(Vec<PathBuf>),
}

/// Why a drive was not ejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EjectError {
    /// Programs have a file on it open, or are in a folder on it: the names of
    /// those that are the user's, which may be none.
    InUse(Vec<String>),
    /// As udisks said it.
    Failed(String),
}
