//! What this termfiles has done to files, for as long as it runs: each
//! copy, move, trash, deletion, rename, file made, archive made or taken
//! apart, and archive written back, in the order they ended, with whether
//! each went through. Workspace: Show File Log (`workspace::ShowFileLog`)
//! lists them in the palette, newest first; choosing one lists what it
//! did item by item. A file log pane (`log = {}` in a layout, or
//! Workspace: Open File Log) shows them as they come; see
//! [`super::log_pane`].
//!
//! The log is the process's (a gpui global), shared by its windows, and
//! goes with it: nothing is written to disk. It keeps the latest
//! [`KEPT`] entries.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::{App, Context, Global, Window};

use crate::palette::Palette;

use super::files::FilesPanel;
use super::name_taken::Settled;
use super::panel::home_relative;
use super::prompts::Pick;
use super::undo::Undo;
use super::workspace::Workspace;

/// How many entries the log keeps; older ones go.
pub(super) const KEPT: usize = 1000;

/// What an operation is to be logged as: a line, and what it did item by
/// item when that says more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Logged {
    pub(super) what: String,
    pub(super) details: Vec<String>,
}

impl Logged {
    pub(super) fn new(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            details: Vec::new(),
        }
    }

    pub(super) fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

/// One operation done, or tried.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    /// Its number in the log, from the first: what a pane showing the log
    /// keeps an entry it has opened by, as entries come and go.
    pub(super) seq: u64,
    pub(super) at: SystemTime,
    pub(super) logged: Logged,
    /// Why it failed, if it did (a part may have been done).
    pub(super) failed: Option<String>,
    /// What takes it back, for one that went through and can be undone
    /// (see [`super::undo`]).
    pub(super) undo: Option<Undo>,
    /// Undone already; for an undo, redone.
    pub(super) undone: bool,
    /// Whether it is an operation, or the undo or redo of one.
    pub(super) kind: Kind,
}

/// What an entry is: an operation, or taking one back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    /// An operation done on files.
    #[default]
    Done,
    /// The undo of the entry of this number; its `undo` redoes it.
    Undid(u64),
    /// The redo of the entry of this number, an undo; its `undo` undoes it
    /// again, as an operation's does.
    Redid(u64),
}

/// The log.
#[derive(Default)]
pub(super) struct FileLog {
    /// Oldest first.
    entries: VecDeque<Entry>,
    /// The `seq` the next entry gets.
    next: u64,
}

impl Global for FileLog {}

impl FileLog {
    /// Note `logged` as done, or as failed with `failed`. Whoever observes
    /// the log (`cx.observe_global::<FileLog>`) hears of it.
    pub(super) fn record(cx: &mut App, logged: Logged, failed: Option<String>) {
        Self::record_undoable(cx, logged, failed, None);
    }

    /// [`Self::record`], with what undoes it.
    pub(super) fn record_undoable(
        cx: &mut App,
        logged: Logged,
        failed: Option<String>,
        undo: Option<Undo>,
    ) {
        Self::record_as(cx, logged, failed, undo, Kind::Done);
    }

    /// [`Self::record_undoable`], as an entry of `kind`.
    pub(super) fn record_as(
        cx: &mut App,
        logged: Logged,
        failed: Option<String>,
        undo: Option<Undo>,
        kind: Kind,
    ) {
        let log = cx.default_global::<FileLog>();
        let seq = log.next;
        log.next += 1;
        log.entries.push_back(Entry {
            seq,
            at: SystemTime::now(),
            logged,
            failed,
            undo,
            undone: false,
            kind,
        });
        while log.entries.len() > KEPT {
            log.entries.pop_front();
        }
    }

    /// Mark the entry `seq` undone.
    pub(super) fn mark_undone(cx: &mut App, seq: u64) {
        let log = cx.default_global::<FileLog>();
        if let Some(entry) = log.entries.iter_mut().find(|entry| entry.seq == seq) {
            entry.undone = true;
        }
    }

    /// The entries, newest first.
    pub(super) fn newest_first(cx: &App) -> Vec<Entry> {
        cx.try_global::<FileLog>()
            .map(|log| log.entries.iter().rev().cloned().collect())
            .unwrap_or_default()
    }
}

/// An entry as a row of the palette, or of a file log pane: its time, a
/// mark if it failed, and its line (with why, if it failed).
pub(super) fn row(entry: &Entry) -> String {
    let time = termfiles_files::format_time_of_day(entry.at);
    match &entry.failed {
        None => format!("{time}  {}", entry.logged.what),
        Some(why) => format!("{time}  ✗ {} — {why}", entry.logged.what),
    }
}

/// `path` for a person to read in the log: inside an archive as the path
/// through the archive, and from `~` where it is in home.
pub(super) fn shown(path: &Path, cx: &App) -> String {
    home_relative(&FilesPanel::shown(path, cx))
}

/// The lines saying what went to the trash to make room, of `settled`.
pub(super) fn made_room<'a>(
    settled: impl IntoIterator<Item = &'a Settled>,
    cx: &App,
) -> Vec<String> {
    settled
        .into_iter()
        .filter(|settled| settled.replace)
        .map(|settled| format!("{} to the trash, to make room", shown(&settled.to, cx)))
        .collect()
}

/// "1 item", "3 items".
pub(super) fn items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// What a copy or a move (`verb`, "Copied" or "Moved") of each pair's
/// first to its place is logged as.
pub(super) fn transferred(verb: &str, pairs: &[(PathBuf, Settled)], cx: &App) -> Logged {
    let room = made_room(pairs.iter().map(|(_, settled)| settled), cx);
    let what = match pairs {
        [(from, settled)] => {
            let mut what = format!("{verb} {} to {}", shown(from, cx), shown(&settled.to, cx));
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            what
        }
        many => {
            let into = many[0].1.to.parent().unwrap_or(Path::new("/"));
            format!("{verb} {} into {}", items(many.len()), shown(into, cx))
        }
    };
    let mut details: Vec<String> = pairs
        .iter()
        .map(|(from, settled)| format!("{} → {}", shown(from, cx), shown(&settled.to, cx)))
        .collect();
    details.extend(room);
    if pairs.len() == 1 {
        details.clear();
    }
    Logged::new(what).with_details(details)
}

/// What an operation on each of `paths` is logged as: `one` with the one's
/// path, or `many` with how many, and each path in the details.
pub(super) fn on_paths(
    paths: &[PathBuf],
    one: impl Fn(&str) -> String,
    many: impl Fn(&str) -> String,
    cx: &App,
) -> Logged {
    match paths {
        [path] => Logged::new(one(&shown(path, cx))),
        paths => Logged::new(many(&items(paths.len())))
            .with_details(paths.iter().map(|path| shown(path, cx)).collect()),
    }
}

impl Workspace {
    /// List the file operations done so far, newest first.
    pub(super) fn show_file_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = FileLog::newest_first(cx);
        if entries.is_empty() {
            let _ = self.show_notice(Ok("No file operations yet".into()), cx);
            return;
        }
        let rows = entries.iter().map(row).collect();
        self.palette = Some(Palette::pick(
            "File operations, newest first",
            rows,
            window,
            cx,
        ));
        self.pick = Some(Pick::FileLog(entries));
        cx.notify();
    }

    /// An entry chosen in the log: what it did item by item, if it did more
    /// than its line says.
    pub(super) fn file_log_picked(
        &mut self,
        entries: Vec<Entry>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = entries.into_iter().nth(ix) else {
            return;
        };
        if entry.logged.details.is_empty() {
            return;
        }
        let mut rows = vec![row(&entry)];
        rows.extend(
            entry
                .logged
                .details
                .iter()
                .map(|detail| format!("    {detail}")),
        );
        self.palette = Some(Palette::pick("What it did", rows, window, cx));
        self.pick = Some(Pick::FileLogDetails);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_log_keeps_the_latest_and_lists_them_newest_first(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(FileLog::newest_first(cx).is_empty());
            for n in 0..KEPT + 5 {
                FileLog::record(cx, Logged::new(format!("op {n}")), None);
            }
            FileLog::record(cx, Logged::new("broke"), Some("no room".into()));
            let entries = FileLog::newest_first(cx);
            assert_eq!(entries.len(), KEPT);
            assert_eq!(entries[0].logged.what, "broke");
            assert!(row(&entries[0]).ends_with("✗ broke — no room"));
            assert_eq!(entries[1].logged.what, format!("op {}", KEPT + 4));
            assert_eq!(entries[KEPT - 1].logged.what, "op 6", "the oldest went");
        });
    }
}
