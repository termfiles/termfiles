//! Mounting an archive with archivemount and unmounting it with fusermount,
//! behind a [`Mounter`] so that the tests can make a directory instead.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read as _, Seek as _};
use std::os::fd::AsFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::{Mutex, PoisonError};

use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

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
///
/// archivemount runs in the foreground (`-f`): the process started here is
/// the one serving the mount, kept by where it mounts, rather than one it
/// forks into the background and leaves unknown. After an unmount it writes
/// the archive back and exits, so waiting for that is waiting on it.
#[derive(Default)]
pub struct ArchiveMount {
    /// The archivemount serving each mount made here, by where it mounts.
    serving: Mutex<HashMap<PathBuf, Child>>,
}

impl ArchiveMount {
    fn serving(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Child>> {
        self.serving.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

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
        command.arg("-f");
        if !options.is_empty() {
            command.arg("-o").arg(options);
        }
        let started = command
            .arg(archive)
            .arg(at)
            .args(["-o", "nobackup"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match started {
            Ok(child) => child,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(MountError::NotInstalled);
            }
            Err(err) => return Err(MountError::Failed(format!("archivemount: {err}"))),
        };
        let mut stderr = child.stderr.take().expect("stderr is piped");
        match wait_until_mounted(at, &mut stderr) {
            Ok(()) => {
                // Read to its end, so that a word it says later finds room in
                // the pipe rather than stopping it.
                std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
                self.serving().insert(at.to_path_buf(), child);
                Ok(())
            }
            Err(said_so_far) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(MountError::Failed(why_not_mounted(
                    said(&said_so_far, "archivemount"),
                    gains_no_privileges(),
                )))
            }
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
                    // after, and exits once it has. A lazy unmount waits for
                    // nothing, as what holds the mount may hold it long: its
                    // archivemount is only reaped once it exits. One this
                    // process did not start (left by a termfiles that crashed)
                    // has nothing here to wait on.
                    if let Some(mut child) = self.serving().remove(at) {
                        if lazy {
                            std::thread::spawn(move || child.wait());
                        } else {
                            let _ = child.wait();
                        }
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

/// Wait until something is mounted at `at`, or archivemount, whose stderr
/// is `stderr`, has given up; `Err` is what it said by then. FUSE says
/// nothing when a mount is made, but the kernel wakes a poll on
/// `/proc/self/mountinfo` whenever the mount table changes, and an
/// archivemount that fails exits, closing its stderr. Mounting a large
/// archive can take long (a compressed tar is read through to list it), so
/// there is no time limit.
fn wait_until_mounted(at: &Path, stderr: &mut ChildStderr) -> Result<(), Vec<u8>> {
    let mut said = Vec::new();
    let mut table = File::open("/proc/self/mountinfo")
        .map_err(|err| format!("cannot watch the mount table: {err}").into_bytes())?;
    loop {
        // Reading the table through is what the next change is told
        // against, so it comes before looking.
        let _ = table.rewind();
        let _ = table.read_to_end(&mut Vec::new());
        if is_mount_point(at) {
            return Ok(());
        }
        let mut fds = [
            PollFd::new(table.as_fd(), PollFlags::POLLPRI),
            PollFd::new(stderr.as_fd(), PollFlags::POLLIN),
        ];
        match poll(&mut fds, PollTimeout::NONE) {
            Ok(_) | Err(Errno::EINTR) => {}
            Err(err) => {
                said.extend(format!("cannot watch the mount table: {err}").into_bytes());
                return Err(said);
            }
        }
        if fds[1].revents().is_some_and(|got| !got.is_empty()) {
            let mut chunk = [0; 4096];
            match stderr.read(&mut chunk) {
                // Its end: archivemount has exited without mounting.
                Ok(0) | Err(_) => return Err(said),
                Ok(read) => said.extend_from_slice(&chunk[..read]),
            }
        }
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

/// With the real archivemount and FUSE, which a build sandbox has not:
/// `cargo test -p termfiles real_archivemount -- --ignored`.
#[cfg(test)]
mod real {
    use super::{ArchiveMount, MountError, Mounter as _};
    use std::process::Command;

    const BSDTAR: &str = match option_env!("TERMFILES_BSDTAR") {
        Some(path) => path,
        None => "bsdtar",
    };

    fn listed(archive: &std::path::Path) -> String {
        let out = Command::new(BSDTAR)
            .arg("-tf")
            .arg(archive)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The mount is there once `mount` returns, and once `unmount` returns
    /// the archive has been written back, with no waiting of the caller's.
    #[test]
    #[ignore = "needs FUSE"]
    fn real_archivemount_mounts_and_has_written_back_by_the_unmount() {
        let dir = crate::scratch::TempDir::new("real-archivemount");
        std::fs::write(dir.join("note"), "hi").unwrap();
        let made = Command::new(BSDTAR)
            .args(["-a", "-cf", "x.zip", "note"])
            .current_dir(dir.join(""))
            .status()
            .unwrap();
        assert!(made.success());
        let (archive, at) = (dir.join("x.zip"), dir.join("m"));
        std::fs::create_dir(&at).unwrap();

        let mounter = ArchiveMount::default();
        mounter.mount(&archive, &at, false).expect("mounted");
        assert_eq!(std::fs::read_to_string(at.join("note")).unwrap(), "hi");
        std::fs::write(at.join("new"), "made").unwrap();
        mounter.unmount(&at, false).expect("unmounted");
        assert!(
            mounter.serving().is_empty(),
            "its archivemount was waited on"
        );
        assert!(
            listed(&archive).lines().any(|name| name == "new"),
            "written back"
        );

        std::fs::write(dir.join("plain"), "not an archive").unwrap();
        let refused = mounter.mount(&dir.join("plain"), &at, false);
        assert!(matches!(refused, Err(MountError::Failed(_))), "{refused:?}");
        assert!(mounter.serving().is_empty());
    }
}
