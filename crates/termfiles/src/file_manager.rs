//! termfiles as the desktop's file manager: `termfiles file-manager serve`
//! answers `org.freedesktop.FileManager1` on the session bus, as Dolphin and
//! Nautilus do, so what asks the desktop to show a folder or a file opens a
//! termfiles window on it: xdg-desktop-portal's `OpenDirectory` (which Zed's
//! Reveal in File Manager goes through) asks this first, and so do
//! applications that call it themselves.
//!
//! Each call starts `termfiles <folder>`, or `termfiles --reveal <item>`, a
//! window of its own, as starting termfiles by hand would; the service only
//! hands the paths on. D-Bus starts it when it is called and nothing has the
//! name, from a service file (see the README), and it ends once [`IDLE`]
//! has gone by with no call, so nothing is left running between them. It
//! has to be a process on the bus at all because D-Bus hands the call to
//! whatever has the name, and only starts a program, with no arguments, to
//! take it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::interface;

/// The bus name the spec gives the file manager.
const NAME: &str = "org.freedesktop.FileManager1";
/// The object the spec puts its interface at.
const OBJECT: &str = "/org/freedesktop/FileManager1";
/// How long the service waits for another call before it ends.
const IDLE: Duration = Duration::from_secs(10);

/// Answer as the file manager until [`IDLE`] goes by with no call. An error
/// when the session bus cannot be reached, or another file manager has the
/// name already.
pub fn serve() -> Result<(), String> {
    let program = std::env::current_exe()
        .map_err(|err| format!("cannot tell where termfiles itself is: {err}"))?;
    let last_call = Arc::new(Mutex::new(Instant::now()));
    let file_manager = FileManager {
        program,
        last_call: last_call.clone(),
    };
    let cannot = |err: zbus::Error| format!("cannot answer as {NAME} on the session bus: {err}");
    let connection = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.serve_at(OBJECT, file_manager))
        .and_then(|builder| builder.build())
        .map_err(cannot)?;
    // The name once the object is there to answer: taken, or not at all,
    // as waiting in line behind another file manager would answer nothing.
    let reply = connection
        .request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())
        .map_err(cannot)?;
    if !matches!(
        reply,
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner
    ) {
        return Err(format!("{NAME} is another program's on the session bus"));
    }
    // The connection answers on threads of its own; this one only waits.
    // Dropping `connection` gives the name up, for D-Bus to start this
    // again.
    loop {
        let last = *last_call
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match idle_left(last, Instant::now()) {
            Some(left) => std::thread::sleep(left),
            None => return Ok(()),
        }
    }
}

/// How much longer to wait for a call, the last at `last`; `None` once
/// [`IDLE`] has gone by.
fn idle_left(last: Instant, now: Instant) -> Option<Duration> {
    IDLE.checked_sub(now.saturating_duration_since(last))
        .filter(|left| !left.is_zero())
}

/// The interface, starting this same termfiles for each window.
struct FileManager {
    program: PathBuf,
    /// When it was last called, for [`serve`] to end once it is not.
    last_call: Arc<Mutex<Instant>>,
}

#[interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    /// Open each of the folders, a window each.
    fn show_folders(&self, uris: Vec<String>, startup_id: String) {
        self.called();
        for folder in paths(&uris) {
            self.open(&folder, false, &startup_id);
        }
    }

    /// Show each item in the folder it is in, the cursor on it: a window a
    /// folder, on the first of its items asked for.
    fn show_items(&self, uris: Vec<String>, startup_id: String) {
        self.called();
        for item in one_a_folder(paths(&uris)) {
            self.open(&item, true, &startup_id);
        }
    }

    /// termfiles shows no properties: the items are shown, as `ShowItems`
    /// shows them.
    fn show_item_properties(&self, uris: Vec<String>, startup_id: String) {
        self.show_items(uris, startup_id);
    }
}

impl FileManager {
    /// Note a call, to wait [`IDLE`] again from now.
    fn called(&self) {
        *self
            .last_call
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
    }

    /// Start a window on `path`, waiting for it on a thread of its own so it
    /// leaves no zombie behind.
    fn open(&self, path: &Path, reveal: bool, startup_id: &str) {
        match open_command(&self.program, path, reveal, startup_id).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(err) => eprintln!(
                "termfiles: cannot start a window on {}: {err}",
                path.display()
            ),
        }
    }
}

/// `program` started on `path` (`--reveal` to show it in its folder), with
/// the startup id the caller passed, for the desktop to hand the new window
/// the focus.
fn open_command(program: &Path, path: &Path, reveal: bool, startup_id: &str) -> Command {
    let mut command = Command::new(program);
    if reveal {
        command.arg("--reveal");
    }
    command.arg(path);
    if !startup_id.is_empty() {
        command
            .env("XDG_ACTIVATION_TOKEN", startup_id)
            .env("DESKTOP_STARTUP_ID", startup_id);
    }
    command
}

/// The local paths `uris` name: `file://` URIs, percent-decoded. Any other
/// is left out, there being nothing of it to show.
fn paths(uris: &[String]) -> Vec<PathBuf> {
    uris.iter()
        .filter_map(|uri| url::Url::parse(uri).ok())
        .filter(|url| url.scheme() == "file")
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

/// `items` with only the first of each folder's kept, in their order: a
/// window shows one folder, its cursor on one item.
fn one_a_folder(items: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    items
        .into_iter()
        .filter(|item| {
            let folder = item.parent().map(Path::to_path_buf).unwrap_or_default();
            let first = !folders.contains(&folder);
            if first {
                folders.push(folder);
            }
            first
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_uri_is_a_path_and_anything_else_is_left_out() {
        let uris = [
            "file:///home/me/a%20note.md",
            "file:///home/me/",
            "https://example.com/x",
            "not a uri",
        ]
        .map(String::from);
        assert_eq!(
            paths(&uris),
            [
                PathBuf::from("/home/me/a note.md"),
                PathBuf::from("/home/me/")
            ]
        );
    }

    #[test]
    fn items_in_one_folder_open_one_window() {
        let items = ["/a/one", "/b/two", "/a/three", "/b"].map(PathBuf::from);
        assert_eq!(
            one_a_folder(items.to_vec()),
            ["/a/one", "/b/two", "/b"].map(PathBuf::from),
            "/b is in /, a folder of its own"
        );
    }

    #[test]
    fn the_service_waits_from_its_last_call() {
        let last = Instant::now();
        assert_eq!(idle_left(last, last), Some(IDLE));
        assert_eq!(
            idle_left(last, last + Duration::from_secs(4)),
            Some(IDLE - Duration::from_secs(4))
        );
        assert_eq!(idle_left(last, last + IDLE), None, "ended");
        assert_eq!(idle_left(last, last + IDLE * 2), None);
    }

    #[test]
    fn a_window_is_started_on_the_path_with_the_startup_id() {
        let command = open_command(
            Path::new("/bin/termfiles"),
            Path::new("/a/one"),
            true,
            "tok",
        );
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--reveal", "/a/one"]);
        let envs: Vec<_> = command
            .get_envs()
            .map(|(key, value)| (key.to_owned(), value.map(|value| value.to_owned())))
            .collect();
        assert!(envs.contains(&("XDG_ACTIVATION_TOKEN".into(), Some("tok".into()))));

        let plain = open_command(Path::new("/bin/termfiles"), Path::new("/a"), false, "");
        assert_eq!(plain.get_args().collect::<Vec<_>>(), ["/a"]);
        assert_eq!(plain.get_envs().count(), 0, "no startup id, none passed");
    }
}
