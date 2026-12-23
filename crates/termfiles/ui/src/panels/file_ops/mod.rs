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
//! Files copied or cut in an archive since closed are pasted too: it is
//! opened again for it.
//!
//! The parts: [`clipboard`] copying and pasting, [`transfer`] moving and
//! copying into a directory, [`removing`] the trash and deleting permanently,
//! [`naming`] renaming and making, [`output`] saving a command's output;
//! here, asking to go ahead and running
//! the work.

pub mod clipboard;
mod naming;
mod output;
mod removing;
mod transfer;

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, Entity, EntityId, Window};

use termfiles_files_protocol::{Transfer, destinations};
use termfiles_protocol::change::Change;
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::{FileLog, Kind, Logged, on_paths, shown, transferred};
use super::files::FilesPanel;
use super::leaving_archives::Hold;
use super::name_taken::{Outcome, Settled, Wanted, only, replaced};
use super::panel::{Panel, home_relative};
use super::workspace::Workspace;

pub use clipboard::FileClipboard;

type Then = Box<dyn FnOnce(&mut Workspace, bool, &mut Context<Workspace>)>;

/// A file operation to run (see [`Workspace::run_file_op`]).
pub struct FileOp {
    logged: Logged,
    change: Change,
    /// The directories it changes, to read again.
    dirs: Vec<PathBuf>,
    /// What goes to the trash first, to make room.
    replacing: Vec<PathBuf>,
    /// The pane whose cursor goes on what it made or renamed.
    cursor_in: Option<EntityId>,
    /// What is said until it is done, for one that can take long enough to
    /// wonder about, as compressing can.
    waiting: Option<String>,
    /// What is done after it, told whether it was done.
    then: Option<Then>,
    /// Keeps the archives it works in open until it is done.
    hold: Option<Entity<Hold>>,
    /// What it is in the file log: an operation, or the undo or redo of
    /// the entry it names.
    kind: Kind,
}

impl FileOp {
    /// `change`, in the directories `dirs`, logged as `logged`.
    pub fn new(logged: Logged, change: Change, dirs: Vec<PathBuf>) -> Self {
        Self {
            logged,
            change,
            dirs,
            replacing: Vec::new(),
            cursor_in: None,
            waiting: None,
            then: None,
            hold: None,
            kind: Kind::Done,
        }
    }

    pub fn replacing<'a>(mut self, settled: impl IntoIterator<Item = &'a Settled>) -> Self {
        self.replacing = replaced(settled);
        self
    }

    pub fn cursor_in(mut self, panel: EntityId) -> Self {
        self.cursor_in = Some(panel);
        self
    }

    pub fn waiting(mut self, saying: String) -> Self {
        self.waiting = Some(saying);
        self
    }

    pub fn then(
        mut self,
        then: impl FnOnce(&mut Workspace, bool, &mut Context<Workspace>) + 'static,
    ) -> Self {
        self.then = Some(Box::new(then));
        self
    }

    pub fn holding(mut self, hold: Entity<Hold>) -> Self {
        self.hold = Some(hold);
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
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
    /// filesystems is one), then say why if it failed, read the panes on its
    /// directories again, and put the cursor on what it made or renamed. It
    /// goes in the file log ([`super::file_log`]), done or failed, with what
    /// undoes it, or the part of it that was done (see [`super::undo`]).
    pub fn run_file_op(&mut self, op: FileOp, cx: &mut Context<Self>) {
        let FileOp {
            logged,
            change,
            dirs,
            replacing,
            cursor_in,
            waiting,
            then,
            hold,
            kind,
        } = op;
        if let Some(waiting) = &waiting {
            self.show_waiting(waiting.clone(), cx);
        }
        let core = Core::get(cx);
        let changing = cx.background_executor().spawn(async move {
            core.ask(|answer| Command::Change {
                change,
                replacing,
                answer,
            })
        });
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |workspace, cx| {
                if let Some(waiting) = &waiting {
                    workspace.end_waiting(waiting, cx);
                }
                let failed = changed.failed;
                let undo = changed.undo.some();
                match &failed {
                    Some(why) => {
                        let why = match undo {
                            Some(_) => format!("{why}. What was done before that can be undone."),
                            None => why.clone(),
                        };
                        let _ = workspace.show_notice(Err(why), cx);
                    }
                    // Taken back, all of it: not to be again.
                    None => {
                        if let Kind::Undid(seq) | Kind::Redid(seq) = kind {
                            FileLog::mark_undone(cx, seq);
                        }
                    }
                }
                // An undo that did nothing is none to redo.
                let is_done = failed.is_none();
                let kind = match (&failed, &undo) {
                    (Some(_), None) => Kind::Done,
                    _ => kind,
                };
                FileLog::record_as(cx, logged, failed, undo, kind);
                let name = changed.made.as_deref().and_then(Path::file_name);
                let panel = cursor_in.and_then(|id| workspace.panel(id, cx));
                if let (Some(Panel::Files(files)), Some(name)) = (panel, name) {
                    let name = name.to_string_lossy().into_owned();
                    files.update(cx, |files, cx| {
                        files.send(termfiles_files_protocol::Command::PutCursorOn(name), cx);
                        cx.notify();
                    });
                }
                // Also after an error: one halfway has done part of it.
                workspace.reload_listings(&dirs, cx);
                if let Some(then) = then {
                    then(workspace, is_done, cx);
                }
                // In an update, whose end is when it is seen to be dropped.
                drop(hold);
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
