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
            // It can say it worked when FUSE refused the mount (it has
            // moved to the background by then): what was mounted is checked.
            Ok(done) if done.status.success() && is_mount_point(at) => Ok(()),
            Ok(done) => Err(MountError::Failed(why_not_mounted(
                said(&done.stderr, "archivemount"),
                gains_no_privileges(),
            ))),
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

/// Whether something is mounted at `at`: it is on another device than the
/// directory it is in, as a mount is.
fn is_mount_point(at: &Path) -> bool {
    let device = |path: &Path| std::fs::metadata(path).map(|meta| meta.dev());
    match (device(at), at.parent().map(device)) {
        (Ok(at), Some(Ok(parent))) => at != parent,
        _ => false,
    }
}

/// Whether this process can gain no privileges (`NoNewPrivs`): started by a
/// sandbox, for example, as an app may start the programs it runs. Then the setuid
/// `fusermount3` that archivemount mounts with runs as the user, and the
/// kernel refuses the mount.
fn gains_no_privileges() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|status| no_new_privs(&status))
}

/// Whether `/proc/self/status`'s text says `NoNewPrivs: 1`.
fn no_new_privs(status: &str) -> bool {
    status.lines().any(|line| {
        line.strip_prefix("NoNewPrivs:")
            .is_some_and(|value| value.trim() == "1")
    })
}

/// Why archivemount did not mount, as it said, and the likely cause where
/// this process gains no privileges, which its words do not name.
fn why_not_mounted(said: String, gains_no_privileges: bool) -> String {
    if !gains_no_privileges {
        return said;
    }
    format!(
        "{said} — termfiles was started where it cannot gain privileges \
         (no_new_privs, as some apps and sandboxes start programs), so FUSE's \
         setuid fusermount3 cannot mount: start termfiles from elsewhere"
    )
}

/// What a program wrote to stderr, its last line, or that it failed.
fn said(stderr: &[u8], program: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(line) => line.trim().to_string(),
        None => format!("{program} failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_mount_point, no_new_privs, why_not_mounted};
    use std::path::Path;

    #[test]
    fn a_mount_point_is_on_a_device_of_its_own() {
        assert!(is_mount_point(Path::new("/proc")), "proc is mounted");
        let dir = crate::scratch::TempDir::new("mount-point");
        assert!(!is_mount_point(&dir.join(".")), "a plain directory is not");
        std::fs::create_dir(dir.join("empty")).unwrap();
        assert!(!is_mount_point(&dir.join("empty")));
        assert!(!is_mount_point(&dir.join("missing")));
    }

    #[test]
    fn no_new_privs_is_read_from_the_status() {
        assert!(no_new_privs(
            "Name:\ttermfiles\nNoNewPrivs:\t1\nSeccomp:\t0\n"
        ));
        assert!(!no_new_privs("Name:\ttermfiles\nNoNewPrivs:\t0\n"));
        assert!(!no_new_privs("Name:\ttermfiles\n"));
    }

    #[test]
    fn a_failed_mount_names_no_new_privs_where_it_is_the_cause() {
        let said = "fusermount3: mount failed: Operation not permitted".to_string();
        assert_eq!(why_not_mounted(said.clone(), false), said);
        let why = why_not_mounted(said.clone(), true);
        assert!(
            why.starts_with(&said) && why.contains("no_new_privs"),
            "{why}"
        );
    }
}
