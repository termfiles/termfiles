//! A preview pane, its core and its UI made and connected (see AGENTS.md,
//! "How the crates are split").
//!
//! Self-contained like its file pane and terminal siblings: nothing here
//! reaches back into the application; what only the application knows
//! (whether a file holds an archive) it is handed.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use termfiles_jobs::{jobs, run_jobs};
use termfiles_preview_core::Preview;

pub use termfiles_preview_protocol::{Command, Content, ENTRY_LIMIT, State, TEXT_LIMIT};
pub use termfiles_preview_ui::{PreviewPane, PreviewStyle, PreviewView};

/// A new, empty preview, telling archives by `is_archive`.
///
/// The UI hands its commands to the core directly. The core's reads are
/// run here, and what it shows once one is done is handed to the UI. The
/// core lives as long as the UI does: the reads hold it only weakly, and
/// stop being run once it is gone.
pub fn new_preview(is_archive: fn(&Path) -> bool, cx: &mut App) -> Entity<PreviewPane> {
    let (queue, reads) = jobs();
    let core = Rc::new(RefCell::new(Preview::new(is_archive, queue)));
    let send = {
        let core = core.clone();
        Rc::new(move |command| core.borrow_mut().handle(command))
    };
    let pane = cx.new(|_| PreviewPane::new(send));
    let (core, ui) = (Rc::downgrade(&core), pane.downgrade());
    run_jobs(
        reads,
        move |read, cx| {
            let state = core
                .upgrade()
                .and_then(|core| core.borrow_mut().finish(read));
            if let Some(state) = state {
                let _ = ui.update(cx, |pane, cx| pane.apply(state, cx));
            }
        },
        cx,
    );
    pane
}
