//! Extract Here (`files::Extract`): an archive's contents taken out beside
//! it, smartly. One that holds a single thing at its top (a folder, or a
//! file) has it put straight beside the archive; one that holds several
//! has them put in a new folder named after the archive (`photos.tar.gz`
//! → `photos/`). A name taken there is dealt with as `[name-taken]` says
//! (see [`super::name_taken`]).
//!
//! The archive is taken apart by libarchive's `bsdtar` into a hidden folder
//! of its own beside it first, and what is in that folder decides what
//! name it wants; once that is settled, a rename puts it there. A failure
//! halfway, or a cancel, leaves nothing but the archive. Off the UI
//! thread, saying so while it works; several archives one after another.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui::{Context, EntityId, Window};

use super::compress::BSDTAR;
use super::name_taken::{Outcome, Wanted, make_room};
use super::workspace::Workspace;

impl Workspace {
    /// Extract each archive of `paths` beside it, smartly, putting the
    /// cursor of pane `panel` on what each gave.
    pub(super) fn extract(
        &mut self,
        panel: EntityId,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let archives: VecDeque<PathBuf> = paths
            .into_iter()
            .filter(|path| path.is_file() && crate::archives::holds_archive(path))
            .collect();
        if archives.is_empty() {
            let _ = self.show_notice(Err("there is no archive here to extract".into()), cx);
            return;
        }
        self.extract_next(panel, archives, window, cx);
    }

    /// Extract the first of `archives`, then the rest.
    fn extract_next(
        &mut self,
        panel: EntityId,
        mut archives: VecDeque<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(archive) = archives.pop_front() else {
            return;
        };
        let saying = format!(
            "Extracting {}…",
            archive.file_name().unwrap_or_default().to_string_lossy()
        );
        self.show_waiting(saying.clone(), cx);
        let taken_apart = {
            let archive = archive.clone();
            cx.background_executor()
                .spawn(async move { unpack(&archive) })
        };
        cx.spawn_in(window, async move |this, cx| {
            let unpacked = taken_apart.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.end_waiting(&saying, cx);
                match unpacked {
                    Err(err) => {
                        let _ = workspace.show_notice(Err(err), cx);
                    }
                    Ok(unpacked) => workspace.put_unpacked(panel, unpacked, archives, window, cx),
                }
            });
        })
        .detach();
    }

    /// Put what `unpacked` holds where it wants to go, or under the name
    /// settled for it; then go on with `rest`.
    fn put_unpacked(
        &mut self,
        panel: EntityId,
        unpacked: Unpacked,
        rest: VecDeque<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wanted = Wanted {
            sources: vec![unpacked.archive.clone()],
            ..Wanted::new(unpacked.wants.clone(), unpacked.is_dir)
        };
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let settled = outcome.map(|settled| settled.into_iter().next().flatten());
            let Some(Some(settled)) = settled else {
                // Left out, cancelled or refused: nothing stays. A cancel
                // or a refusal is of the rest too.
                let work = unpacked.work.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = std::fs::remove_dir_all(work);
                    })
                    .detach();
                if settled.is_some() {
                    workspace.extract_next(panel, rest, window, cx);
                }
                return;
            };
            let changed = unpacked
                .wants
                .parent()
                .map(Path::to_path_buf)
                .into_iter()
                .collect();
            let mut what = format!(
                "Extracted {} to {}",
                super::file_log::shown(&unpacked.archive, cx),
                super::file_log::shown(&settled.to, cx)
            );
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            let logged = super::file_log::Logged::new(what);
            workspace.run_file_op(logged, changed, Some(panel), cx, move || {
                let placed = make_room([&settled]).and_then(|()| unpacked.place(&settled.to));
                if placed.is_err() {
                    let _ = std::fs::remove_dir_all(&unpacked.work);
                }
                placed.map(Some)
            });
            workspace.extract_next(panel, rest, window, cx);
        };
        self.settle_names(vec![wanted], "extracted", window, cx, Box::new(then));
    }
}

/// What bsdtar is given for a passphrase: see [`take_apart`].
const NO_PASSPHRASE: &str = "termfiles-has-no-passphrase";

/// An archive taken apart into its hidden folder, waiting to be put in
/// place.
struct Unpacked {
    archive: PathBuf,
    /// The hidden folder it was taken apart into.
    work: PathBuf,
    /// The one thing at its top, if that is all: it goes as it is.
    single: Option<OsString>,
    /// Where it wants to go: that one thing's name, or the archive's.
    wants: PathBuf,
    is_dir: bool,
}

impl Unpacked {
    /// Put it at `to`. Blocks.
    fn place(&self, to: &Path) -> Result<PathBuf, String> {
        let from = match &self.single {
            Some(one) => self.work.join(one),
            None => self.work.clone(),
        };
        std::fs::rename(&from, to)
            .map_err(|err| format!("{} → {}: {err}", from.display(), to.display()))?;
        if self.single.is_some() {
            let _ = std::fs::remove_dir(&self.work);
        }
        Ok(to.to_path_buf())
    }
}

/// Take `archive` apart into a hidden folder beside it, and see where it
/// wants to go (see the module). Blocks. A failure leaves nothing.
fn unpack(archive: &Path) -> Result<Unpacked, String> {
    let dir = archive
        .parent()
        .ok_or_else(|| format!("{} is in no folder", archive.display()))?;
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let work = free_name(dir, &format!(".{name}.extracting"));
    std::fs::create_dir(&work).map_err(|err| format!("{}: {err}", work.display()))?;
    let unpacked = take_apart(archive, &work).and_then(|()| {
        let top: Vec<OsString> = std::fs::read_dir(&work)
            .map_err(|err| format!("{}: {err}", work.display()))?
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        Ok(match <[OsString; 1]>::try_from(top) {
            Ok([one]) => Unpacked {
                archive: archive.to_path_buf(),
                is_dir: work.join(&one).is_dir(),
                wants: dir.join(&one),
                single: Some(one),
                work: work.clone(),
            },
            Err(_) => Unpacked {
                archive: archive.to_path_buf(),
                wants: dir.join(crate::archives::archive_stem(archive)),
                is_dir: true,
                single: None,
                work: work.clone(),
            },
        })
    });
    if unpacked.is_err() {
        let _ = std::fs::remove_dir_all(&work);
    }
    unpacked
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

/// The hidden work folder's `name` in `dir`, or if that is taken (another
/// extraction of the same under way), `name (2)`, and so on.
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
