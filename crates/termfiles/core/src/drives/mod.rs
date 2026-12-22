//! The drives a places pane lists under its folders: those that can be taken
//! out (a USB stick, an external disk, a card, a disc), and hearing of it as
//! they come and go ([`watch`]); mounting and ejecting one ([`Udisks`]); and
//! how full what is mounted at a folder is ([`space_at`]).
//!
//! What is mounted is the kernel's to say (`mounted`). The rest is udisks',
//! the service desktops mount drives by: what is plugged in and not mounted,
//! what a drive is called, and mounting and ejecting it (`udisks`). Where
//! udisks is not there, the drives mounted are listed all the same.

mod mounted;
mod udisks;

use std::io;
use std::path::Path;
use std::time::Duration;

use termfiles_files_core::mounts::mounts;
use termfiles_protocol::drives::Drive;

pub use mounted::space_at;
use mounted::{Mounted, by_desktop};
pub use udisks::Udisks;
use udisks::Volume;

/// How long to wait after hearing of a change before looking: one drive
/// plugged in is told of many times over.
const SETTLE: Duration = Duration::from_millis(100);

/// Hear of the drives: those there are now, if any, and all of them again
/// whenever that changes. It is watched for on threads of its own, which wait
/// for the kernel and udisks to say so.
pub fn watch() -> io::Result<flume::Receiver<Vec<Drive>>> {
    let (tell, told) = flume::unbounded();
    // Room for one: however often it is told, it is looked at once.
    let (wake, woken) = flume::bounded(1);
    mounted::watch(wake.clone())?;
    std::thread::Builder::new()
        .name("termfiles-drives".into())
        .spawn(move || {
            let mut last = Vec::new();
            let mut look = |udisks: Option<&Udisks>| {
                let volumes = { udisks.map(Udisks::volumes) }.transpose();
                let volumes = volumes.unwrap_or_else(|err| {
                    log::warn!("cannot ask udisks for the drives: {err}");
                    None
                });
                let drives = match mounts() {
                    Ok(mounts) => listed(mounted::drives(&mounts), &volumes.unwrap_or_default()),
                    Err(err) => {
                        log::warn!("cannot read what is mounted: {err}");
                        return true;
                    }
                };
                // Most mounts are no drive's, archives' among them.
                if drives == last {
                    return true;
                }
                last.clone_from(&drives);
                tell.send(drives).is_ok()
            };
            // What is mounted needs no waiting for udisks, which D-Bus may have
            // to start.
            if !look(None) {
                return;
            }
            let udisks = Udisks::to_watch()
                .and_then(|udisks| udisks.watch(wake).map(|()| udisks))
                .inspect_err(|err| log::info!("no udisks to ask for drives: {err}"))
                .ok();
            while look(udisks.as_ref()) && woken.recv().is_ok() {
                std::thread::sleep(SETTLE);
                let _ = woken.try_recv();
            }
        })?;
    Ok(told)
}

/// The drives to list: those `mounted`, by the names `volumes`, udisks', give
/// them, and then those of `volumes` that are not mounted.
fn listed(mounted: Vec<Mounted>, volumes: &[Volume]) -> Vec<Drive> {
    let folder = |at: &Path| {
        let name = at.file_name().unwrap_or(at.as_os_str());
        name.to_string_lossy().into_owned()
    };
    let mut drives: Vec<Drive> = { mounted.into_iter() }
        .map(|Mounted { at, icon }| {
            let volume = { volumes.iter() }.find(|volume| volume.mounted.contains(&at));
            let label = match volume {
                None => Some(folder(&at)),
                Some(volume) => volume.label.clone().or_else(|| {
                    // The desktop names the folder of one with no label by
                    // a long number.
                    (!by_desktop(&at)).then(|| folder(&at))
                }),
            };
            Drive {
                label,
                size: volume.map_or(0, |volume| volume.size),
                icon: icon.into(),
                at: Some(at),
                id: volume.map(|volume| volume.id.clone()),
            }
        })
        .collect();
    let waiting = volumes
        .iter()
        .filter(|volume| volume.mounted.is_empty() && !volume.system);
    drives.extend(waiting.map(|volume| Drive {
        label: volume.label.clone(),
        size: volume.size,
        icon: volume.icon.into(),
        at: None,
        id: Some(volume.id.clone()),
    }));
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(id: &str, label: Option<&str>, mounted: &[&str]) -> Volume {
        Volume {
            id: id.into(),
            label: label.map(Into::into),
            size: 16_000,
            icon: "usb",
            mounted: mounted.iter().map(Into::into).collect(),
            system: false,
            drive: None,
            encrypted: None,
        }
    }

    fn mounted(at: &str) -> Mounted {
        Mounted {
            at: at.into(),
            icon: "usb",
        }
    }

    #[test]
    fn drives_are_those_mounted_and_then_those_that_are_not() {
        let volumes = [
            volume("waiting", Some("PHOTOS"), &[]),
            volume("named", Some("STICK"), &["/run/media/me/STICK1"]),
            volume("bare", None, &["/run/media/me/1234-ABCD"]),
            volume("by-hand", None, &["/mnt/backup"]),
            Volume {
                system: true,
                ..volume("inside", Some("Windows"), &[])
            },
        ];
        let at = [
            "/run/media/me/STICK1",
            "/run/media/me/1234-ABCD",
            "/mnt/backup",
            "/media/unknown",
        ];
        let drives: Vec<_> = listed(at.map(mounted).into(), &volumes)
            .into_iter()
            .map(|drive| (drive.label, drive.at.is_some(), drive.id))
            .collect();
        let said = |label: Option<&str>, mounted, id: Option<&str>| {
            (label.map(String::from), mounted, id.map(String::from))
        };
        assert_eq!(
            drives,
            [
                said(Some("STICK"), true, Some("named")),
                said(None, true, Some("bare")),
                said(Some("backup"), true, Some("by-hand")),
                said(Some("unknown"), true, None),
                said(Some("PHOTOS"), false, Some("waiting")),
            ]
        );
    }

    /// Whatever this machine has mounted, reading it does not fail, and what
    /// is listed is mounted.
    #[test]
    fn this_machines_mounts_are_read() {
        let mounts = mounts().unwrap();
        for drive in listed(mounted::drives(&mounts), &[]) {
            let at = drive.at.expect("mounted");
            assert!(mounts.iter().any(|mount| mount.at == at));
            assert_ne!(at, Path::new("/"));
        }
    }
}
