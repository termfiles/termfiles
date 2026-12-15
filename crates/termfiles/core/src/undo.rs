//! Taking a file operation back (see `termfiles_protocol::undo`): its steps
//! checked before any is taken, each against what the ones before it
//! leave, so that a file no longer where the operation left it, or a place
//! taken since, refuses the undo with nothing done; then taken, noting
//! what takes them back in turn (what redoes an undo).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use termfiles_files_core as files;
use termfiles_protocol::undo::{Undo, UndoStep};

/// Whether every step of `undo` can be taken, each after the ones before
/// it, or why not. Reads the disk.
pub fn check(undo: &Undo) -> Result<(), String> {
    let mut state = Planned::default();
    for step in &undo.0 {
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
                        return Err(format!("{} is no longer in the trash", item.from.display()));
                    }
                    state.free(&item.from)?;
                    state.arrive(&item.from);
                }
            }
        }
    }
    Ok(())
}

/// Take the steps of `undo`, once [`check`] has said they can be: the steps
/// that take them back in turn, and why it stopped, if a step failed, with
/// those before it taken. Blocks.
pub fn run(undo: &Undo) -> (Undo, Result<(), String>) {
    let mut back = Vec::with_capacity(undo.0.len());
    let mut outcome = check(undo);
    for step in &undo.0 {
        if outcome.is_err() {
            break;
        }
        let (taken, done) = take(step);
        back.push(taken);
        outcome = done;
    }
    // Taken back last step first.
    let back = back.into_iter().rev().fold(Undo::default(), Undo::then);
    (back, outcome)
}

/// Take `step`: what takes back as much of it as was taken, and why not all.
fn take(step: &UndoStep) -> (UndoStep, Result<(), String>) {
    match step {
        UndoStep::Trash(paths) => {
            let (trashed, outcome) = files::trash(paths);
            (UndoStep::Restore(trashed), outcome)
        }
        UndoStep::MoveBack(pairs) => {
            let mut moved = Vec::with_capacity(pairs.len());
            for (now, back) in pairs {
                if let Err(err) = files::move_path(now, back) {
                    let why = format!("cannot move {} back: {err}", now.display());
                    return (UndoStep::MoveBack(moved), Err(why));
                }
                moved.push((back.clone(), now.clone()));
            }
            (UndoStep::MoveBack(moved), Ok(()))
        }
        UndoStep::Restore(trashed) => {
            let (restored, outcome) = files::restore(trashed);
            let paths = restored.into_iter().map(|item| item.from).collect();
            (UndoStep::Trash(paths), outcome)
        }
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
        assert!(check(&back).unwrap_err().contains("is taken"));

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
        run(&undo).1.unwrap();
        assert_eq!(fs::read_to_string(dir.join("there")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(dir.join("away")).unwrap(), "other");

        // Run again, where it moves back to is taken, by what it moved.
        assert!(check(&undo).unwrap_err().contains("is taken"));
        fs::remove_file(dir.join("away")).unwrap();
        fs::remove_file(dir.join("there")).unwrap();
        assert!(check(&undo).unwrap_err().contains("is no longer there"));
    }

    /// What was moved to another filesystem moves back from it, and, redone,
    /// there again: no rename reaches across.
    #[test]
    fn a_move_across_filesystems_is_taken_back() {
        use std::os::unix::fs::MetadataExt as _;
        let here = TempDir::new("undo-across");
        let memory = Path::new("/dev/shm");
        let device = |path: &Path| fs::metadata(path).map(|meta| meta.dev()).ok();
        if device(memory).is_none_or(|there| Some(there) == device(&here)) {
            eprintln!("no other filesystem to try it with");
            return;
        }
        let there = memory.join(here.file_name().unwrap());
        let _ = fs::remove_dir_all(&there);
        fs::create_dir_all(there.join("folder/sub")).unwrap();
        fs::write(there.join("folder/sub/note"), "mine").unwrap();

        let undo = Undo::default().then(UndoStep::MoveBack(vec![(
            there.join("folder"),
            here.join("folder"),
        )]));
        let (back, undone) = run(&undo);
        let moved = fs::read_to_string(here.join("folder/sub/note")).ok();
        let left = there.join("folder").exists();
        let redone = undone.and_then(|()| run(&back).1);
        let again = fs::read_to_string(there.join("folder/sub/note")).ok();
        let _ = fs::remove_dir_all(&there);

        redone.expect("both ways");
        assert_eq!((moved.as_deref(), left), (Some("mine"), false));
        assert_eq!(again.as_deref(), Some("mine"));
        assert!(!here.join("folder").exists());
    }

    #[test]
    fn steps_with_nothing_to_do_are_left_out() {
        let undo = Undo::default()
            .then(UndoStep::Trash(Vec::new()))
            .then(UndoStep::Restore(Vec::new()));
        assert_eq!(undo.some(), None);
    }
}
