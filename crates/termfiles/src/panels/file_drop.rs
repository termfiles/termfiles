//! Files dropped on a file pane: moved into the directory they were dropped
//! on, or copied there with Ctrl held at the drop.
//!
//! The files come from another pane's row or from outside the window alike
//! (see `termfiles_files::DraggedFiles`); a drop on a terminal types their
//! paths instead (`TerminalPanel::type_paths`). Nothing is written over: a
//! drop that would is refused, and a notice says why.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};

use termfiles_files::{FileDrop, Transfer, transfer};

use super::panel::Panel;
use super::workspace::Workspace;

impl Workspace {
    /// Move or copy what `drop` carries into its directory, off the UI
    /// thread (a copy can be large, and a move across filesystems is one),
    /// then reread every file pane showing a directory that changed.
    pub(super) fn drop_files(
        &mut self,
        drop: FileDrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let how = if window.modifiers().control {
            Transfer::Copy
        } else {
            Transfer::Move
        };
        let mut changed = vec![drop.into.clone()];
        if how == Transfer::Move {
            changed.extend(
                drop.paths
                    .iter()
                    .filter_map(|path| path.parent().map(Path::to_path_buf)),
            );
        }
        let done = cx
            .background_executor()
            .spawn(async move { transfer(&drop.paths, &drop.into, how) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |workspace, cx| {
                if let Err(err) = done {
                    let _ = workspace.show_notice(Err(err), cx);
                }
                // Also after an error: one halfway has done part of it.
                workspace.reload_listings(&changed, cx);
            });
        })
        .detach();
    }

    /// Reread the file panes showing any of `dirs`. A watched pane would
    /// see the change itself; this is for one whose directory could not be
    /// watched, and costs a watched one only a second read.
    pub(super) fn reload_listings(&self, dirs: &[PathBuf], cx: &mut App) {
        for panel in self.all_panels(cx) {
            if let Panel::Files(files) = panel
                && dirs.contains(&files.read(cx).cwd(cx))
            {
                files.update(cx, |files, cx| files.reload(cx));
            }
        }
    }
}
