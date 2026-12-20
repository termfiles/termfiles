//! Letting an archive go once no pane is in it any more (see
//! `termfiles_core::archives`): unmounting it, which writes back what was changed
//! in it.
//!
//! With `[confirm] archive`, one whose contents changed while it was
//! mounted is asked about first: written back, its changes discarded, or
//! kept open to decide later, which asks again the next time it is left.
//! Whether anything changed is told by the contents' fingerprint, taken by the
//! core when it was mounted and again now, off the UI thread.
//!
//! Files being copied or moved keep their archive open too, whether or not a
//! pane is in it: see [`Workspace::hold_archives`].

use std::path::PathBuf;

use futures::FutureExt as _;
use gpui::{AppContext as _, AsyncApp, Context, Entity, WeakEntity, Window};
use termfiles_protocol::archives::Mount;
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::{FileLog, Logged};
use super::files::archive::{Closings, Mountings};
use super::workspace::Workspace;

/// The rows of the question about a changed archive, in order; the last
/// keeps it open.
const WRITE_BACK: usize = 0;
const DISCARD: usize = 1;

/// The mounts no pane is in that are not to be unmounted yet, each by the
/// directory it is mounted at.
#[derive(Default)]
pub struct HeldArchives {
    /// Being looked at for changes, or asked about.
    deciding: Vec<PathBuf>,
    /// Kept open by the answer to the question: until a pane goes back in,
    /// and leaves again.
    kept: Vec<PathBuf>,
    /// What is being worked on, and keeps the archives it is in open.
    holds: Vec<WeakEntity<Hold>>,
}

/// Paths being worked on: the archives they are in stay open until this is
/// dropped.
pub struct Hold(Vec<PathBuf>);

impl Workspace {
    /// Keep the archives `paths` are in open, with no pane in them, until
    /// what this gives is dropped: by whatever was to be done with them,
    /// done, refused or cancelled.
    pub fn hold_archives(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Hold> {
        let hold = cx.new(|_| Hold(paths));
        cx.observe_release_in(&hold, window, |workspace, _, window, cx| {
            workspace.release_archives(window, cx);
        })
        .detach();
        self.held_archives.holds.push(hold.downgrade());
        hold
    }

    /// Unmount the archives no pane is in any more, asking first about a
    /// changed one if `[confirm] archive` says to. One that will not go
    /// (something else is still in it) is kept, and tried again the next
    /// time a pane moves or closes.
    pub fn release_archives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unused = self.unused_archives(cx);
        // A kept one gone back into is asked about again once it is left.
        self.held_archives
            .kept
            .retain(|at| unused.iter().any(|mount| mount.at == *at));
        let held = &self.held_archives;
        let free: Vec<Mount> = unused
            .into_iter()
            .filter(|mount| !held.deciding.contains(&mount.at) && !held.kept.contains(&mount.at))
            .collect();
        for mount in free {
            match mount.contents {
                Some(before) => self.check_archive(mount, before, window, cx),
                None => self.close_mount(mount, false, window, cx),
            }
        }
    }

    /// The mounts no pane is in, and nothing held.
    fn unused_archives(&mut self, cx: &mut Context<Self>) -> Vec<Mount> {
        let mut dirs: Vec<PathBuf> = self
            .all_panels(cx)
            .iter()
            .filter_map(|panel| panel.dir(cx))
            .collect();
        self.held_archives.holds.retain(|hold| {
            let Some(hold) = hold.upgrade() else {
                return false;
            };
            dirs.extend_from_slice(&hold.read(cx).0);
            true
        });
        // One being closed is still written into the archive it is in.
        let mut mounting = Mountings::archives(cx);
        mounting.extend(Closings::archives(cx));
        Core::get(cx).ask(|answer| Command::UnusedMounts {
            dirs,
            mounting,
            answer,
        })
    }

    /// Whether `mount` changed from `before`: asked about if it did, unmounted
    /// if it did not.
    fn check_archive(
        &mut self,
        mount: Mount,
        before: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.held_archives.deciding.push(mount.at.clone());
        let at = mount.at.clone();
        let core = Core::get(cx);
        let now = cx
            .background_executor()
            .spawn(async move { core.ask(|answer| Command::Fingerprint(at, answer)) });
        cx.spawn_in(window, async move |this, cx| {
            let now = now.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                if now == before {
                    workspace.stop_deciding(&mount);
                    // A pane may have entered it again while it was looked at.
                    if workspace.is_unused(&mount, cx) {
                        workspace.close_mount(mount, false, window, cx);
                    }
                } else {
                    workspace.ask_write_back(mount, window, cx);
                }
            });
        })
        .detach();
    }

    /// Ask what to do with `mount`, changed inside. With something else being
    /// asked, it waits for that to be answered.
    fn ask_write_back(&mut self, mount: Mount, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_asking() {
            self.stop_deciding(&mount);
            return;
        }
        let name = mount
            .archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let rows = vec![
            format!("Write the changes back into {name}"),
            format!("Discard the changes: {name} stays as it was"),
            "Keep it open, to decide later".to_string(),
        ];
        let prompt = "An archive was changed: write it back?";
        self.ask_pick(prompt, rows, window, cx, |this, row, window, cx| {
            this.write_back_chosen(mount, row, window, cx)
        });
    }

    /// The row chosen for a changed archive. Anything but writing back or
    /// discarding, leaving it unanswered included, keeps it open.
    fn write_back_chosen(
        &mut self,
        mount: Mount,
        row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_deciding(&mount);
        // Gone back into while it was asked about: nothing to unmount.
        if !self.is_unused(&mount, cx) {
            return;
        }
        match row {
            Some(WRITE_BACK) => self.close_mount(mount, false, window, cx),
            Some(DISCARD) => self.close_mount(mount, true, window, cx),
            _ => self.held_archives.kept.push(mount.at),
        }
    }

    fn stop_deciding(&mut self, mount: &Mount) {
        self.held_archives.deciding.retain(|at| *at != mount.at);
    }

    fn is_unused(&mut self, mount: &Mount, cx: &mut Context<Self>) -> bool {
        self.unused_archives(cx)
            .iter()
            .any(|unused| unused.at == mount.at)
    }

    /// Unmount `mount`, off the UI thread, writing back what was changed in
    /// it or, with `discard`, putting the archive from before back. One
    /// that will not go is kept, and says why.
    fn close_mount(
        &mut self,
        mount: Mount,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let core = Core::get(cx);
        // Forgotten now, so that nothing goes into it while it is unmounted;
        // the core keeps it again if it will not go.
        core.tell(Command::ForgetMount(mount.at.clone()));
        let shown = super::file_log::shown(&mount.archive, cx);
        // Unmounted: whether it changed the archive file (a write back, or
        // the one from before put back), and what went wrong on the way.
        let archive = mount.archive.clone();
        let unmounting = cx
            .background_executor()
            .spawn(async move {
                let done = core.ask(|answer| Command::Unmount {
                    mount: mount.clone(),
                    discard,
                    answer,
                });
                (mount, done)
            })
            .shared();
        cx.default_global::<Closings>()
            .start(archive, unmounting.clone());
        cx.spawn_in(window, async move |this, cx| {
            let (mount, done) = unmounting.await;
            // Of the app, not the window, which may have closed.
            let app: &mut AsyncApp = cx;
            app.update(|cx| cx.default_global::<Closings>().done(&mount.archive));
            let name = mount.archive.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            let logged = match &done {
                // Closed, the archive file as it was: nothing to log.
                Ok((false, _)) => None,
                Ok((true, why)) if discard => {
                    Some((format!("Threw away the changes to {shown}"), why.clone()))
                }
                Ok((true, why)) => {
                    Some((format!("Wrote the changes back into {shown}"), why.clone()))
                }
                Err(err) => Some((
                    format!("Close {shown}"),
                    Some(format!("it is still open: {err}")),
                )),
            };
            if let Some((what, failed)) = logged {
                app.update(|cx| FileLog::record(cx, Logged::new(what), failed));
            }
            if done.is_ok() {
                // The archive it was in, if in one, had to wait for it.
                let _ = this.update_in(cx, |workspace, window, cx| {
                    workspace.release_archives(window, cx);
                });
            }
            let why = match done {
                Ok((_, None)) => return,
                // Unmounted, but not as asked.
                Ok((_, Some(why))) => format!("{name}: {why}"),
                Err(err) => format!("cannot close {name}: {err}"),
            };
            let _ = this.update(cx, |workspace, cx| {
                let _ = workspace.show_notice(Err(why), cx);
            });
        })
        .detach();
    }
}
