//! What the file log's core and UI share (see AGENTS.md,
//! "How the crates are split"): an operation as logged, and the log as a
//! pane draws it.

use std::sync::Arc;
use std::time::SystemTime;

/// What an operation is to be logged as: a line, and what it did item by
/// item when that says more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Logged {
    pub what: String,
    pub details: Vec<String>,
}

impl Logged {
    pub fn new(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            details: Vec::new(),
        }
    }

    pub fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

/// What an entry is: an operation, or taking one back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// An operation done on files.
    #[default]
    Done,
    /// The undo of the entry of this number; what undoes it redoes that.
    Undid(u64),
    /// The redo of the entry of this number, an undo; what undoes it
    /// undoes that again, as an operation's does.
    Redid(u64),
}

/// One operation done, or tried, as a pane shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its number in the log, from the first: what a pane keeps an entry it
    /// has opened by, as entries come and go.
    pub seq: u64,
    pub at: SystemTime,
    pub logged: Logged,
    /// Why it failed, if it did (a part may have been done).
    pub failed: Option<String>,
    /// Whether something can take it back.
    pub undoable: bool,
    /// Undone already; for an undo, redone.
    pub undone: bool,
    pub kind: Kind,
}

/// The log as a pane draws it: its entries, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub entries: Arc<[Entry]>,
}

/// One operation done, or tried, with what undoes it.
#[derive(Clone, Debug)]
pub struct Record<U> {
    /// Its number in the log, from the first.
    pub seq: u64,
    pub at: SystemTime,
    pub logged: Logged,
    /// Why it failed, if it did (a part may have been done).
    pub failed: Option<String>,
    /// What takes it back, for one that can be undone; of one that failed,
    /// the part it did.
    pub undo: Option<U>,
    /// Undone already; for an undo, redone.
    pub undone: bool,
    /// Whether it is an operation, or the undo or redo of one.
    pub kind: Kind,
}

impl<U> Record<U> {
    /// The entry as a pane shows it.
    pub fn shown(&self) -> Entry {
        Entry {
            seq: self.seq,
            at: self.at,
            logged: self.logged.clone(),
            failed: self.failed.clone(),
            undoable: self.undo.is_some(),
            undone: self.undone,
            kind: self.kind,
        }
    }
}
