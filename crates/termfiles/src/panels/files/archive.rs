//! A file pane going into an archive and out of it, as into and out of a
//! directory (see [`crate::archives`]): mounted first, unless it is
//! already, and left by going up from the top of its mount, onto the
//! archive.

use crate::archives::{self, Archives, MountError};

use super::*;

impl FilesPanel {
    /// Go to `dir`, mounting each archive the path goes through on the way
    /// (one inside another too): how a layout's pane gets back inside one.
    pub(in crate::panels) fn go_to(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !dir.is_dir()
            && let Some((archive, rest)) = archives::through_archive(&dir)
        {
            return self.enter_archive(archive, rest, window, cx);
        }
        self.navigate_to(dir, cx);
    }

    /// Go into the archive at `archive`, and on to `rest` inside it. The
    /// mount is made off the UI thread; the pane moves once it is. Without
    /// archivemount the archive is opened as a file instead, with the
    /// desktop's application for it.
    pub(super) fn enter_archive(
        &mut self,
        archive: PathBuf,
        rest: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(archives) = Archives::get(cx) else {
            return self.open_as_file(archive, window, cx);
        };
        if let Some(mount) = archives.mount_of(&archive) {
            let inside = mount.at.join(&rest);
            return self.go_to(inside, window, cx);
        }
        let mut plan = archives.plan(&archive);
        let mounter = archives.mounter();
        // What it holds, to tell on leaving whether it was changed.
        let remember = Settings::get(cx).confirm.archive && !plan.read_only;
        let mounting = cx.background_executor().spawn(async move {
            archives::mount(&*mounter, &plan)?;
            if remember {
                plan.contents = Some(archives::fingerprint(&plan.at));
            }
            Ok(plan)
        });
        cx.spawn_in(window, async move |this, cx| {
            let mounted = mounting.await;
            let _ = this.update_in(cx, |panel, window, cx| match mounted {
                Ok(mount) => {
                    let inside = mount.at.join(&rest);
                    cx.update_global::<Archives, _>(|archives, _| archives.add(mount));
                    panel.go_to(inside, window, cx);
                }
                Err(MountError::NotInstalled) => panel.open_as_file(archive, window, cx),
                Err(err) => {
                    let name = archive.file_name().unwrap_or_default().to_string_lossy();
                    let why = format!("cannot open {name} as a folder: {err}");
                    let _ = panel.workspace.update(cx, |workspace, cx| {
                        let _ = workspace.show_notice(Err(why), cx);
                    });
                }
            });
        })
        .detach();
    }

    /// Going up from the top of an archive's mount: to the directory the
    /// archive is in, the cursor on it. Whether the pane was there.
    pub(super) fn leave_archive(&mut self, cx: &mut Context<Self>) -> bool {
        let cwd = self.cwd(cx);
        let Some(mount) = Archives::get(cx).and_then(|archives| archives.mount_at(&cwd)) else {
            return false;
        };
        let archive = mount.archive.clone();
        let (Some(parent), Some(name)) = (archive.parent(), archive.file_name()) else {
            return false;
        };
        self.navigate_to(parent.to_path_buf(), cx);
        let name = name.to_string_lossy().into_owned();
        self.pane.update(cx, |pane, _| pane.put_cursor_on(&name));
        true
    }

    /// Hand the file at `path` to be opened as a file (see
    /// [`Workspace::open_file`]).
    pub(super) fn open_as_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity_id();
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_file(path, me, window, cx);
        });
    }

    /// `path` as the UI shows it: through the archive a mount is of.
    pub(in crate::panels) fn shown(path: &Path, cx: &App) -> PathBuf {
        Archives::get(cx).map_or_else(|| path.to_path_buf(), |archives| archives.shown(path))
    }
}
