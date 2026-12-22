//! udisks (`org.freedesktop.UDisks2` on the system bus), the service desktops
//! mount drives by: what it knows of the drives, and asking it to mount and
//! eject one. Whether the user may is its to say, asking for a password where
//! it wants one.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use termfiles_protocol::drives::{EjectError, Ejected};
use zbus::MatchRule;
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, MessageIterator};
use zbus::fdo::ManagedObjects;
use zbus::names::OwnedInterfaceName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const NAME: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

/// How long udisks may take to say what drives there are. Mounting and
/// ejecting have no limit: what was written to a slow drive may take minutes to
/// be on it.
const ANSWER_IN: Duration = Duration::from_secs(20);

/// Something udisks can mount.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// Its object.
    pub id: String,
    pub label: Option<String>,
    pub size: u64,
    pub icon: &'static str,
    /// Everywhere it is mounted.
    pub mounted: Vec<PathBuf>,
    /// Whether it is the computer's own, and not the user's to come and go.
    pub system: bool,
    /// The object of the drive it is on, if it is on one.
    pub drive: Option<String>,
    /// The object it is encrypted in, which is locked again as it is ejected.
    pub encrypted: Option<String>,
}

/// How a drive is let go of once nothing on it is mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LetGo {
    /// Put the disc or the card out. The drive stays, for the next one.
    Eject,
    /// Turn the drive off.
    PowerOff,
}

/// A connection to udisks.
pub struct Udisks(Connection);

impl Udisks {
    /// To ask it for something.
    pub fn new() -> zbus::Result<Self> {
        Builder::system()?.build().map(Self)
    }

    /// To ask it what drives there are, again and again.
    pub fn to_watch() -> zbus::Result<Self> {
        let builder = Builder::system()?.method_timeout(ANSWER_IN);
        builder.build().map(Self)
    }

    /// Say in `wake` whenever udisks says that something changed, from a
    /// thread of its own.
    pub fn watch(&self, wake: flume::Sender<()>) -> zbus::Result<()> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)?
            .path_namespace(ROOT)?
            .build();
        let changes = MessageIterator::for_match_rule(rule, &self.0, None)?;
        tell(changes, wake)
    }

    /// Everything that can be mounted.
    pub fn volumes(&self) -> zbus::Result<Vec<Volume>> {
        self.objects().map(|objects| volumes_of(&objects))
    }

    /// Mount the volume `id`; where it is then.
    pub fn mount(&self, id: &str) -> Result<PathBuf, String> {
        let done = self.call(id, FILESYSTEM, "Mount");
        match done.and_then(|reply| reply.body().deserialize::<String>()) {
            Ok(at) => Ok(at.into()),
            Err(err) => Err(said(&err)),
        }
    }

    /// Unmount the volume `id`, and let the drive it is on go, so that it can
    /// be unplugged: turned off, or the disc or card put out, whichever it can.
    /// Not while another volume on it is mounted.
    pub fn eject(&self, id: &str) -> Result<Ejected, EjectError> {
        let failed = |err: zbus::Error| EjectError::Failed(said(&err));
        let volumes = self.volumes().map_err(failed)?;
        let volume = { volumes.iter().find(|volume| volume.id == id) }
            .ok_or_else(|| EjectError::Failed("it is not there any more".into()))?;
        for at in &volume.mounted {
            match self.call(id, FILESYSTEM, "Unmount") {
                Ok(_) => {}
                Err(err) if is(&err, "NotMounted") => break,
                Err(err) if is(&err, "DeviceBusy") => {
                    return Err(EjectError::InUse(programs_in(at)));
                }
                Err(err) => return Err(failed(err)),
            }
        }
        let after = |err: zbus::Error| {
            EjectError::Failed(format!(
                "it is unmounted, but could not be turned off: {}",
                said(&err)
            ))
        };
        if let Some(encrypted) = &volume.encrypted {
            self.call(encrypted, ENCRYPTED, "Lock").map_err(after)?;
        }
        let Some(drive) = &volume.drive else {
            return Ok(Ejected::Safe);
        };
        let objects = self.objects().map_err(after)?;
        let still: Vec<PathBuf> = { volumes_of(&objects).into_iter() }
            .filter(|other| other.drive.as_ref() == Some(drive))
            .flat_map(|other| other.mounted)
            .collect();
        if !still.is_empty() {
            return Ok(Ejected::PartStillMounted(still));
        }
        let done = match Properties::of(&objects, drive, DRIVE).and_then(|drive| let_go(&drive)) {
            Some(LetGo::Eject) => self.call(drive, DRIVE, "Eject"),
            Some(LetGo::PowerOff) => self.call(drive, DRIVE, "PowerOff"),
            // Unmounted is all it can be.
            None => return Ok(Ejected::Safe),
        };
        done.map(|_| Ejected::Safe).map_err(after)
    }

    fn objects(&self) -> zbus::Result<ManagedObjects> {
        let manager = Some("org.freedesktop.DBus.ObjectManager");
        let reply = self
            .0
            .call_method(Some(NAME), ROOT, manager, "GetManagedObjects", &())?;
        reply.body().deserialize()
    }

    /// Call one of udisks' own methods, which each take a table of options,
    /// here none.
    fn call(&self, object: &str, interface: &str, method: &str) -> zbus::Result<zbus::Message> {
        let options = HashMap::<&str, Value>::new();
        self.0
            .call_method(Some(NAME), object, Some(interface), method, &(options,))
    }
}

/// Say in `wake` whenever one of `changes` is heard, on a thread of its own.
fn tell(changes: MessageIterator, wake: flume::Sender<()>) -> zbus::Result<()> {
    std::thread::Builder::new()
        .name("termfiles-udisks".into())
        .spawn(move || {
            for _ in changes {
                if wake.is_disconnected() {
                    return;
                }
                // Full: it is to be looked at anyway.
                let _ = wake.try_send(());
            }
        })
        .map_err(|err| zbus::Error::InputOutput(err.into()))?;
    Ok(())
}

/// Whether udisks failed with its own error `kind`.
fn is(err: &zbus::Error, kind: &str) -> bool {
    matches!(err, zbus::Error::MethodError(name, ..)
        if name.strip_prefix("org.freedesktop.UDisks2.Error.") == Some(kind))
}

/// What went wrong, in udisks' words where it has some.
fn said(err: &zbus::Error) -> String {
    match err {
        _ if is(err, "NotAuthorizedDismissed") => "the password was not given".into(),
        zbus::Error::MethodError(_, Some(words), _) => words.clone(),
        err => err.to_string(),
    }
}

/// The properties of one interface of an object.
struct Properties<'a>(&'a HashMap<String, OwnedValue>);

impl<'a> Properties<'a> {
    /// Those of `object`'s `interface`, if it has it.
    fn of(objects: &'a ManagedObjects, object: &str, interface: &str) -> Option<Self> {
        let interfaces = { objects.iter() }
            .find(|(path, _)| path.as_str() == object)?
            .1;
        Self::among(interfaces, interface)
    }

    fn among(
        interfaces: &'a HashMap<OwnedInterfaceName, HashMap<String, OwnedValue>>,
        interface: &str,
    ) -> Option<Self> {
        { interfaces.iter() }
            .find(|(name, _)| name.as_str() == interface)
            .map(|(_, properties)| Self(properties))
    }

    fn get<T: TryFrom<OwnedValue>>(&self, name: &str) -> Option<T> {
        self.0.get(name)?.try_clone().ok()?.try_into().ok()
    }

    fn is(&self, name: &str) -> bool {
        self.get(name) == Some(true)
    }

    /// The object `name` gives, `/` being none.
    fn object(&self, name: &str) -> Option<String> {
        let object: OwnedObjectPath = self.get(name)?;
        (object.as_str() != "/").then(|| object.to_string())
    }
}

/// Everything among udisks' `objects` that can be mounted, in the order of
/// their names, since they are in none.
fn volumes_of(objects: &ManagedObjects) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = objects
        .iter()
        .filter_map(|(id, interfaces)| {
            let block = Properties::among(interfaces, BLOCK)?;
            let filesystem = Properties::among(interfaces, FILESYSTEM)?;
            // One that is encrypted is on the drive of what it is stored in,
            // which it does not say itself.
            let encrypted = block.object("CryptoBackingDevice");
            let stored = encrypted
                .as_ref()
                .and_then(|on| Properties::of(objects, on, BLOCK));
            let on = stored.as_ref().unwrap_or(&block);
            let drive = on.object("Drive");
            let kind = drive
                .as_ref()
                .and_then(|drive| Properties::of(objects, drive, DRIVE));
            let mounted: Vec<Vec<u8>> = filesystem.get("MountPoints").unwrap_or_default();
            Some(Volume {
                id: id.to_string(),
                label: block
                    .get("IdLabel")
                    .filter(|label: &String| !label.is_empty()),
                size: block.get("Size").unwrap_or_default(),
                icon: icon(kind.as_ref()),
                mounted: mounted.into_iter().map(path).collect(),
                system: [&block, on].iter().any(|block| block.is("HintIgnore"))
                    || on.is("HintSystem"),
                drive,
                encrypted,
            })
        })
        .collect();
    volumes.sort_by(|a, b| a.id.cmp(&b.id));
    volumes
}

/// A path as udisks writes it: its bytes, and a zero after them.
fn path(mut bytes: Vec<u8>) -> PathBuf {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    std::ffi::OsString::from_vec(bytes).into()
}

/// The Lucide icon of what is in `drive`.
fn icon(drive: Option<&Properties>) -> &'static str {
    match drive {
        Some(drive) if drive.is("Optical") => "disc",
        Some(drive) if drive.get("ConnectionBus") == Some("usb".to_string()) => "usb",
        _ => "hard-drive",
    }
}

/// How `drive` is let go of: a disc and a card are put out, their drive
/// staying for the next, and anything else is turned off; whichever of the two
/// it can, if only one.
fn let_go(drive: &Properties) -> Option<LetGo> {
    let ejects = drive.is("Ejectable").then_some(LetGo::Eject);
    let turns_off = drive.is("CanPowerOff").then_some(LetGo::PowerOff);
    let holds: Vec<String> = drive.get("MediaCompatibility").unwrap_or_default();
    let is_reader = drive.is("Optical") || holds.iter().any(|kind| kind.starts_with("flash"));
    if is_reader {
        ejects
    } else {
        turns_off.or(ejects)
    }
}

/// The names of the user's programs that keep what is mounted at `at` in use:
/// in a folder on it, or with a file on it open. Those of others cannot be
/// looked at.
fn programs_in(at: &Path) -> Vec<String> {
    let on_it = |link: PathBuf| std::fs::read_link(link).is_ok_and(|to| to.starts_with(at));
    let mut names: Vec<String> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .map(|process| process.path())
        .filter(|process| {
            ["cwd", "root", "exe"]
                .iter()
                .any(|link| on_it(process.join(link)))
                || std::fs::read_dir(process.join("fd"))
                    .is_ok_and(|open| open.flatten().any(|file| on_it(file.path())))
        })
        .filter_map(|process| std::fs::read_to_string(process.join("comm")).ok())
        .map(|name| name.trim().to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
#[path = "udisks_tests.rs"]
mod tests;
