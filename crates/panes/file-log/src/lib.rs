//! The file log and its panes, made and connected (see AGENTS.md, "How the
//! crates are split").
//!
//! The log is the process's, a gpui global shared by its windows: [`Log`]
//! notes an operation in it, and each pane made by [`new_file_log`] is
//! shown it again as it changes. `U` is what takes an entry back, which
//! is the app's.

use gpui::{App, AppContext as _, Entity, Global};
use termfiles_file_log_core::FileLog;

pub use termfiles_file_log_core::{KEPT, Record};
pub use termfiles_file_log_protocol::{Entry, Kind, Logged, State};
pub use termfiles_file_log_ui::{FileLogPane, FileLogStyle, UndoAsked, row};

/// The process's file log. Whoever observes it
/// (`cx.observe_global::<Log<U>>`) hears of each change.
pub struct Log<U>(FileLog<U>);

impl<U> Default for Log<U> {
    fn default() -> Self {
        Self(FileLog::default())
    }
}

impl<U: 'static> Global for Log<U> {}

impl<U: Clone + 'static> Log<U> {
    /// Note `logged` as done, or as failed with `failed`.
    pub fn record(cx: &mut App, logged: Logged, failed: Option<String>) {
        Self::record_as(cx, logged, failed, None, Kind::Done);
    }

    /// [`Self::record`], with what undoes it.
    pub fn record_undoable(cx: &mut App, logged: Logged, failed: Option<String>, undo: Option<U>) {
        Self::record_as(cx, logged, failed, undo, Kind::Done);
    }

    /// [`Self::record_undoable`], as an entry of `kind`.
    pub fn record_as(
        cx: &mut App,
        logged: Logged,
        failed: Option<String>,
        undo: Option<U>,
        kind: Kind,
    ) {
        cx.default_global::<Self>()
            .0
            .record(logged, failed, undo, kind);
    }

    /// Mark the entry `seq` undone.
    pub fn mark_undone(cx: &mut App, seq: u64) {
        cx.default_global::<Self>().0.mark_undone(seq);
    }

    /// The entries, newest first.
    pub fn newest_first(cx: &App) -> Vec<Record<U>> {
        cx.try_global::<Self>()
            .map(|log| log.0.newest_first())
            .unwrap_or_default()
    }

    /// The log as a pane draws it.
    fn state(cx: &App) -> State {
        cx.try_global::<Self>()
            .map(|log| log.0.state())
            .unwrap_or_default()
    }
}

/// A pane showing the log `Log<U>`, kept up to date as it changes.
pub fn new_file_log<U: Clone + 'static>(cx: &mut App) -> Entity<FileLogPane> {
    let state = Log::<U>::state(cx);
    cx.new(|cx: &mut gpui::Context<FileLogPane>| {
        cx.observe_global::<Log<U>>(|pane, cx| pane.show(Log::<U>::state(cx), cx))
            .detach();
        FileLogPane::new(state)
    })
}
