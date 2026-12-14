//! Opening a file, or a link in a terminal, with the application the desktop
//! has for it: `xdg-open` on Linux and the BSDs, `open` on macOS.
//!
//! The opener is started at once, so a missing one is known at once; what
//! it says of the file comes later, when it exits. `xdg-open` returns as
//! soon as it has handed the file on for most desktops, but runs a terminal
//! program in its own place, so it is waited for on a thread of its own,
//! not on the UI's.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

pub use termfiles_protocol::OPENER;
use termfiles_protocol::work::Target;
use termfiles_terminal_protocol::HYPERLINK_SCHEMES;
use url::Url;

/// How much of an address a message names it by.
const NAMED_BY: usize = 60;

/// What to open for `address`, which a program in a terminal printed, and so
/// nothing to trust: refused unless its scheme is one of
/// [`HYPERLINK_SCHEMES`]. A `file:` address is the file it names, which
/// opens as that file does from a file pane; one naming another machine is
/// refused, not taken for the file of that path on this one.
///
/// Nor is a path with a control character in it taken, which the address can
/// hold encoded: the link can be dragged to a terminal, which types its path,
/// and a line editor without bracketed paste would take the character for a
/// key, to clear the line or run it.
pub fn target_of(address: &str) -> Result<Target, String> {
    let refused = |why: &str| format!("cannot open {}: {why}", short(address));
    let mut url = Url::parse(address).map_err(|err| refused(&err.to_string()))?;
    if !HYPERLINK_SCHEMES.contains(&url.scheme()) {
        return Err(refused("links of this kind are not opened"));
    }
    if url.scheme() != "file" {
        return Ok(Target::Address(address.to_owned()));
    }
    // `ls --hyperlink` and shells put this machine's own name in.
    if let Some(host) = url.host_str() {
        let here = nix::unistd::gethostname().unwrap_or_default();
        if !here.eq_ignore_ascii_case(host) {
            return Err(refused("it is on another machine"));
        }
        url.set_host(Some("localhost"))
            .map_err(|err| refused(&err.to_string()))?;
    }
    let path = url
        .to_file_path()
        .map_err(|()| refused("it names no file"))?;
    if path.to_string_lossy().chars().any(char::is_control) {
        return Err(refused("its path has a control character in it"));
    }
    Ok(Target::File(path))
}

/// The start of `address`, to name it by in a message.
fn short(address: &str) -> String {
    match address.char_indices().nth(NAMED_BY) {
        Some((end, _)) => format!("{}…", &address[..end]),
        None => address.to_owned(),
    }
}

/// Open `target` with `command` (see [`OPENER`]): a program, and any
/// arguments to give it before the target, split on spaces. No shell is in
/// between: the target is one argument, whatever it holds. `done` is called
/// from another thread with an error to show if it could not. Fails at once
/// when the program cannot be started.
pub fn open_with(
    command: &str,
    target: &Target,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    let (argument, name): (&OsStr, String) = match target {
        Target::File(path) => (
            path.as_os_str(),
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
        ),
        Target::Address(address) => (address.as_ref(), short(address)),
    };
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or(OPENER);
    let child = Command::new(program)
        .args(words)
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("cannot open {name}: {program}: {err}"))?;
    let (program, waited) = (program.to_owned(), name.clone());
    std::thread::Builder::new()
        .name("termfiles-opener".into())
        .spawn(move || {
            let name = waited;
            let outcome = match child.wait_with_output() {
                Ok(output) if output.status.success() => Ok(()),
                Ok(output) => {
                    let said = String::from_utf8_lossy(&output.stderr);
                    let said = said.lines().rev().find(|line| !line.trim().is_empty());
                    Err(match said {
                        Some(said) => format!("cannot open {name}: {}", said.trim()),
                        None => {
                            format!("cannot open {name}: {program} ended with {}", output.status)
                        }
                    })
                }
                Err(err) => Err(format!("cannot open {name}: {program}: {err}")),
            };
            done(outcome);
        })
        .map_err(|err| format!("cannot open {name}: {err}"))?;
    Ok(())
}

/// Start an application chosen for a file: `argv`, a program and its
/// arguments with the file among them (`crate::apps::DesktopApp::command_for`).
/// Only a failure to start is reported: the application runs on as long as
/// the user keeps it, and how it ends is its own business. A thread of its
/// own waits for it, so it does not linger as a zombie.
pub fn launch(argv: &[String], file_name: &str) -> Result<(), String> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| format!("cannot open {file_name}: no command"))?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("cannot open {file_name}: {program}: {err}"))?;
    let _ = std::thread::Builder::new()
        .name("termfiles-app".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn open(program: &str, path: &str) -> Result<Result<(), String>, String> {
        let (tx, rx) = mpsc::channel();
        open_with(program, &Target::File(path.into()), move |outcome| {
            let _ = tx.send(outcome);
        })?;
        Ok(rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the opener ended"))
    }

    #[test]
    fn an_opener_that_succeeds_is_quiet() {
        assert_eq!(open("true", "/tmp/a file"), Ok(Ok(())));
    }

    #[test]
    fn an_opener_that_fails_says_so_with_its_last_line() {
        let dir = crate::scratch::TempDir::new("opener");
        let script = dir.join("opener.sh");
        // Run by `sh`, not executed itself: a file just written can still be
        // open for writing in a child another test is forking, which makes
        // executing it fail with ETXTBSY.
        std::fs::write(&script, "echo 'no application for it' >&2\nexit 3\n").unwrap();

        let outcome = open(&format!("sh {}", script.display()), "/tmp/photo.png");
        assert_eq!(
            outcome,
            Ok(Err("cannot open photo.png: no application for it".into()))
        );
        assert_eq!(
            open("false", "/tmp/photo.png"),
            Ok(Err(
                "cannot open photo.png: false ended with exit status: 1".into()
            ))
        );
    }

    #[test]
    fn an_opener_can_carry_arguments() {
        // `test -e PATH`: true for a path that is there.
        assert_eq!(open("test -e", "/tmp"), Ok(Ok(())));
    }

    #[test]
    fn a_launched_application_runs_with_its_arguments() {
        let dir = crate::scratch::TempDir::new("launch");
        let made = dir.join("made");
        let argv = ["touch".to_string(), made.display().to_string()];
        launch(&argv, "x").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !made.exists() {
            assert!(std::time::Instant::now() < deadline, "touch never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
        let err = launch(&["termfiles-no-such-app".into()], "x").unwrap_err();
        assert!(
            err.starts_with("cannot open x: termfiles-no-such-app:"),
            "{err}"
        );
    }

    #[test]
    fn an_address_is_given_to_the_opener_as_it_is() {
        // `test ADDRESS = ADDRESS`: one argument, nothing in it expanded.
        let address = "https://a.org/$(id);'x'&b=*";
        let target = target_of(address).unwrap();
        assert_eq!(target, Target::Address(address.into()));
        let (tx, rx) = mpsc::channel();
        open_with(&format!("test {address} ="), &target, move |outcome| {
            let _ = tx.send(outcome);
        })
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Ok(())));
    }

    #[test]
    fn a_file_address_is_the_file_on_this_machine() {
        let file = |path: &str| Ok(Target::File(path.into()));
        assert_eq!(target_of("file:///tmp/a%20b#12"), file("/tmp/a b"));
        assert_eq!(target_of("file://localhost/tmp/a"), file("/tmp/a"));
        let here = nix::unistd::gethostname().unwrap();
        let here = format!("file://{}/tmp/a", here.to_string_lossy());
        assert_eq!(target_of(&here), file("/tmp/a"));
        assert_eq!(
            target_of("file://elsewhere.invalid/tmp/a"),
            Err("cannot open file://elsewhere.invalid/tmp/a: it is on another machine".into())
        );
        // A line editor could take these for keys.
        for path in ["a%0Aid", "a%15id", "a%1B[201~id", "a%09b"] {
            let refused = target_of(&format!("file:///tmp/{path}")).unwrap_err();
            assert!(refused.ends_with("control character in it"), "{refused}");
        }
    }

    #[test]
    fn an_address_of_another_kind_is_refused() {
        for address in [
            "javascript:alert(1)",
            "ssh://-oProxyCommand=x/",
            "/bin/sh",
            "--help",
        ] {
            assert!(target_of(address).is_err(), "{address}");
        }
    }

    #[test]
    fn a_missing_opener_fails_at_once() {
        let err = open("termfiles-no-such-opener", "/tmp/x").unwrap_err();
        assert!(
            err.starts_with("cannot open x: termfiles-no-such-opener:"),
            "{err}"
        );
    }
}
