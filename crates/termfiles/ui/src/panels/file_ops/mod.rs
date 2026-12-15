//! Working on the files a file pane shows: copying or cutting them to paste
//! in another pane, dropping them on one, moving them to the trash or
//! deleting them permanently, renaming one, and making a file or a directory.
//!
//! The files are the selection, or the row under the cursor when nothing
//! is selected (`FilesPane::targets`); a drop carries its own, from a
//! pane's rows or from outside the window (`termfiles_files_ui::Dragged`).
//! What else a drop does is in [`super::drops`]. The work is the file pane crate's
//! (asked of the app's core: see [`crate::work`]),
//! done off the UI thread; what can fail says why in a notice, and the
//! panes on a directory changed are read again.
//!
//! Each change can ask first, as `[confirm]` says
//! ([`crate::settings::ConfirmSettings`]): a copy or a move (a paste or a
//! drop), a rename once its name is typed, the trash, deleting permanently.
//! Making a file asks its name, and nothing more.
//!
//! A name taken where a change would land is dealt with as `[name-taken]`
//! says ([`super::name_taken`]), after `[confirm]`'s question.
//!
//! The clipboard is the window's, so a pane pastes what another copied.
//! Copying also puts the paths, a line each, on the system clipboard as
//! text, for a terminal or another application; and paths another
//! application put there (as text, or as `file://` URIs) paste as a copy.
//!
//! The parts: [`clipboard`] copying and pasting, [`transfer`] moving and
//! copying into a directory, [`removing`] the trash and deleting permanently,
//! [`naming`] renaming and making; here, asking to go ahead and running
//! the work.

pub mod clipboard;
mod naming;
mod removing;
mod transfer;

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, EntityId, Window};

use termfiles_files_protocol::{Transfer, destinations};
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::{FileLog, Kind, Logged, on_paths, shown, transferred};
use super::files::FilesPanel;
use super::name_taken::{Outcome, Settled, Wanted, make_room, only};
use super::panel::{Panel, home_relative};
use super::undo::{Undo, UndoStep};
use super::workspace::Workspace;

pub use clipboard::FileClipboard;

/// What a file operation did, as its work off the UI thread hands back:
/// what it made or renamed, for the cursor to go to, and what undoes it.
#[derive(Default)]
pub struct Done {
    made: Option<PathBuf>,
    undo: Option<Undo>,
    /// What it is in the file log: an operation, or the undo or redo of
    /// the entry it names.
    kind: Kind,
}

impl Done {
    /// Done, with `made` for the cursor if it says.
    pub fn made(made: Option<PathBuf>) -> Self {
        Self {
            made,
            ..Self::default()
        }
    }

    /// Undone by `undo`, if it has a step.
    pub fn with_undo(mut self, undo: Undo) -> Self {
        self.undo = undo.some();
        self
    }

    /// Taking back the file log's entry the way `kind` says, which
    /// `undo` takes back in turn.
    pub fn taking_back(kind: Kind, undo: Undo) -> Self {
        Self {
            kind,
            ..Self::default()
        }
        .with_undo(undo)
    }
}
pub use naming::NameFor;

impl Workspace {
    /// Reread the file panes showing any of `dirs`. A watched pane would
    /// see the change itself; this is for one whose directory could not be
    /// watched, and costs a watched one only a second read.
    fn reload_listings(&self, dirs: &[PathBuf], cx: &mut App) {
        for panel in self.all_panels(cx) {
            if let Panel::Files(files) = panel
                && dirs.contains(&files.read(cx).cwd(cx))
            {
                files.update(cx, |files, cx| files.reload(cx));
            }
        }
    }

    /// Do `op` off the UI thread (a copy can be large, and a move across
    /// filesystems is one), then say why if it failed, read the panes
    /// on `changed` again, and put the cursor of pane `cursor_in` on what
    /// it made or renamed, if it says. It goes in the file log
    /// ([`super::file_log`]) as `logged`, done or failed, with what undoes
    /// it if it says (see [`super::undo`]). `op` asks the core
    /// for the work, through the [`Core`] it is handed.
    pub fn run_file_op(
        &mut self,
        logged: Logged,
        changed: Vec<PathBuf>,
        cursor_in: Option<EntityId>,
        cx: &mut Context<Self>,
        op: impl FnOnce(&Core) -> Result<Done, String> + Send + 'static,
    ) {
        self.run_file_op_saying(None, logged, changed, cursor_in, cx, op);
    }

    /// [`Self::run_file_op`], showing `waiting` until it is done: for one
    /// that can take long enough to wonder about, as compressing can.
    pub fn run_file_op_saying(
        &mut self,
        waiting: Option<String>,
        logged: Logged,
        changed: Vec<PathBuf>,
        cursor_in: Option<EntityId>,
        cx: &mut Context<Self>,
        op: impl FnOnce(&Core) -> Result<Done, String> + Send + 'static,
    ) {
        if let Some(waiting) = &waiting {
            self.show_waiting(waiting.clone(), cx);
        }
        let core = Core::get(cx);
        let done = cx.background_executor().spawn(async move { op(&core) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |workspace, cx| {
                if let Some(waiting) = &waiting {
                    workspace.end_waiting(waiting, cx);
                }
                let (failed, undo, kind) = match &done {
                    Ok(done) => (None, done.undo.clone(), done.kind),
                    Err(err) => (Some(err.clone()), None, Kind::Done),
                };
                FileLog::record_as(cx, logged, failed, undo, kind);
                if let Kind::Undid(seq) | Kind::Redid(seq) = kind {
                    FileLog::mark_undone(cx, seq);
                }
                let made = done.as_ref().ok().and_then(|done| done.made.as_ref());
                match (&done, made) {
                    (Err(err), _) => {
                        let _ = workspace.show_notice(Err(err.clone()), cx);
                    }
                    (Ok(_), Some(made)) => {
                        let panel = cursor_in.and_then(|id| workspace.panel(id, cx));
                        if let (Some(Panel::Files(files)), Some(name)) = (panel, made.file_name()) {
                            let name = name.to_string_lossy().into_owned();
                            files.update(cx, |files, cx| {
                                files
                                    .send(termfiles_files_protocol::Command::PutCursorOn(name), cx);
                                cx.notify();
                            });
                        }
                    }
                    (Ok(_), None) => {}
                }
                // Also after an error: one halfway has done part of it.
                workspace.reload_listings(&changed, cx);
            });
        })
        .detach();
    }
}

/// The directories `paths` are in.
fn parents(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect()
}

/// What a question calls `paths`: the one's name, or how many.
fn called(paths: &[PathBuf]) -> String {
    match paths {
        [one] => one.file_name().map_or_else(
            || one.display().to_string(),
            |name| name.to_string_lossy().into(),
        ),
        many => super::file_log::items(many.len()),
    }
}
