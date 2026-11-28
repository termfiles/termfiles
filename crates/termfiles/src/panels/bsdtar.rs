//! Running libarchive's `bsdtar`, which makes archives ([`super::compress`])
//! and takes them apart ([`super::extract`]), on a pty of its own.
//!
//! bsdtar asks an encrypted archive's password on its controlling terminal
//! ("Enter passphrase:"), or takes one on its command line (`--passphrase`),
//! where any user's `ps` can read it while it runs; it reads none from its
//! environment. So it is run on a pty, as the leader of a session of its
//! own, and the password typed at its prompt, which does not echo it: it is
//! in no command line and no environment. Making an archive asks it once.
//! Taking one apart asks again when the one given is wrong: that second
//! prompt is how a wrong password is told, and it is answered by stopping
//! bsdtar. One asked with no password to give is stopped too.

use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::Path;

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

/// bsdtar, at the path the flake built in, or else on `PATH`.
pub(super) const BSDTAR: &str = match option_env!("TERMFILES_BSDTAR") {
    Some(path) => path,
    None => "bsdtar",
};

/// What bsdtar prints to ask a password.
const PROMPT: &str = "Enter passphrase:";

/// Why bsdtar did not do what it was asked.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failed {
    /// A password is needed, and none was given.
    NeedsPassword,
    /// The password given is not the archive's.
    WrongPassword,
    /// There is no bsdtar to run.
    Missing,
    /// Anything else: what bsdtar said of it.
    Other(String),
}

/// Run bsdtar with `args` in `cwd`, typing `password` when it asks one.
/// Blocks until it is done.
pub(super) fn run(args: &[OsString], cwd: &Path, password: Option<&str>) -> Result<(), Failed> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 200,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| Failed::Other(format!("no pty for bsdtar: {err}")))?;
    let mut command = CommandBuilder::new(BSDTAR);
    command.args(args);
    command.cwd(cwd);
    let mut child = pair.slave.spawn_command(command).map_err(|err| {
        if err.to_string().contains("No such file") {
            Failed::Missing
        } else {
            Failed::Other(format!("bsdtar: {err}"))
        }
    })?;
    // Only bsdtar's end stays open: once it is gone, a read gives no more.
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|err| Failed::Other(err.to_string()))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|err| Failed::Other(err.to_string()))?;

    let mut said = String::new();
    let mut asked = 0;
    let mut buf = [0u8; 4096];
    let stopped = loop {
        let read = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break None,
            Ok(read) => read,
        };
        said.push_str(&String::from_utf8_lossy(&buf[..read]));
        let prompts = said.matches(PROMPT).count();
        if prompts == asked {
            continue;
        }
        asked = prompts;
        match password {
            None => break Some(Failed::NeedsPassword),
            Some(_) if asked > 1 => break Some(Failed::WrongPassword),
            Some(password) => {
                let typed = writer
                    .write_all(password.as_bytes())
                    .and_then(|()| writer.write_all(b"\n"))
                    .and_then(|()| writer.flush());
                if let Err(err) = typed {
                    let why = format!("cannot give bsdtar the password: {err}");
                    break Some(Failed::Other(why));
                }
            }
        }
    };
    if let Some(stopped) = stopped {
        let _ = child.kill();
        let _ = child.wait();
        return Err(stopped);
    }
    let status = child.wait().map_err(|err| Failed::Other(err.to_string()))?;
    if status.success() {
        return Ok(());
    }
    // A password that got past the first check but not the data's.
    if said.contains("Incorrect passphrase") {
        return Err(if password.is_some() {
            Failed::WrongPassword
        } else {
            Failed::NeedsPassword
        });
    }
    // The first line that says what went wrong: the last is often only that
    // bsdtar is ending for it.
    let why = said
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.contains("Error exit delayed"))
        .unwrap_or("bsdtar failed");
    Err(Failed::Other(why.to_string()))
}
