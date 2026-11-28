//! Extract Here (`files::Extract`): an archive's contents taken out beside
//! it, smartly. One that holds a single thing at its top (a folder, or a
//! file) has it put straight beside the archive; one that holds several
//! has them put in a new folder named after the archive (`photos.tar.gz`
//! → `photos/`). Nothing is written over: a name taken becomes
//! `photos (2)`, and so on.
//!
//! The archive is taken apart by libarchive's `bsdtar` into a hidden folder
//! of its own beside it first, and what is in that folder decides where it
//! goes, by a rename: a failure halfway leaves nothing but the archive.
//! Off the UI thread, saying so while it works.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui::{Context, EntityId};

use super::compress::BSDTAR;
use super::workspace::Workspace;

impl Workspace {
    /// Extract each archive of `paths` beside it, smartly, and put the
    /// cursor of pane `panel` on what the last one gave.
    pub(super) fn extract(&mut self, panel: EntityId, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let archives: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| path.is_file() && crate::archives::holds_archive(path))
            .collect();
        let Some(first) = archives.first() else {
            let _ = self.show_notice(Err("there is no archive here to extract".into()), cx);
            return;
        };
        let saying = match archives.as_slice() {
            [one] => format!(
                "Extracting {}…",
                one.file_name().unwrap_or_default().to_string_lossy()
            ),
            many => format!("Extracting {} archives…", many.len()),
        };
        let changed = first.parent().map(Path::to_path_buf).into_iter().collect();
        self.run_file_op_saying(Some(saying), changed, Some(panel), cx, move || {
            let mut made = None;
            for archive in &archives {
                made = Some(extract_here(archive)?);
            }
            Ok(made)
        });
    }
}

/// What bsdtar is given for a passphrase: see [`take_apart`].
const NO_PASSPHRASE: &str = "termfiles-has-no-passphrase";

/// Take `archive` apart beside it, smartly (see the module); what it made.
/// Blocks.
fn extract_here(archive: &Path) -> Result<PathBuf, String> {
    let dir = archive
        .parent()
        .ok_or_else(|| format!("{} is in no folder", archive.display()))?;
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let work = free_name(dir, &format!(".{name}.extracting"));
    std::fs::create_dir(&work).map_err(|err| format!("{}: {err}", work.display()))?;
    let done = take_apart(archive, &work).and_then(|()| place(archive, dir, &work));
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&work);
    }
    done
}

/// Extract `archive` into the empty folder `into`. bsdtar keeps what it
/// takes out inside it: it drops a leading `/` and refuses `..`.
fn take_apart(archive: &Path, into: &Path) -> Result<(), String> {
    let ran = Command::new(BSDTAR)
        .arg("-x")
        .arg("-f")
        .arg(archive)
        .arg("-C")
        .arg(into)
        // Not the owners the archive records, which only root could set.
        .arg("--no-same-owner")
        // Without one, bsdtar asks an encrypted archive's passphrase on the
        // terminal termfiles was started from, and waits; with a wrong one
        // it fails at once. One without a password does not use it.
        .arg("--passphrase")
        .arg(NO_PASSPHRASE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    match ran {
        Ok(done) if done.status.success() => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err("bsdtar is not installed, so nothing can be extracted".into())
        }
        Err(err) => Err(format!("cannot extract {name}: bsdtar: {err}")),
        Ok(done) => {
            let said = String::from_utf8_lossy(&done.stderr);
            if said.contains("passphrase") {
                return Err(format!(
                    "{name} has a password, and extracting one is not supported yet"
                ));
            }
            // The first that says what went wrong: the last is often only
            // that bsdtar is ending for it.
            let why = said
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.contains("Error exit delayed"))
                .unwrap_or("bsdtar failed");
            Err(format!("cannot extract {name}: {why}"))
        }
    }
}

/// Put what `work` holds, taken out of `archive`, in `dir`: its one thing
/// at its top as it is, or else `work` itself, named after the archive.
/// What it made.
fn place(archive: &Path, dir: &Path, work: &Path) -> Result<PathBuf, String> {
    let moved = |from: &Path, to: &Path| {
        std::fs::rename(from, to)
            .map_err(|err| format!("{} → {}: {err}", from.display(), to.display()))
    };
    let top: Vec<OsString> = std::fs::read_dir(work)
        .map_err(|err| format!("{}: {err}", work.display()))?
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    if let [one] = top.as_slice() {
        // Kept as it is, unless its name is taken (by the archive itself,
        // say): then in its own folder, as several would be.
        let to = dir.join(one);
        if to.symlink_metadata().is_err() {
            moved(&work.join(one), &to)?;
            let _ = std::fs::remove_dir(work);
            return Ok(to);
        }
    }
    let to = free_name(dir, &crate::archives::archive_stem(archive));
    moved(work, &to)?;
    Ok(to)
}

/// `name` in `dir`, or if that is taken, `name (2)`, `name (3)`, and so on.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| path.symlink_metadata().is_ok();
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{name} ({n})")))
        .find(|path| !taken(path))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests;
