//! A file pane going into an archive and out of it, as into and out of a
//! directory (the core's `archives`): mounted first, unless it is
//! already, and left by going up from the top of its mount, onto the
//! archive.

use std::collections::HashMap;

use futures::future::Shared;
use gpui::{Global, Task};
use termfiles_protocol::archives::{Mount, MountError};
use termfiles_protocol::work;

use crate::work::Core;

use super::*;

impl FilesPanel {
    /// Go to `dir`, mounting each archive the path goes through on the way
    /// (one inside another too): how a layout's pane gets back inside one.
    pub fn go_to(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_dir()
            && let Some((archive, rest)) =
                Core::get(cx).ask(|answer| work::Command::ThroughArchive(dir.clone(), answer))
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
    pub fn enter_archive(
        &mut self,
        archive: PathBuf,
        rest: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let core = Core::get(cx);
        if !core.ask(work::Command::ArchivesSetUp) {
            return self.open_as_file(archive, window, cx);
        }
        if let Some(mount) = core.ask(|answer| work::Command::MountOf(archive.clone(), answer)) {
            let inside = mount.at.join(&rest);
            return self.go_to(inside, window, cx);
        }
        let name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let opening = format!("Opening {name}…");
        // The first to wait reports the error, and why it failed.
        let (mounting, first) = wait_for_mount(&archive, cx);
        if first {
            // Once the workspace is free: a layout's pane comes here while
            // the workspace is being built.
            let workspace = self.workspace.clone();
            let opening = opening.clone();
            cx.defer(move |cx| {
                let _ = workspace.update(cx, |workspace, cx| workspace.show_waiting(opening, cx));
            });
        }
        let from = self.cwd(cx);
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mounted = mounting.await;
            // Done with whatever comes of the pane, which may have closed.
            let last = cx
                .update(|_, cx| cx.default_global::<Mountings>().done_waiting(&archive))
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
    pub fn leave_archive(&mut self, cx: &mut Context<Self>) -> bool {
        let cwd = self.cwd(cx);
        let Some(mount) = Core::get(cx).ask(|answer| work::Command::MountAt(cwd, answer)) else {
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
    pub fn open_as_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_file(path, me, window, cx);
        });
    }

    /// `path` as the UI shows it: through the archive a mount is of.
    pub fn shown(path: &Path, cx: &App) -> PathBuf {
        Core::get(cx).ask(|answer| work::Command::Shown(path.to_path_buf(), answer))
    }
}

impl Workspace {
    /// Mount those of `archives` that are not, one after the other, as one can
    /// be inside the one before it, saying so meanwhile. Nothing keeps them
    /// mounted but what the caller holds (see [`Workspace::hold_archives`]).
    pub fn open_archives(
        &mut self,
        archives: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        cx.spawn(async move |this, cx| {
            for archive in archives {
                let name = archive.file_name().unwrap_or_default().to_string_lossy();
                let opening = format!("Opening {name}…");
                let started = this.update(cx, |workspace, cx| {
                    let core = Core::get(cx);
                    let mount = core.ask(|answer| work::Command::MountOf(archive.clone(), answer));
                    if mount.is_some() {
                        return None;
                    }
                    let (mounting, first) = wait_for_mount(&archive, cx);
                    if first {
                        workspace.show_waiting(opening.clone(), cx);
                    }
                    Some(mounting)
                });
                let Ok(Some(mounting)) = started else {
                    continue;
                };
                let mounted = mounting.await;
                cx.update(|cx| cx.default_global::<Mountings>().done_waiting(&archive));
                let _ = this.update(cx, |workspace, cx| workspace.end_waiting(&opening, cx));
                if let Err(err) = mounted {
                    return Err(format!("{name}: {err}"));
                }
            }
            Ok(())
        })
    }
}

/// The mount of `archive` to come, to wait on: the one being made, or one
/// started now, and whether it was. [`Mountings::done_waiting`] is to be
/// called once it has come.
fn wait_for_mount(archive: &Path, cx: &mut App) -> (Mounting, bool) {
    if let Some(mounting) = cx.default_global::<Mountings>().join(archive) {
        return (mounting, false);
    }
    let mounting = start_mount(archive, cx);
    cx.default_global::<Mountings>()
        .start(archive.to_path_buf(), mounting.clone());
    (mounting, true)
}

/// Start mounting `archive`, off the UI thread, for any number of panes to
/// wait on. A mount that cannot be made says why; one with archives not set
/// up (no runtime directory) is not called for. One still being closed is
/// waited for first: its file is being written, and its mount goes where the
/// new one does.
fn start_mount(archive: &Path, cx: &mut App) -> Mounting {
    use futures::FutureExt as _;
    let core = Core::get(cx);
    let archive = archive.to_path_buf();
    // What it holds, to tell on leaving whether it was changed.
    let remember = crate::settings::get(cx).confirm.archive;
    let closing = cx.default_global::<Closings>().0.get(&archive).cloned();
    cx.background_executor()
        .spawn(async move {
            if let Some(closing) = closing {
                let _ = closing.await;
                // It would not go, and is still mounted.
                let kept = core.ask(|answer| work::Command::MountOf(archive.clone(), answer));
                if let Some(mount) = kept {
                    return Ok(mount);
                }
            }
            core.ask(|answer| work::Command::Mount {
                archive,
                remember,
                answer,
            })
        })
        .shared()
}

/// An archive being mounted, off the UI thread: the mount, or why not.
type Mounting = Shared<Task<Result<Mount, MountError>>>;

/// A mount being taken down, off the UI thread: which, and what came of it
/// (see [`work::Command::Unmount`]).
pub type Closing = Shared<Task<(Mount, Result<(bool, Option<String>), String>)>>;

/// The archives being closed, to wait for before mounting one again.
#[derive(Default)]
pub struct Closings(HashMap<PathBuf, Closing>);

impl Global for Closings {}

impl Closings {
    pub fn start(&mut self, archive: PathBuf, closing: Closing) {
        self.0.insert(archive, closing);
    }

    pub fn done(&mut self, archive: &Path) {
        self.0.remove(archive);
    }

    /// The archives being closed.
    pub fn archives(cx: &App) -> Vec<PathBuf> {
        cx.try_global::<Self>()
            .map(|closings| closings.0.keys().cloned().collect())
            .unwrap_or_default()
    }
}

/// The archives being mounted, each with its mount to come and how many
/// panes wait on it: one mount, however many go in while it is made.
#[derive(Default)]
pub struct Mountings(HashMap<PathBuf, (Mounting, usize)>);

impl Global for Mountings {}

impl Mountings {
    /// Wait on `archive`'s mount too, if it is being made.
    fn join(&mut self, archive: &Path) -> Option<Mounting> {
        let (mounting, waiting) = self.0.get_mut(archive)?;
        *waiting += 1;
        Some(mounting.clone())
    }

    /// `archive` is being mounted by `mounting`, waited on by one.
    fn start(&mut self, archive: PathBuf, mounting: Mounting) {
        self.0.insert(archive, (mounting, 1));
    }

    /// One waiting on `archive`'s mount is done with it. Whether it was the
    /// last to wait, after whom the mount is left to the panes in it.
    fn done_waiting(&mut self, archive: &Path) -> bool {
        let Some((_, waiting)) = self.0.get_mut(archive) else {
            return true;
        };
        *waiting -= 1;
        let last = *waiting == 0;
        if last {
            self.0.remove(archive);
        }
        last
    }

    /// The archives being mounted.
    pub fn archives(cx: &App) -> Vec<PathBuf> {
        cx.try_global::<Self>()
            .map(|mountings| mountings.0.keys().cloned().collect())
            .unwrap_or_default()
    }
}
