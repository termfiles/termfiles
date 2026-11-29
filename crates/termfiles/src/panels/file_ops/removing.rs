//! Moving files to the trash, and deleting them for good.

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
        let in_archive = crate::archives::Archives::get(cx).is_some_and(|archives| {
            paths
                .iter()
                .any(|path| archives.mount_holding(path).is_some())
        });
        if in_archive {
            let why = "a file in an archive has no trash to go to: delete it for good instead";
            let _ = self.show_notice(Err(why.into()), cx);
            return;
        }
        if !Settings::get(cx).confirm.trash {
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
        self.run_file_op(logged, changed, None, cx, move || {
            let trashed = trash(&paths)?;
            Ok(Done::default().with_undo(Undo::default().then(UndoStep::Restore(trashed))))
        });
    }

    /// Delete `paths` for good, asking first unless `[confirm]` says not to.
    pub(in crate::panels) fn ask_delete_for_good(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        if !Settings::get(cx).confirm.delete {
            return self.run_delete_for_good(paths, cx);
        }
        let row = format!(
            "Delete {} for good: there is no getting it back",
            called(&paths)
        );
        let what = ConfirmFor::DeleteForGood { paths };
        self.ask_confirm("Delete for good?", row, what, window, cx);
    }

    pub(super) fn run_delete_for_good(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let changed = parents(&paths);
        let logged = on_paths(
            &paths,
            |one| format!("Deleted {one} for good"),
            |many| format!("Deleted {many} for good"),
            cx,
        );
        self.run_file_op(logged, changed, None, cx, move || {
            delete_for_good(&paths).map(|()| Done::default())
        });
    }
}
