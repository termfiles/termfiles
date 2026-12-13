//! Moving files to the trash, and deleting them permanently.

use super::*;

impl Workspace {
    /// Move `paths` to the trash, asking first if `[confirm]` says to.
    pub(in crate::panels) fn trash_files(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        // The trash for a file on another file system is at that file
        // system's top, which for one in an archive is inside the archive.
        let core = crate::work::Core::get(cx);
        let in_archive = paths.iter().any(|path| {
            core.ask(|answer| termfiles_protocol::work::Command::MountHolding(path.clone(), answer))
                .is_some()
        });
        if in_archive {
            let why = "a file in an archive has no trash to go to: delete it permanently instead";
            let _ = self.show_notice(Err(why.into()), cx);
            return;
        }
        if !crate::settings::get(cx).confirm.trash {
            return self.run_trash(paths, cx);
        }
        let row = format!("Move {} to the trash", called(&paths));
        self.ask_confirm("Trash?", row, ConfirmFor::Trash { paths }, window, cx);
    }

    pub(super) fn run_trash(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let changed = parents(&paths);
        let logged = on_paths(
            &paths,
            |one| format!("Moved {one} to the trash"),
            |many| format!("Moved {many} to the trash"),
            cx,
        );
        self.run_file_op(logged, changed, None, cx, move |core| {
            let trashed = core.ask(|answer| Command::Trash(paths, answer))?;
            Ok(Done::default().with_undo(Undo::default().then(UndoStep::Restore(trashed))))
        });
    }

    /// Delete `paths` permanently, asking first unless `[confirm]` says not to.
    pub(in crate::panels) fn ask_delete_permanently(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        if !crate::settings::get(cx).confirm.delete {
            return self.run_delete_permanently(paths, cx);
        }
        let row = format!(
            "Delete {} permanently: this cannot be undone",
            called(&paths)
        );
        let what = ConfirmFor::DeletePermanently { paths };
        self.ask_confirm("Delete permanently?", row, what, window, cx);
    }

    pub(super) fn run_delete_permanently(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let changed = parents(&paths);
        let logged = on_paths(
            &paths,
            |one| format!("Deleted {one} permanently"),
            |many| format!("Deleted {many} permanently"),
            cx,
        );
        self.run_file_op(logged, changed, None, cx, move |core| {
            core.ask(|answer| Command::DeletePermanently(paths, answer))
                .map(|()| Done::default())
        });
    }
}
