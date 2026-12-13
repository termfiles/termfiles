//! Extract Here (`files::Extract`): an archive's contents taken out beside
//! it, smartly. One that holds a single thing at its top (a folder, or a
//! file) has it put straight beside the archive; one that holds several
//! has them put in a new folder named after the archive (`photos.tar.gz`
//! → `photos/`). A name taken there is dealt with as `[name-taken]` says
//! (see [`super::name_taken`]).
//!
//! The app's core extracts the archive (see `termfiles_core::extract`), by
//! libarchive's `bsdtar`, into a hidden folder of its own beside it first, and what is in that folder decides what
//! name it wants; once that is settled, a rename puts it there. A failure
//! halfway, or a cancel, leaves nothing but the archive. Off the UI
//! thread, saying so while it works; several archives one after another.
//!
//! One with a password asks it in a modal ([`password`]), and again while
//! the one given is wrong; bsdtar is given it at its own prompt, on a pty
//! (`termfiles_core::bsdtar`), so it is in no command line. Cancelling stops
//! there.

mod password;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, EntityId, Window};
use termfiles_protocol::extract::{Failed, Unpacked};
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::{FileLog, Logged};
use super::file_ops::Done;
use super::name_taken::{Outcome, Wanted, make_room};
use super::undo::{Undo, UndoStep};
use super::workspace::Workspace;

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
        let core = crate::work::Core::get(cx);
        let archives: VecDeque<PathBuf> = paths
            .into_iter()
            .filter(|path| {
                path.is_file()
                    && core.ask(|answer| {
                        termfiles_protocol::work::Command::HoldsArchive(path.clone(), answer)
                    })
            })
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

    /// Extract `archive`, with `password` if it has one, then put it in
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
        let extracting = {
            let archive = archive.clone();
            let password = password.clone();
            let core = Core::get(cx);
            cx.background_executor().spawn(async move {
                core.ask(|answer| Command::Unpack {
                    archive,
                    password,
                    answer,
                })
            })
        };
        cx.spawn_in(window, async move |this, cx| {
            let unpacked = extracting.await;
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
                let core = Core::get(cx);
                let unpacked = unpacked.clone();
                cx.background_executor()
                    .spawn(async move { core.tell(Command::ThrowAway(unpacked)) })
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
            workspace.run_file_op(logged, changed, Some(panel), cx, move |core| {
                let placed = make_room(core, [&settled]).and_then(|room| {
                    let placed = core.ask(|answer| Command::Place {
                        unpacked: unpacked.clone(),
                        to: settled.to.clone(),
                        answer,
                    });
                    placed.map(|placed| (placed, room))
                });
                if placed.is_err() {
                    core.tell(Command::ThrowAway(unpacked));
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
