//! Mounting an archive with archivemount and unmounting it with fusermount,
//! behind a [`Mounter`] so that the tests can make a directory instead.

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// archivemount, at the path the flake built in, or else on `PATH`.
const ARCHIVEMOUNT: &str = match option_env!("TERMFILES_ARCHIVEMOUNT") {
    Some(path) => path,
    None => "archivemount",
};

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
