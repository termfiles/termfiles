//! Opening a file with the application the desktop has for it: `xdg-open`
//! on Linux and the BSDs, `open` on macOS.
//!
//! The opener is started at once, so a missing one is known at once; what
//! it says of the file comes later, when it exits. `xdg-open` returns as
//! soon as it has handed the file on for most desktops, but runs a terminal
//! program in its own place, so it is waited for on a thread of its own,
//! not on the UI's.

use std::path::Path;
use std::process::{Command, Stdio};

/// The program that opens a file with the desktop's application for it.
pub const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// Open `path` with `command` (see [`OPENER`]): a program, and any arguments
/// to give it before the path, split on spaces. `done` is called from another
/// thread with an error to show if it could not. Fails at once when the
/// program cannot be started.
pub fn open_with(
    command: &str,
    path: &Path,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or(OPENER);
    let child = Command::new(program)
        .args(words)
        .arg(path)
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
        open_with(program, Path::new(path), move |outcome| {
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
        let script = std::env::temp_dir().join(format!("termfiles-opener-{}", std::process::id()));
        // Run by `sh`, not executed itself: a file just written can still be
        // open for writing in a child another test is forking, which makes
        // executing it fail with ETXTBSY.
        std::fs::write(&script, "echo 'no application for it' >&2\nexit 3\n").unwrap();

        let outcome = open(&format!("sh {}", script.display()), "/tmp/photo.png");
        let _ = std::fs::remove_file(&script);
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
        let made = std::env::temp_dir().join(format!("termfiles-launch-{}", std::process::id()));
        let _ = std::fs::remove_file(&made);
        let argv = ["touch".to_string(), made.display().to_string()];
        launch(&argv, "x").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !made.exists() {
            assert!(std::time::Instant::now() < deadline, "touch never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_file(&made);
        let err = launch(&["termfiles-no-such-app".into()], "x").unwrap_err();
        assert!(
            err.starts_with("cannot open x: termfiles-no-such-app:"),
            "{err}"
        );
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
