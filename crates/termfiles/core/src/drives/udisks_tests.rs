//! Mounting and ejecting, against a udisks made here: its objects on the other
//! end of a socket, as the real one's are on the bus. No drive of this machine is
//! touched.

use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use zbus::interface;

use super::*;

/// What is done to the udisks made here, and what it does then.
#[derive(Default)]
struct State {
    /// The methods called, by the end of their object's path.
    called: Vec<String>,
    /// What is mounted, by the end of its object's path.
    mounted: Vec<&'static str>,
    /// The program of the user's that keeps everything mounted in use.
    busy: bool,
}

type Shared = Arc<Mutex<State>>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    DeviceBusy(String),
    NotMounted(String),
}

type Options = HashMap<String, OwnedValue>;

struct Block {
    label: &'static str,
    drive: &'static str,
    encrypted: &'static str,
    system: bool,
}

fn object(name: &str) -> OwnedObjectPath {
    let path = match name {
        "/" => name.to_string(),
        name => format!("{ROOT}/{name}"),
    };
    path.try_into().unwrap()
}

#[interface(name = "org.freedesktop.UDisks2.Block")]
impl Block {
    #[zbus(property)]
    fn id_label(&self) -> &str {
        self.label
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        16_000_000_000
    }
    #[zbus(property)]
    fn drive(&self) -> OwnedObjectPath {
        object(self.drive)
    }
    #[zbus(property)]
    fn crypto_backing_device(&self) -> OwnedObjectPath {
        object(self.encrypted)
    }
    #[zbus(property)]
    fn hint_system(&self) -> bool {
        self.system
    }
    #[zbus(property)]
    fn hint_ignore(&self) -> bool {
        false
    }
}

struct Filesystem(&'static str, Shared);

#[interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl Filesystem {
    #[zbus(property)]
    fn mount_points(&self) -> Vec<Vec<u8>> {
        let mounted = self.1.lock().unwrap().mounted.contains(&self.0);
        let at = format!("/run/media/me/{}\0", self.0);
        mounted.then(|| at.into_bytes()).into_iter().collect()
    }
    fn mount(&self, _options: Options) -> String {
        let mut state = self.1.lock().unwrap();
        state.called.push(format!("Mount {}", self.0));
        state.mounted.push(self.0);
        format!("/run/media/me/{}", self.0)
    }
    fn unmount(&self, _options: Options) -> Result<(), Refused> {
        let mut state = self.1.lock().unwrap();
        state.called.push(format!("Unmount {}", self.0));
        if state.busy {
            return Err(Refused::DeviceBusy("target is busy".into()));
        }
        if !state.mounted.contains(&self.0) {
            return Err(Refused::NotMounted("not mounted".into()));
        }
        state.mounted.retain(|name| *name != self.0);
        Ok(())
    }
}

struct Encrypted(Shared);

#[interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl Encrypted {
    fn lock(&self, _options: Options) {
        self.0.lock().unwrap().called.push("Lock".into());
    }
}

struct Drive {
    ejectable: bool,
    can_power_off: bool,
    holds: &'static [&'static str],
    state: Shared,
}

#[interface(name = "org.freedesktop.UDisks2.Drive")]
impl Drive {
    #[zbus(property)]
    fn ejectable(&self) -> bool {
        self.ejectable
    }
    #[zbus(property)]
    fn can_power_off(&self) -> bool {
        self.can_power_off
    }
    #[zbus(property)]
    fn media_compatibility(&self) -> Vec<String> {
        self.holds.iter().map(|kind| kind.to_string()).collect()
    }
    #[zbus(property)]
    fn connection_bus(&self) -> &str {
        "usb"
    }
    fn eject(&self, _options: Options) {
        self.state.lock().unwrap().called.push("Eject".into());
    }
    fn power_off(&self, _options: Options) {
        self.state.lock().unwrap().called.push("PowerOff".into());
    }
}

/// A stick in two parts, a card in a reader, an encrypted disk that is
/// unlocked, and a disk of the computer's own. The connection has to be kept
/// for as long as it is asked.
fn udisks(mounted: &[&'static str]) -> (Udisks, Shared, Connection) {
    let state = Shared::default();
    state.lock().unwrap().mounted = mounted.to_vec();
    let (here, there) = UnixStream::pair().unwrap();
    let drive = |ejectable, can_power_off, holds| Drive {
        ejectable,
        can_power_off,
        holds,
        state: state.clone(),
    };
    let block = |label, drive, encrypted, system| Block {
        label,
        drive,
        encrypted,
        system,
    };
    let serving = Builder::async_io_unix_stream(there)
        .server(zbus::Guid::generate())
        .unwrap()
        .p2p()
        .serve_at(ROOT, zbus::fdo::ObjectManager)
        .and_then(|it| it.serve_at(object("stick"), drive(true, true, &["thumb"])))
        .and_then(|it| it.serve_at(object("reader"), drive(true, true, &["flash_sd"])))
        .and_then(|it| it.serve_at(object("disk"), drive(false, true, &[])))
        .and_then(|it| it.serve_at(object("a"), block("A", "stick", "/", false)))
        .and_then(|it| it.serve_at(object("a"), Filesystem("a", state.clone())))
        .and_then(|it| it.serve_at(object("b"), block("", "stick", "/", false)))
        .and_then(|it| it.serve_at(object("b"), Filesystem("b", state.clone())))
        .and_then(|it| it.serve_at(object("card"), block("CARD", "reader", "/", false)))
        .and_then(|it| it.serve_at(object("card"), Filesystem("card", state.clone())))
        .and_then(|it| it.serve_at(object("locked"), block("", "disk", "/", false)))
        .and_then(|it| it.serve_at(object("locked"), Encrypted(state.clone())))
        .and_then(|it| it.serve_at(object("opened"), block("SAFE", "/", "locked", true)))
        .and_then(|it| it.serve_at(object("opened"), Filesystem("opened", state.clone())))
        .and_then(|it| it.serve_at(object("own"), block("own", "/", "/", true)))
        .and_then(|it| it.serve_at(object("own"), Filesystem("own", state.clone())))
        .unwrap();
    // Each end waits for the other as they are connected.
    let serving = std::thread::spawn(move || serving.build().unwrap());
    let asking = Builder::async_io_unix_stream(here).p2p().build().unwrap();
    (Udisks(asking), state, serving.join().unwrap())
}

fn id(name: &str) -> String {
    object(name).to_string()
}

fn called(state: &Shared) -> Vec<String> {
    state.lock().unwrap().called.clone()
}

#[test]
fn what_can_be_mounted_is_read() {
    let (udisks, _state, _serving) = udisks(&["a"]);
    let volumes = udisks.volumes().unwrap();
    let ids: Vec<_> = volumes.iter().map(|volume| &*volume.id).collect();
    let all = ["a", "b", "card", "opened", "own"].map(id);
    assert_eq!(ids, all, "not what is only encrypted, nor the drives");
    assert_eq!(volumes[0].label.as_deref(), Some("A"));
    assert_eq!(volumes[0].mounted, [Path::new("/run/media/me/a")]);
    assert_eq!(volumes[0].icon, "usb");
    assert_eq!(
        (&volumes[1].label, volumes[1].size),
        (&None, 16_000_000_000)
    );
    assert_eq!(volumes[1].mounted, Vec::<PathBuf>::new());
    let opened = &volumes[3];
    assert_eq!(opened.drive, Some(id("disk")), "of what it is stored in");
    assert_eq!(opened.encrypted, Some(id("locked")));
    assert!(!opened.system, "as what it is stored in is not");
    assert!(volumes[4].system);
}

#[test]
fn a_drive_is_mounted_and_a_failure_is_said() {
    let (udisks, state, _serving) = udisks(&[]);
    let at = udisks.mount(&id("a"));
    assert_eq!(at, Ok("/run/media/me/a".into()));
    assert_eq!(called(&state), ["Mount a"]);
    assert!(udisks.mount(&id("gone")).is_err());
}

#[test]
fn a_drive_is_turned_off_once_nothing_on_it_is_mounted() {
    let (udisks, state, _serving) = udisks(&["a", "b"]);
    assert_eq!(
        udisks.eject(&id("a")),
        Ok(Ejected::PartStillMounted(vec!["/run/media/me/b".into()]))
    );
    assert_eq!(udisks.eject(&id("b")), Ok(Ejected::Safe));
    assert_eq!(called(&state), ["Unmount a", "Unmount b", "PowerOff"]);
}

#[test]
fn a_card_is_put_out_and_its_reader_stays() {
    let (udisks, state, _serving) = udisks(&["card"]);
    assert_eq!(udisks.eject(&id("card")), Ok(Ejected::Safe));
    assert_eq!(called(&state), ["Unmount card", "Eject"]);
}

#[test]
fn an_encrypted_drive_is_locked_again() {
    let (udisks, state, _serving) = udisks(&["opened"]);
    assert_eq!(udisks.eject(&id("opened")), Ok(Ejected::Safe));
    assert_eq!(called(&state), ["Unmount opened", "Lock", "PowerOff"]);
}

#[test]
fn a_drive_in_use_stays_as_it_is() {
    let (udisks, state, _serving) = udisks(&["a"]);
    state.lock().unwrap().busy = true;
    assert!(matches!(udisks.eject(&id("a")), Err(EjectError::InUse(_))));
    assert_eq!(called(&state), ["Unmount a"], "and nothing more");
    assert_eq!(
        udisks.eject(&id("gone")),
        Err(EjectError::Failed("it is not there any more".into()))
    );
}

#[test]
fn a_change_is_told_of() {
    let (udisks, _state, serving) = udisks(&[]);
    let (wake, woken) = flume::bounded(1);
    // On a socket of its own there is no bus to say who sent it.
    let changes = MessageIterator::from(&udisks.0);
    tell(changes, wake).unwrap();
    serving
        .object_server()
        .at(object("new"), Encrypted(Shared::default()))
        .unwrap();
    assert!(woken.recv_timeout(Duration::from_secs(5)).is_ok());
}

/// A program in a folder on a drive, or with a file on it open, is named.
#[test]
fn programs_that_use_a_folder_are_named() {
    let dir = crate::scratch::TempDir::new("in-use");
    let dir = dir.canonicalize().unwrap();
    assert_eq!(programs_in(&dir), Vec::<String>::new());
    std::fs::write(dir.join("file"), "").unwrap();
    let _open = std::fs::File::open(dir.join("file")).unwrap();
    let own = std::fs::read_to_string("/proc/self/comm").unwrap();
    // Beside any that another test is just starting, which has it open too.
    assert!(programs_in(&dir).contains(&own.trim().to_string()));
}
