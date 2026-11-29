//! Undoing a file operation from the file log (see [`super::file_log`]):
//! each operation that can be undone notes, as it is done, the steps that
//! take it back, and a file log pane offers them on its entry.
//!
//! - What an operation made (a file or folder made, a copy, an archive
//!   made, one taken apart) goes to the trash.
//! - What it moved (a move, a rename) moves back, and what it trashed (the
//!   trash, a name taken that was put in the trash to make room) comes back
//!   from the trash.
//! - Deleting for good, and an archive written back or its changes thrown
//!   away, cannot be undone.
//!
//! The steps are checked before any is taken, each against what the ones
//! before it leave: a file no longer where the operation left it, or a place
//! taken since, refuses the undo with nothing done. An undo goes in the log
//! too, and an entry undone says so and is not undone twice.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::Context;
use termfiles_files::Trashed;

use super::file_log::{FileLog, Logged};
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

    /// Take the steps, once [`Self::check`] has said they can be. Blocks.
    pub(super) fn run(&self) -> Result<(), String> {
        self.check()?;
        for step in &self.0 {
            match step {
                UndoStep::Trash(paths) => {
                    termfiles_files::trash(paths)?;
                }
                UndoStep::MoveBack(pairs) => {
                    for (now, back) in pairs {
                        std::fs::rename(now, back)
                            .map_err(|err| format!("cannot move {} back: {err}", now.display()))?;
                    }
                }
                UndoStep::Restore(trashed) => termfiles_files::restore(trashed)?,
            }
        }
        Ok(())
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
    /// Undo the file log's entry `seq`, if it can be: off the UI thread, as
    /// any file operation, and logged as one. Why it cannot shows as a
    /// notice.
    pub(super) fn undo_logged(&mut self, seq: u64, cx: &mut Context<Self>) {
        let Some(entry) = FileLog::newest_first(cx)
            .into_iter()
            .find(|entry| entry.seq == seq)
        else {
            return;
        };
        let Some(undo) = entry.undo.clone() else {
            let _ = self.show_notice(Err("that cannot be undone".into()), cx);
            return;
        };
        if entry.undone {
            let _ = self.show_notice(Err("that has been undone already".into()), cx);
            return;
        }
        if let Err(why) = undo.check() {
            let _ = self.show_notice(Err(format!("cannot undo it: {why}")), cx);
            return;
        }
        let logged = Logged::new(format!("Undid: {}", entry.logged.what));
        let changed = undo.dirs();
        self.run_file_op(logged, changed, None, cx, move || {
            undo.run().map(|()| super::file_ops::Done::undoing(seq))
        });
    }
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
