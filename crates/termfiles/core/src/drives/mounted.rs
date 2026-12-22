//! The .map(|drive| (drive.at.display().to_string(), drive.icon.into()))s mounted now that can be taken out, and how full what is mounted is.
//!
//! What is mounted is in the kernel's own list, and what kind of disk it is on
//! in `/sys`. Neither looks at the drive itself, which may be slow to answer,
//! or gone; asking how full it is does.

use std::fs::File;
use std::io;
use std::os::fd::AsFd as _;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::sys::statvfs::statvfs;
use termfiles_files_core::mounts::{MOUNT_TABLE, Mount, mounts};
use termfiles_protocol::places::Space;

/// Where desktops mount what a user plugs in, each in a folder named by its
/// label.
const DESKTOP_MOUNTS: [&str; 2] = ["/run/media", "/media"];

/// The disk something is mounted from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Disk {
    /// Its folder in `/sys`, which is no other disk's.
    id: PathBuf,
    /// Whether it says that what is in it can be taken out. An external hard
    /// disk does not.
    removable: bool,
    usb: bool,
}

/// Say in `wake` whenever what is mounted changes, from a thread of its own,
/// which waits for the kernel to say so.
pub fn watch(wake: flume::Sender<()>) -> io::Result<()> {
    // The kernel tells what has changed since the last poll, or the opening,
    // so nothing is missed in between.
    let table = File::open(MOUNT_TABLE)?;
    std::thread::Builder::new()
        .name("termfiles-mounts".into())
        .spawn(move || {
            while !wake.is_disconnected() {
                let mut fds = [PollFd::new(table.as_fd(), PollFlags::POLLPRI)];
                match poll(&mut fds, PollTimeout::NONE) {
                    // Full: it is to be looked at anyway.
                    Ok(_) => drop(wake.try_send(())),
                    Err(Errno::EINTR) => {}
                    Err(err) => return log::warn!("cannot watch what is mounted: {err}"),
                }
            }
        })?;
    Ok(())
}

/// One drive mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mounted {
    pub at: PathBuf,
    /// The Lucide icon it is shown with.
    pub icon: &'static str,
}

/// Whether `at` is where desktops mount what is plugged in.
pub fn by_desktop(at: &Path) -> bool {
    DESKTOP_MOUNTS
        .iter()
        .any(|dir| at.starts_with(dir) && at != Path::new(dir))
}

/// The drives among `mounts`, as this machine's disks are.
pub fn drives(mounts: &[Mount]) -> Vec<Mounted> {
    drives_in(mounts, disk_of)
}

/// The drives among `mounts`, in the order mounted: each that is on a disk,
/// and is where desktops mount what is plugged in, or on a disk that can be
/// taken out. Not one on the disk termfiles' own system is on, which may be
/// a USB stick itself. A drive mounted in several places is listed once.
fn drives_in(mounts: &[Mount], disk_of: impl Fn(&Mount) -> Option<Disk>) -> Vec<Mounted> {
    let system = { mounts.iter() }
        .find(|mount| mount.at == Path::new("/"))
        .and_then(&disk_of);
    let mut known: Vec<&Mount> = Vec::new();
    let mut drives = Vec::new();
    for mount in mounts {
        if !mount.source.starts_with("/dev") || mount.fs.starts_with("fuse.") {
            continue;
        }
        let disk = disk_of(mount);
        let can_go = { disk.as_ref() }
            .is_some_and(|disk| (disk.removable || disk.usb) && Some(disk) != system.as_ref());
        let again =
            { known.iter() }.any(|known| known.device == mount.device || known.at == mount.at);
        if again || !(by_desktop(&mount.at) || can_go) {
            continue;
        }
        known.push(mount);
        let icon = match mount.fs.as_str() {
            "iso9660" | "udf" => "disc",
            _ if disk.is_some_and(|disk| disk.usb) => "usb",
            _ => "hard-drive",
        };
        drives.push(Mounted {
            at: mount.at.clone(),
            icon,
        });
    }
    drives
}

/// How full the file system mounted at `folder` is, if one is mounted there
/// that is told apart from that of `/` (see `mounted_at`). Blocks for as long
/// as the drive does not answer.
pub fn space_at(folder: &Path) -> Option<Space> {
    // The kernel lists where things are mounted with no links in it.
    let folder = folder.canonicalize().ok()?;
    mounted_at(&mounts().ok()?, &folder)?;
    let of = statvfs(&folder).ok()?;
    let bytes = |blocks: u64| blocks.saturating_mul(of.fragment_size());
    // One that keeps no files, or does not say.
    (of.blocks() > 0).then(|| Space {
        used: bytes(of.blocks().saturating_sub(of.blocks_free())),
        free: bytes(of.blocks_available()),
        total: bytes(of.blocks()),
    })
}

/// What is mounted at `folder`: `/`, or a file system other than its. A part of
/// the disk `/` is on that is mounted once more (a btrfs subvolume, a bind
/// mount) is as full as `/` is, which would be said twice.
fn mounted_at<'a>(mounts: &'a [Mount], folder: &Path) -> Option<&'a Mount> {
    // The last mounted there is the one seen.
    let at = |path: &Path| mounts.iter().rev().find(|mount| mount.at == path);
    let root = Path::new("/");
    at(folder)
        .filter(|mount| folder == root || at(root).is_none_or(|root| root.device != mount.device))
}

/// The disk `mount` is on, as `/sys` says, if it is on one.
fn disk_of(mount: &Mount) -> Option<Disk> {
    let by_number = Path::new("/sys/dev/block").join(&mount.device);
    let mut dir = by_number.canonicalize().or_else(|_| {
        // A number of the file system's own: by the device's name, which
        // `/dev/mapper` has only a link to.
        let device = mount.source.canonicalize()?;
        let name = device.file_name().unwrap_or_default();
        Path::new("/sys/class/block").join(name).canonicalize()
    });
    // An encrypted drive is a device of its own, on the one it is stored in.
    while let Ok(on) = &dir
        && let Some(under) = std::fs::read_dir(on.join("slaves"))
            .ok()
            .and_then(|mut slaves| slaves.next()?.ok())
    {
        dir = under.path().canonicalize();
    }
    let mut id = dir.ok()?;
    if id.join("partition").exists() {
        id.pop();
    }
    let removable = std::fs::read_to_string(id.join("removable"));
    Some(Disk {
        removable: removable.is_ok_and(|text| text.trim() == "1"),
        usb: id.components().any(|part| {
            let part = part.as_os_str().to_string_lossy();
            { part.strip_prefix("usb") }.is_some_and(|bus| bus.parse::<u32>().is_ok())
        }),
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(device: &str, at: &str, fs: &str, source: &str) -> Mount {
        Mount {
            device: device.into(),
            at: at.into(),
            fs: fs.into(),
            source: source.into(),
        }
    }

    /// `sda` is inside, `sdb` a USB stick, `sdc` an external hard disk, and
    /// `mmcblk0` a card, which says nothing of being one.
    fn disk(mount: &Mount) -> Option<Disk> {
        let name = mount.source.strip_prefix("/dev").ok()?.to_str()?;
        let id = name.trim_end_matches(|c: char| c.is_ascii_digit());
        Some(Disk {
            id: id.into(),
            removable: id == "sdb",
            usb: matches!(id, "sdb" | "sdc"),
        })
    }

    fn listed(mounts: &[Mount]) -> Vec<(String, String)> {
        drives_in(mounts, disk)
            .into_iter()
            .map(|drive| (drive.at.display().to_string(), drive.icon.into()))
            .collect()
    }

    fn said(name: &str, icon: &str) -> (String, String) {
        (name.into(), icon.into())
    }

    #[test]
    fn what_can_be_taken_out_is_a_drive() {
        let mounts = [
            mount("8:1", "/", "ext4", "/dev/sda1"),
            mount("0:24", "/tmp", "tmpfs", "tmpfs"),
            mount("8:2", "/mnt/data", "ext4", "/dev/sda2"),
            mount("8:17", "/mnt/stick", "vfat", "/dev/sdb1"),
            mount("8:33", "/run/media/me/Back up", "ext4", "/dev/sdc1"),
            mount("179:1", "/run/media/me/PHOTOS", "exfat", "/dev/mmcblk0p1"),
            mount("7:0", "/media/image", "iso9660", "/dev/loop0"),
            mount("0:60", "/media/server", "cifs", "//server/share"),
            mount("0:61", "/run/media/me/x", "fuse.sshfs", "/dev/fuse"),
        ];
        assert_eq!(
            listed(&mounts),
            [
                said("/mnt/stick", "usb"),
                said("/run/media/me/Back up", "usb"),
                said("/run/media/me/PHOTOS", "hard-drive"),
                said("/media/image", "disc"),
            ],
            "not a disk inside, nor what is on no disk"
        );
    }

    #[test]
    fn a_drive_is_listed_once_and_the_systems_own_is_not() {
        let mounts = [
            mount("8:17", "/", "ext4", "/dev/sdb1"),
            mount("8:18", "/boot", "vfat", "/dev/sdb2"),
            mount("8:33", "/mnt/disk", "ext4", "/dev/sdc1"),
            mount("8:33", "/srv/disk", "ext4", "/dev/sdc1"),
        ];
        assert_eq!(listed(&mounts), [said("/mnt/disk", "usb")]);
    }

    #[test]
    fn only_a_file_system_of_its_own_is_as_full_as_it_says() {
        let mounts = [
            mount("0:30", "/", "btrfs", "/dev/sda1"),
            mount("0:30", "/home", "btrfs", "/dev/sda1"),
            mount("8:17", "/mnt/data", "ext4", "/dev/sdb1"),
            mount("8:33", "/mnt/data", "ext4", "/dev/sdc1"),
        ];
        let at = |folder| mounted_at(&mounts, Path::new(folder)).map(|mount| &*mount.device);
        assert_eq!(at("/"), Some("0:30"));
        assert_eq!(at("/home"), None, "the disk of `/` again");
        assert_eq!(at("/mnt/data"), Some("8:33"), "the one over the other");
        assert_eq!(at("/mnt"), None, "a folder");
    }

    #[test]
    fn the_space_of_the_root_is_read_and_a_folder_has_none() {
        let space = space_at(Path::new("/")).expect("space");
        assert!(space.total > 0 && space.used <= space.total);
        assert!((0.0..=1.0).contains(&space.fullness()));
        let dir = crate::scratch::TempDir::new("space");
        assert_eq!(space_at(&dir), None);
        assert_eq!(space_at(&dir.join("missing")), None);
    }
}
