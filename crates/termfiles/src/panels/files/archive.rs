//! A file pane going into an archive and out of it, as into and out of a
//! directory (see [`crate::archives`]): mounted first, unless it is
//! already, and left by going up from the top of its mount, onto the
//! archive.

use gpui::Task;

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
    /// mount is made off the UI thread, saying so while it is, and the pane
    /// moves once it is there, unless it has moved elsewhere meanwhile.
    /// Panes going into an archive being mounted wait on that mount. Without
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
        let name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let opening = format!("Opening {name}…");
        let joined =
            cx.update_global::<Archives, _>(|archives, _| archives.join_mounting(&archive));
        // The mount reports the error, and why it failed.
        let first = joined.is_none();
        let mounting = joined.unwrap_or_else(|| {
            let mounting = start_mount(&archive, cx);
            cx.update_global::<Archives, _>(|archives, _| {
                archives.start_mounting(archive.clone(), mounting.clone());
            });
            // Once the workspace is free: a layout's pane comes here while
            // the workspace is being built.
            let workspace = self.workspace.clone();
            let opening = opening.clone();
            cx.defer(move |cx| {
                let _ = workspace.update(cx, |workspace, cx| workspace.show_waiting(opening, cx));
            });
            mounting
        });
        let from = self.cwd(cx);
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mounted = mounting.await;
            // Done with whatever comes of the pane, which may have closed.
            let last = cx
                .update(|_, cx| {
                    cx.update_global::<Archives, _>(|archives, _| {
                        archives.done_waiting(&archive, &mounted)
                    })
                })
                .unwrap_or(true);
            if first {
                let _ = workspace.update(cx, |workspace, cx| workspace.end_waiting(&opening, cx));
            }
            let _ = this.update_in(cx, |panel, window, cx| {
                // Gone elsewhere while it waited: it stays there.
                let moved = panel.cwd(cx) != from;
                match mounted {
                    Ok(mount) if !moved => panel.go_to(mount.at.join(&rest), window, cx),
                    Ok(_) => {}
                    Err(MountError::NotInstalled) if first && !moved => {
                        panel.open_as_file(archive, window, cx);
                    }
                    Err(err) if first => {
                        let why = format!("cannot open {name} as a folder: {err}");
                        let _ = panel.workspace.update(cx, |workspace, cx| {
                            let _ = workspace.show_notice(Err(why), cx);
                        });
                    }
                    Err(_) => {}
                }
            });
            // The last to wait, and no one went in: the mount can go.
            if last {
                let _ = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.release_archives(window, cx);
                });
            }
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
        self.send(Command::PutCursorOn(name), cx);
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

/// Start mounting `archive`, off the UI thread, for any number of panes to
/// wait on. A mount that cannot be made says why; one with archives not set
/// up (no runtime directory) is not called for.
fn start_mount(archive: &Path, cx: &mut App) -> archives::Mounting {
    use futures::FutureExt as _;
    let Some(archives) = Archives::get(cx) else {
        return Task::ready(Err(MountError::NotInstalled)).shared();
    };
    let mut plan = archives.plan(archive);
    let mounter = archives.mounter();
    // What it holds, to tell on leaving whether it was changed.
    let remember = crate::settings::get(cx).confirm.archive && !plan.read_only;
    cx.background_executor()
        .spawn(async move {
            archives::mount(&*mounter, &plan)?;
            if remember {
                plan.contents = Some(archives::fingerprint(&plan.at));
            }
            Ok(plan)
        })
        .shared()
}
