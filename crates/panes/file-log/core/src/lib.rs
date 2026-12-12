//! The file log: what this termfiles has done to files, for as long as it
//! runs, in the order the operations ended, with whether each went
//! through. It keeps the latest [`KEPT`] entries, and writes nothing to
//! disk.
//!
//! What takes an entry back is the app's, so the log holds it as a `U` it
//! knows nothing of.

use std::collections::VecDeque;
use std::time::SystemTime;

pub use termfiles_file_log_protocol::{Entry, Kind, Logged, State};

/// How many entries the log keeps; older ones go.
pub const KEPT: usize = 1000;

/// One operation done, or tried, with what undoes it.
#[derive(Clone, Debug)]
pub struct Record<U> {
    /// Its number in the log, from the first.
    pub seq: u64,
    pub at: SystemTime,
    pub logged: Logged,
    /// Why it failed, if it did (a part may have been done).
    pub failed: Option<String>,
    /// What takes it back, for one that went through and can be undone.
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

/// The log.
#[derive(Debug)]
pub struct FileLog<U> {
    /// Oldest first.
    records: VecDeque<Record<U>>,
    /// The `seq` the next entry gets.
    next: u64,
}

impl<U> Default for FileLog<U> {
    fn default() -> Self {
        Self {
            records: VecDeque::new(),
            next: 0,
        }
    }
}

impl<U: Clone> FileLog<U> {
    /// Note `logged`, an entry of `kind`, as done, or as failed with
    /// `failed`, and taken back by `undo`.
    pub fn record(&mut self, logged: Logged, failed: Option<String>, undo: Option<U>, kind: Kind) {
        let seq = self.next;
        self.next += 1;
        self.records.push_back(Record {
            seq,
            at: SystemTime::now(),
            logged,
            failed,
            undo,
            undone: false,
            kind,
        });
        while self.records.len() > KEPT {
            self.records.pop_front();
        }
    }

    /// Mark the entry `seq` undone.
    pub fn mark_undone(&mut self, seq: u64) {
        if let Some(record) = self.records.iter_mut().find(|record| record.seq == seq) {
            record.undone = true;
        }
    }

    /// The entries, newest first.
    pub fn newest_first(&self) -> Vec<Record<U>> {
        self.records.iter().rev().cloned().collect()
    }

    /// The log as a pane draws it.
    pub fn state(&self) -> State {
        State {
            entries: self.records.iter().rev().map(Record::shown).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_the_latest_and_lists_them_newest_first() {
        let mut log = FileLog::<()>::default();
        assert!(log.newest_first().is_empty());
        for n in 0..KEPT + 5 {
            log.record(Logged::new(format!("op {n}")), None, None, Kind::Done);
        }
        log.record(
            Logged::new("broke"),
            Some("no room".into()),
            None,
            Kind::Done,
        );
        let records = log.newest_first();
        assert_eq!(records.len(), KEPT);
        assert_eq!(records[0].logged.what, "broke");
        assert_eq!(records[0].failed.as_deref(), Some("no room"));
        assert_eq!(records[1].logged.what, format!("op {}", KEPT + 4));
        assert_eq!(records[KEPT - 1].logged.what, "op 6", "the oldest went");
        assert_eq!(log.state().entries.len(), KEPT);
    }

    #[test]
    fn an_entry_marked_undone_says_so() {
        let mut log = FileLog::default();
        log.record(Logged::new("made"), None, Some(1), Kind::Done);
        let seq = log.newest_first()[0].seq;
        log.mark_undone(seq);
        let shown = &log.state().entries[0];
        assert!(shown.undone && shown.undoable);
    }
}
