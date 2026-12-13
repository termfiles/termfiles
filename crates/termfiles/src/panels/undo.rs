//! Undoing a file operation from the file log (see [`super::file_log`]):
//! each operation that can be undone notes, as it is done, the steps that
//! take it back, and a file log pane offers them on its entry.
//!
//! - What an operation made (a file or folder made, a copy, an archive
//!   made, one extracted) goes to the trash.
//! - What it moved (a move, a rename) moves back, and what it trashed (the
//!   trash, a name taken that was put in the trash to make room) comes back
//!   from the trash.
//! - Deleting permanently, and an archive written back or its changes
//!   discarded, cannot be undone.
//!
//! The steps (`termfiles_protocol::undo`) are checked by the core
//! (`termfiles_core::undo`) before any is taken, each against what the ones
//! before it leave: a file no longer where the operation left it, or a place
//! taken since, refuses the undo with nothing done. An undo goes in the log
//! too, and an entry undone is marked as such and is not undone twice.
//!
//! Workspace: Undo Last File Operation (`workspace::UndoFileOperation`,
//! Ctrl+Z in a file pane) undoes the newest one that can be undone and has
//! not been, so that again goes further back.
//!
//! An undo notes what redoes it, as an operation notes what undoes it: its
//! entry offers Redo, and Workspace: Redo Last File Operation
//! (`workspace::RedoFileOperation`, Ctrl+Shift+Z in a file pane) redoes the
//! newest undo not redone yet. A redo is undone again as an operation is.
//! An operation done after an undo ends what there is to redo before it.

use gpui::Context;
use termfiles_protocol::work::Command;

use crate::work::Core;

pub(super) use termfiles_protocol::undo::{Undo, UndoStep};

use super::file_log::{FileLog, Kind, Logged};
use super::workspace::Workspace;

impl Workspace {
    /// `workspace::UndoFileOperation`: undo the newest operation (or redo)
    /// that can be undone and has not been, so that undoing again goes
    /// further back. One that cannot be undone (for example, deleting permanently) is
    /// passed over.
    pub(super) fn undo_last(&mut self, cx: &mut Context<Self>) {
        let last = FileLog::newest_first(cx).into_iter().find(|entry| {
            !matches!(entry.kind, Kind::Undid(_))
                && entry.undo.is_some()
                && !entry.undone
                && entry.failed.is_none()
        });
        match last {
            Some(entry) => self.undo_logged(entry.seq, cx),
            None => {
                let _ = self.show_notice(Err("there is no file operation to undo".into()), cx);
            }
        }
    }

    /// `workspace::RedoFileOperation`: redo the newest undo not redone yet,
    /// so that redoing again comes forward. An operation done since (not an
    /// undo, and not undone) ends what there is to redo, as in an editor.
    pub(super) fn redo_last(&mut self, cx: &mut Context<Self>) {
        let mut redo = None;
        for entry in FileLog::newest_first(cx) {
            match entry.kind {
                Kind::Undid(_) if entry.undone => {}
                Kind::Undid(_) => {
                    redo = entry.undo.is_some().then_some(entry.seq);
                    break;
                }
                // A redo is the redoing itself, which goes on to the undo
                // before: undo, undo, redo, redo redoes both.
                Kind::Redid(_) => {}
                _ if entry.undone => {}
                _ => break,
            }
        }
        match redo {
            Some(seq) => self.undo_logged(seq, cx),
            None => {
                let _ = self.show_notice(Err("there is no undo to redo".into()), cx);
            }
        }
    }

    /// Take back the file log's entry `seq`, if it can be: undo an
    /// operation or a redo, or redo an undo. Off the UI thread, as any file
    /// operation, and logged as one, with what takes it back in turn. Why it
    /// cannot shows as a notice.
    pub(super) fn undo_logged(&mut self, seq: u64, cx: &mut Context<Self>) {
        let Some(entry) = FileLog::newest_first(cx)
            .into_iter()
            .find(|entry| entry.seq == seq)
        else {
            return;
        };
        let redo = matches!(entry.kind, Kind::Undid(_));
        let (verb, done) = if redo {
            ("redo", "redone")
        } else {
            ("undo", "undone")
        };
        let Some(undo) = entry.undo.clone() else {
            let _ = self.show_notice(Err(format!("that cannot be {done}")), cx);
            return;
        };
        if entry.undone {
            let _ = self.show_notice(Err(format!("that has been {done} already")), cx);
            return;
        }
        let checked = Core::get(cx).ask(|answer| Command::CheckUndo(undo.clone(), answer));
        if let Err(why) = checked {
            let _ = self.show_notice(Err(format!("cannot {verb} it: {why}")), cx);
            return;
        }
        // Said of the operation itself, however often it is taken back.
        let what = operation(&entry.logged.what);
        let (logged, kind) = if redo {
            (Logged::new(format!("Redid: {what}")), Kind::Redid(seq))
        } else {
            (Logged::new(format!("Undid: {what}")), Kind::Undid(seq))
        };
        let changed = undo.dirs();
        self.run_file_op(logged, changed, None, cx, move |core| {
            core.ask(|answer| Command::RunUndo(undo, answer))
                .map(|back| super::file_ops::Done::taking_back(kind, back))
        });
    }
}

/// The operation an entry's line says, without the `Undid: ` or `Redid: `
/// of an undo or a redo.
fn operation(what: &str) -> &str {
    what.strip_prefix("Undid: ")
        .or_else(|| what.strip_prefix("Redid: "))
        .unwrap_or(what)
}
