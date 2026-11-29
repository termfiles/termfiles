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
//!
//! One with a password asks it in a modal ([`password`]), and again while
//! the one given is wrong; bsdtar is given it at its own prompt, on a pty
//! ([`super::bsdtar`]), so it is in no command line. Cancelling stops
//! there.

mod password;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, EntityId, Window};

use super::file_log::{FileLog, Logged};
use super::file_ops::Done;
use super::name_taken::{Outcome, Wanted, make_room};
use super::undo::{Undo, UndoStep};
use super::workspace::Workspace;

use super::bsdtar::Failed;
use password::Answered;
pub(super) use password::PasswordDialog;

/// An archive whose password is being asked, and what waits on it.
pub(super) struct AskingPassword {
    pub(super) dialog: Entity<PasswordDialog>,
    panel: EntityId,
    archive: PathBuf,
    /// The archives to extract after it.
    rest: VecDeque<PathBuf>,
}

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
        self.unpack_with(panel, archive, None, archives, window, cx);
    }

    /// Take `archive` apart, with `password` if it has one, then put it in
    /// place and go on with `rest`; or ask its password.
    fn unpack_with(
        &mut self,
        panel: EntityId,
        archive: PathBuf,
        password: Option<String>,
        rest: VecDeque<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let saying = format!("Extracting {name}…");
        self.show_waiting(saying.clone(), cx);
        let taken_apart = {
            let archive = archive.clone();
            let password = password.clone();
            cx.background_executor()
                .spawn(async move { unpack(&archive, password.as_deref()) })
        };
        cx.spawn_in(window, async move |this, cx| {
            let unpacked = taken_apart.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.end_waiting(&saying, cx);
                match unpacked {
                    Ok(unpacked) => workspace.put_unpacked(panel, unpacked, rest, window, cx),
                    Err(Failed::NeedsPassword) => {
                        workspace.ask_password(panel, archive, false, rest, window, cx);
                    }
                    Err(Failed::WrongPassword) => {
                        workspace.ask_password(panel, archive, true, rest, window, cx);
                    }
                    Err(failed @ (Failed::Other(_) | Failed::Missing)) => {
                        let why = match failed {
                            Failed::Other(why) => why,
                            _ => "bsdtar is not installed, so nothing can be extracted".into(),
                        };
                        let what = format!("Extract {}", super::file_log::shown(&archive, cx));
                        FileLog::record(cx, Logged::new(what), Some(why.clone()));
                        let _ = workspace.show_notice(Err(why), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Ask the password of `archive`, saying if the last one was `wrong`.
    fn ask_password(
        &mut self,
        panel: EntityId,
        archive: PathBuf,
        wrong: bool,
        rest: VecDeque<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let dialog = cx.new(|cx| PasswordDialog::new(name, wrong, window, cx));
        cx.subscribe_in(&dialog, window, Self::on_password).detach();
        self.asking_password = Some(AskingPassword {
            dialog,
            panel,
            archive,
            rest,
        });
        cx.notify();
    }

    /// The password typed, or none: given up, with the rest.
    fn on_password(
        &mut self,
        dialog: &Entity<PasswordDialog>,
        Answered(password): &Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        dialog.update(cx, |dialog, cx| dialog.restore_focus(window, cx));
        let Some(asking) = self.asking_password.take() else {
            return;
        };
        cx.notify();
        if let Some(password) = password {
            let AskingPassword {
                panel,
                archive,
                rest,
                ..
            } = asking;
            self.unpack_with(panel, archive, Some(password.clone()), rest, window, cx);
        }
    }

    /// The open password modal, a click outside giving up (see
    /// [`super::modal`]).
    pub(super) fn render_password_dialog(&self) -> Option<impl gpui::IntoElement + use<>> {
        let dialog = self.asking_password.as_ref()?.dialog.clone();
        Some(super::modal::modal(dialog, 96.0, |dialog, cx| {
            dialog.cancel(cx)
        }))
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
                let placed = make_room([&settled])
                    .and_then(|room| unpacked.place(&settled.to).map(|placed| (placed, room)));
                if placed.is_err() {
                    let _ = std::fs::remove_dir_all(&unpacked.work);
                }
                // Undone, what was taken out goes, and what was put in the
                // trash to make room comes back.
                placed.map(|(placed, room)| {
                    let undo = Undo::default()
                        .then(UndoStep::Trash(vec![placed.clone()]))
                        .then(UndoStep::Restore(room));
                    Done::made(Some(placed)).with_undo(undo)
                })
            });
            workspace.extract_next(panel, rest, window, cx);
        };
        self.settle_names(vec![wanted], "extracted", window, cx, Box::new(then));
    }
}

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

/// Take `archive` apart into a hidden folder beside it, with `password` if
/// it has one, and see where it wants to go (see the module). Blocks. A
/// failure leaves nothing.
fn unpack(archive: &Path, password: Option<&str>) -> Result<Unpacked, Failed> {
    let dir = archive
        .parent()
        .ok_or_else(|| Failed::Other(format!("{} is in no folder", archive.display())))?;
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let work = free_name(dir, &format!(".{name}.extracting"));
    std::fs::create_dir(&work)
        .map_err(|err| Failed::Other(format!("{}: {err}", work.display())))?;
    let unpacked = take_apart(archive, &work, password).and_then(|()| {
        let top: Vec<OsString> = std::fs::read_dir(&work)
            .map_err(|err| Failed::Other(format!("{}: {err}", work.display())))?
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

/// Extract `archive` into the empty folder `into`, with `password` if it
/// has one. bsdtar keeps what it takes out inside `into`: it drops a
/// leading `/` and refuses `..`. Blocks.
fn take_apart(archive: &Path, into: &Path, password: Option<&str>) -> Result<(), Failed> {
    let args: Vec<OsString> = vec![
        "-x".into(),
        "-f".into(),
        archive.into(),
        "-C".into(),
        into.into(),
        // Not the owners the archive records, which only root could set.
        "--no-same-owner".into(),
    ];
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    super::bsdtar::run(&args, into, password).map_err(|failed| match failed {
        Failed::Other(why) => Failed::Other(format!("cannot extract {name}: {why}")),
        password => password,
    })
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
