//! What takes a file operation back (see the UI's `undo`): its steps, as
//! the operation notes them, for the core to check and take.

use std::path::{Path, PathBuf};

use termfiles_files_protocol::Trashed;

/// One step taking an operation back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoStep {
    /// Move these, which it made, to the trash.
    Trash(Vec<PathBuf>),
    /// Move each first, where it moved it, back to the second.
    MoveBack(Vec<(PathBuf, PathBuf)>),
    /// Put these, which it trashed, back.
    Restore(Vec<Trashed>),
}

/// The steps taking an operation back, in the order they are taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Undo(pub Vec<UndoStep>);

impl Undo {
    pub fn then(mut self, step: UndoStep) -> Self {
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
    pub fn some(self) -> Option<Self> {
        (!self.0.is_empty()).then_some(self)
    }

    /// The directories its steps change, to read again.
    pub fn dirs(&self) -> Vec<PathBuf> {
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
