//! A file pane, its core and its UI made and connected (see AGENTS.md,
//! "How the crates are split").
//!
//! Self-contained like its terminal sibling: nothing here reaches back into
//! the application, which places the pane, frames it and decides what a
//! drop or a double click does.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Entity};
use termfiles_files_core::{Changed, Files};
use termfiles_jobs::{jobs, run_jobs};

pub use termfiles_files_core::{
    Match, Transfer, Trashed, create, delete_permanently, destinations, expand_user_path,
    fuzzy_match, home_dir, is_makeable, is_name, read_listing, rename, restore, transfer,
    transfer_each, trash, use_trash_on_this_thread,
};
pub use termfiles_files_protocol::{
    Columns, Command, Entry, Held, Kind, Listing, Row, Sort, SortKey, State, Update, ViewOptions,
};
pub use termfiles_files_ui::{
    CursorMoved, DraggedFiles, FILES_ICON, FileDrop, FilesPane, FilesPaneElement, FilesStyle,
    format_size, format_time, format_time_of_day, home_relative, icon_path,
};

/// How long a file pane waits after a change in its directory before it
/// reads it again, gathering the changes that come with it: a copy of many
/// files is one read, not one per file.
const SETTLE: Duration = Duration::from_millis(100);

/// A new file pane on `cwd`, showing its rows as `view` says, with the
/// cursor allowed on no row when `empty_cursor`. It reads nothing until it
/// is sent `Command::Reload`, and follows changes on disk once it is sent
/// `Command::Watch`.
///
/// The UI hands its commands to the core directly. The core's reads are
/// run here, and the listing, once read, handed to the UI; so is a reread
/// after its directory changes. The core lives as long as the UI does: the
/// reads and the watch hold it only weakly, and stop once it is gone.
pub fn new_files(
    cwd: PathBuf,
    view: ViewOptions,
    empty_cursor: bool,
    cx: &mut App,
) -> Entity<FilesPane> {
    let (queue, reads) = jobs();
    let (changes, heard) = flume::unbounded::<()>();
    let changed: Changed = Arc::new(move || {
        let _ = changes.send(());
    });
    let core = Rc::new(RefCell::new(Files::new(
        cwd,
        view,
        empty_cursor,
        queue,
        changed,
    )));
    let state = core.borrow().state().clone();
    let send = {
        let core = core.clone();
        Rc::new(move |command| core.borrow_mut().handle(command))
    };
    let pane = cx.new(|_| FilesPane::new(state, send));
    let (core, ui) = (Rc::downgrade(&core), pane.downgrade());
    run_jobs(
        reads,
        {
            let ui = ui.clone();
            move |listed, cx| {
                let update = core
                    .upgrade()
                    .and_then(|core| core.borrow_mut().finish(listed));
                if let Some(update) = update {
                    let _ = ui.update(cx, |pane, cx| pane.apply(update, cx));
                }
            }
        },
        cx,
    );
    // A watch's thread tells of each change; nothing does until the pane
    // is watched, so under test, where a thread waking the UI is refused,
    // this waits quietly.
    cx.spawn(async move |cx| {
        while heard.recv_async().await.is_ok() {
            cx.background_executor().timer(SETTLE).await;
            heard.drain();
            let reread = ui.update(cx, |pane, cx| pane.send(Command::Reload, cx));
            if reread.is_err() {
                break;
            }
        }
    })
    .detach();
    pane
}
