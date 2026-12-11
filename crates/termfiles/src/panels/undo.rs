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
//! The steps are checked before any is taken, each against what the ones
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

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::Context;
use termfiles_files::Trashed;

use super::file_log::{FileLog, Kind, Logged};
use super::workspace::Workspace;

/// One step taking an operation back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum UndoStep {
    /// Move these, which it made, to the trash.
    Trash(Vec<PathBuf>),
    /// Move each first, where it moved it, back to the second.
    MoveBack(Vec<(PathBuf, PathBuf)>),
    /// Put these, which it trashed, back.
    Restore(Vec<Trashed>),
}

/// The steps taking an operation back, in the order they are taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Undo(pub(super) Vec<UndoStep>);

impl Undo {
    pub(super) fn then(mut self, step: UndoStep) -> Self {
        let empty = match &step {
            UndoStep::Trash(paths) => paths.is_empty(),
            UndoStep::MoveBack(pairs) => pairs.is_empty(),
            UndoStep::Restore(trashed) => trashed.is_empty(),
        };
        if !empty {
            self.0.push(step);
        }
        self
    }

    /// `Some` while it has a step, for an operation that undoes.
    pub(super) fn some(self) -> Option<Self> {
        (!self.0.is_empty()).then_some(self)
    }

    /// Whether every step can be taken, each after the ones before it, or
    /// why not.
    pub(super) fn check(&self) -> Result<(), String> {
        let mut state = Planned::default();
        for step in &self.0 {
            match step {
                UndoStep::Trash(paths) => {
                    for path in paths {
                        state.present(path)?;
                        state.leave(path);
                    }
                }
                UndoStep::MoveBack(pairs) => {
                    for (now, back) in pairs {
                        state.present(now)?;
                        state.leave(now);
                        state.free(back)?;
                        state.arrive(back);
                    }
                }
                UndoStep::Restore(trashed) => {
                    for item in trashed {
                        if item.stored.symlink_metadata().is_err() {
                            return Err(format!(
                                "{} is no longer in the trash",
                                item.from.display()
                            ));
                        }
                        state.free(&item.from)?;
                        state.arrive(&item.from);
                    }
                }
            }
        }
        Ok(())
    }

    /// Take the steps, once [`Self::check`] has said they can be, and hand
    /// back the steps that take them back in turn (what redoes an undo).
    /// Blocks.
    pub(super) fn run(&self) -> Result<Undo, String> {
        self.check()?;
        let mut back = Vec::with_capacity(self.0.len());
        for step in &self.0 {
            match step {
                UndoStep::Trash(paths) => {
                    back.push(UndoStep::Restore(termfiles_files::trash(paths)?));
                }
                UndoStep::MoveBack(pairs) => {
                    for (now, back) in pairs {
                        std::fs::rename(now, back)
                            .map_err(|err| format!("cannot move {} back: {err}", now.display()))?;
                    }
                    let pairs = pairs.iter().map(|(now, was)| (was.clone(), now.clone()));
                    back.push(UndoStep::MoveBack(pairs.collect()));
                }
                UndoStep::Restore(trashed) => {
                    termfiles_files::restore(trashed)?;
                    let paths = trashed.iter().map(|item| item.from.clone()).collect();
                    back.push(UndoStep::Trash(paths));
                }
            }
        }
        // Taken back last step first.
        back.reverse();
        Ok(Undo(back))
    }

    /// The directories its steps change, to read again.
    pub(super) fn dirs(&self) -> Vec<PathBuf> {
        let mut paths: Vec<&Path> = Vec::new();
        for step in &self.0 {
            match step {
                UndoStep::Trash(list) => paths.extend(list.iter().map(PathBuf::as_path)),
                UndoStep::MoveBack(pairs) => {
                    for (now, back) in pairs {
                        paths.push(now);
                        paths.push(back);
                    }
                }
                UndoStep::Restore(trashed) => {
                    paths.extend(trashed.iter().map(|item| item.from.as_path()))
                }
            }
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in paths.into_iter().filter_map(Path::parent) {
            if !dirs.iter().any(|seen| seen == dir) {
                dirs.push(dir.to_path_buf());
            }
        }
        dirs
    }
}

/// What the steps checked so far leave: paths they took away, and paths
/// they filled.
#[derive(Default)]
struct Planned {
    gone: HashSet<PathBuf>,
    filled: HashSet<PathBuf>,
}

impl Planned {
    fn exists(&self, path: &Path) -> bool {
        self.filled.contains(path) || (!self.gone.contains(path) && path.symlink_metadata().is_ok())
    }

    fn present(&self, path: &Path) -> Result<(), String> {
        if self.exists(path) {
            Ok(())
        } else {
            Err(format!("{} is no longer there", path.display()))
        }
    }

    fn free(&self, path: &Path) -> Result<(), String> {
        if self.exists(path) {
            Err(format!("{} is taken", path.display()))
        } else {
            Ok(())
        }
    }

    fn leave(&mut self, path: &Path) {
        self.filled.remove(path);
        self.gone.insert(path.to_path_buf());
    }

    fn arrive(&mut self, path: &Path) {
        self.gone.remove(path);
        self.filled.insert(path.to_path_buf());
    }
}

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
        if let Err(why) = undo.check() {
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
        self.run_file_op(logged, changed, None, cx, move || {
            undo.run()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;
    use std::fs;

    #[test]
    fn a_move_back_is_checked_against_the_steps_before_it() {
        let dir = TempDir::new("undo-check");
        fs::write(dir.join("moved"), "mine").unwrap();
        fs::write(dir.join("there"), "other").unwrap();
        let back = Undo::default().then(UndoStep::MoveBack(vec![(
            dir.join("moved"),
            dir.join("there"),
        )]));
        assert!(back.check().unwrap_err().contains("is taken"));

        // Taken by what the first step moves away: the second can go there.
        let undo = Undo::default()
            .then(UndoStep::MoveBack(vec![(
                dir.join("there"),
                dir.join("away"),
            )]))
            .then(UndoStep::MoveBack(vec![(
                dir.join("moved"),
                dir.join("there"),
            )]));
        undo.run().unwrap();
        assert_eq!(fs::read_to_string(dir.join("there")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(dir.join("away")).unwrap(), "other");

        // Run again, where it moves back to is taken, by what it moved.
        assert!(undo.check().unwrap_err().contains("is taken"));
        fs::remove_file(dir.join("away")).unwrap();
        fs::remove_file(dir.join("there")).unwrap();
        assert!(undo.check().unwrap_err().contains("is no longer there"));
    }

    #[test]
    fn steps_with_nothing_to_do_are_left_out() {
        let undo = Undo::default()
            .then(UndoStep::Trash(Vec::new()))
            .then(UndoStep::Restore(Vec::new()));
        assert_eq!(undo.some(), None);
    }
}
