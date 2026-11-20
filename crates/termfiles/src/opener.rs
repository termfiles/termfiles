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
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'no application for it' >&2\nexit 3\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let outcome = open(script.to_str().unwrap(), "/tmp/photo.png");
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
    fn a_missing_opener_fails_at_once() {
        let err = open("termfiles-no-such-opener", "/tmp/x").unwrap_err();
        assert!(
            err.starts_with("cannot open x: termfiles-no-such-opener:"),
            "{err}"
        );
    }
}
