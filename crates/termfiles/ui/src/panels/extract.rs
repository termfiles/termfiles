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
//! there. One that cannot be extracted does not stop the rest: why is said
//! once they are done.

mod password;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, Window};
use termfiles_protocol::extract::{Failed, Unpacked};
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::{FileLog, Logged};
use super::file_ops::Done;
use super::name_taken::{Outcome, Wanted, make_room};
use super::undo::{Undo, UndoStep};
use super::workspace::Workspace;

pub use password::PasswordDialog;

/// Archives being extracted, one after another.
struct Extraction {
    /// The pane whose cursor goes on what each gave.
    panel: EntityId,
    /// Those still to extract.
    rest: VecDeque<PathBuf>,
    /// Why each that could not be extracted was not.
    failed: Vec<String>,
}

impl Workspace {
    /// Extract each archive of `paths` beside it, smartly, putting the
    /// cursor of pane `panel` on what each gave.
    pub fn extract(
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
        let extraction = Extraction {
            panel,
            rest: archives,
            failed: Vec::new(),
        };
        self.extract_next(extraction, window, cx);
    }

    /// Extract the first of the rest, and go on; or end with none left.
    fn extract_next(
        &mut self,
        mut extraction: Extraction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match extraction.rest.pop_front() {
            Some(archive) => self.unpack_with(extraction, archive, None, window, cx),
            None => self.end_extraction(extraction, cx),
        }
    }

    /// Say what could not be extracted, the rest being done or given up.
    fn end_extraction(&mut self, extraction: Extraction, cx: &mut Context<Self>) {
        let said = match &extraction.failed[..] {
            [] => return,
            [why] => why.clone(),
            many => format!(
                "{} archives could not be extracted (see the file log): {}",
                many.len(),
                many[0]
            ),
        };
        let _ = self.show_notice(Err(said), cx);
    }

    /// Extract `archive`, with `password` if it has one, then put it in
    /// place and go on with the rest; or ask its password.
    fn unpack_with(
        &mut self,
        mut extraction: Extraction,
        archive: PathBuf,
        password: Option<String>,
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
                    Ok(unpacked) => workspace.put_unpacked(extraction, unpacked, window, cx),
                    Err(Failed::NeedsPassword) => {
                        workspace.ask_password(extraction, archive, false, window, cx);
                    }
                    Err(Failed::WrongPassword) => {
                        workspace.ask_password(extraction, archive, true, window, cx);
                    }
                    Err(failed @ (Failed::Other(_) | Failed::Missing)) => {
                        // Without bsdtar none of the rest would go either.
                        let goes_on = !matches!(failed, Failed::Missing);
                        let why = match failed {
                            Failed::Other(why) => why,
                            _ => "bsdtar is not installed, so nothing can be extracted".into(),
                        };
                        let what = format!("Extract {}", super::file_log::shown(&archive, cx));
                        FileLog::record(cx, Logged::new(what), Some(why.clone()));
                        extraction.failed.push(why);
                        if goes_on {
                            workspace.extract_next(extraction, window, cx);
                        } else {
                            workspace.end_extraction(extraction, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Ask the password of `archive`, saying if the last one was `wrong`,
    /// and extract it with the one typed. None typed gives up on it, and on
    /// the rest.
    fn ask_password(
        &mut self,
        extraction: Extraction,
        archive: PathBuf,
        wrong: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.ask_in_modal(
            move |window, cx| PasswordDialog::new(name, wrong, window, cx),
            window,
            cx,
            move |this, password, window, cx| match password {
                Some(_) => this.unpack_with(extraction, archive, password, window, cx),
                None => this.end_extraction(extraction, cx),
            },
        );
    }

    /// Put what `unpacked` holds where it wants to go, or under the name
    /// settled for it; then go on with the rest.
    fn put_unpacked(
        &mut self,
        extraction: Extraction,
        unpacked: Unpacked,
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
                return match settled {
                    Some(_) => workspace.extract_next(extraction, window, cx),
                    None => workspace.end_extraction(extraction, cx),
                };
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
            workspace.run_file_op(logged, changed, Some(extraction.panel), cx, move |core| {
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
            workspace.extract_next(extraction, window, cx);
        };
        self.settle_names(vec![wanted], "extracted", window, cx, Box::new(then));
    }
}
