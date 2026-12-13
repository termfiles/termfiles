//! Making an archive of files: Compress… (`files::Compress`) on the
//! selection, or the row under the cursor, opens a modal ([`dialog`]) with
//! the archive's name, its format, how hard to compress, a password (zip
//! only), splitting it into parts, and "smart" contents. The app's core
//! then makes it beside the files (see `termfiles_core::compress`), off the
//! UI thread, saying so while it does. A name taken is dealt with as
//! `[name-taken]` says, as it is for a copy (see [`super::name_taken`]).

mod dialog;

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, EntityId, Window};
use termfiles_protocol::compress::{Making, part_path};
use termfiles_protocol::work::Command;

pub(super) use dialog::CompressDialog;
use dialog::DialogEvent;

use super::file_ops::Done;
use super::name_taken::{Outcome, Settled, Wanted, make_room};
use super::undo::{Undo, UndoStep};
use super::workspace::Workspace;

/// An archive to make, as the modal has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Request {
    /// The pane to put the cursor of on the archive.
    pub(super) panel: EntityId,
    /// The directory the archive goes in.
    pub(super) into: PathBuf,
    /// What goes in it, and how.
    pub(super) making: Making,
}

/// The name offered for an archive of `paths`, whatever goes in it: one
/// file's name without its extension, one folder's name, or for several,
/// the name of the folder they are in.
pub(super) fn offered_name(paths: &[PathBuf]) -> String {
    let name_of = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    match paths {
        [one] if one.is_dir() => name_of(one),
        [one] => one
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned()),
        many => many.first().and_then(|first| name_of(first.parent()?)),
    }
    .unwrap_or_else(|| "archive".to_string())
}

impl Workspace {
    /// Open the Compress modal for `paths`, from pane `panel`.
    pub(super) fn ask_compress(
        &mut self,
        panel: EntityId,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.compress_dialog.is_some() {
            return;
        }
        let dialog = cx.new(|cx| CompressDialog::new(panel, paths, window, cx));
        cx.subscribe_in(&dialog, window, Self::on_compress_dialog)
            .detach();
        self.compress_dialog = Some(dialog);
        cx.notify();
    }

    fn on_compress_dialog(
        &mut self,
        dialog: &Entity<CompressDialog>,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        dialog.update(cx, |dialog, cx| dialog.restore_focus(window, cx));
        self.compress_dialog = None;
        cx.notify();
        if let DialogEvent::Compress(request) = event {
            self.compress(request.clone(), window, cx);
        }
    }

    /// The open Compress modal, a click outside closing it (see
    /// [`super::modal`]).
    pub(super) fn render_compress_dialog(&self) -> Option<impl gpui::IntoElement + use<>> {
        let dialog = self.compress_dialog.clone()?;
        Some(super::modal::modal(dialog, 64.0, |dialog, cx| {
            dialog.cancel(cx)
        }))
    }

    /// Make the archive `request` says, under another name if its own is
    /// taken (as `[name-taken]` says), and put the cursor of its pane on it
    /// (on its first part, split).
    pub(super) fn compress(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let making = &request.making;
        let mut wanted = Wanted::new(request.into.join(&making.file), false);
        wanted.sources = making
            .names
            .iter()
            .map(|name| making.base.join(name))
            .collect();
        // A folder going in as its contents.
        if making.base != request.into {
            wanted.sources.push(making.base.clone());
        }
        if making.part_size.is_some() {
            wanted.also = Some(|to| part_path(to, 1));
        }
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = super::name_taken::only(outcome) else {
                return;
            };
            let mut request = request;
            request.making.file = settled
                .to
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            workspace.make_compressed(request, settled, cx);
        };
        self.settle_names(vec![wanted], "made", window, cx, Box::new(then));
    }

    /// Make the archive `request` says at `settled`'s place.
    fn make_compressed(&mut self, request: Request, settled: Settled, cx: &mut Context<Self>) {
        let to = settled.to.clone();
        let saying = format!("Compressing into {}…", request.making.file);
        let panel = request.panel;
        let changed = vec![request.into.clone()];
        let sources: Vec<PathBuf> = request
            .making
            .names
            .iter()
            .map(|name| request.making.base.join(name))
            .collect();
        let into = super::file_log::shown(&to, cx);
        let mut logged = super::file_log::on_paths(
            &sources,
            |one| format!("Compressed {one} into {into}"),
            |many| format!("Compressed {many} into {into}"),
            cx,
        );
        logged
            .details
            .extend(super::file_log::made_room([&settled], cx));
        self.run_file_op_saying(
            Some(saying),
            logged,
            changed,
            Some(panel),
            cx,
            move |core| {
                let room = make_room(core, [&settled])?;
                let (first, made) = core.ask(|answer| Command::Compress {
                    making: request.making,
                    to,
                    answer,
                })?;
                // Undone, the archive goes, or each of its parts, and what was
                // put in the trash to make room comes back.
                let undo = Undo::default()
                    .then(UndoStep::Trash(made))
                    .then(UndoStep::Restore(room));
                Ok(Done::made(Some(first)).with_undo(undo))
            },
        );
    }
}

#[cfg(test)]
mod tests;
