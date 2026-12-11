//! Letting an archive go once no pane is in it any more (see
//! [`crate::archives`]): unmounting it, which writes back what was changed
//! in it.
//!
//! With `[confirm] archive`, one whose contents changed while it was
//! mounted is asked about first: written back, its changes discarded, or
//! kept open to decide later, which asks again the next time it is left.
//! Whether anything changed is told by [`archives::fingerprint`], taken when
//! it was mounted and again now, off the UI thread.

use std::path::PathBuf;

use gpui::{BorrowAppContext as _, Context, Window};

use crate::archives::{self, Archives, Mount};
use crate::palette::Palette;

use super::file_log::{FileLog, Logged};
use super::file_ops::ConfirmFor;
use super::prompts::Pick;
use super::workspace::Workspace;

/// The rows of the question about a changed archive, in order; the last
/// keeps it open.
const WRITE_BACK: usize = 0;
const DISCARD: usize = 1;

/// The mounts no pane is in that are not to be unmounted yet, each by the
/// directory it is mounted at.
#[derive(Default)]
pub(super) struct HeldArchives {
    /// Being looked at for changes, or asked about.
    deciding: Vec<PathBuf>,
    /// Kept open by the answer to the question: until a pane goes back in,
    /// and leaves again.
    kept: Vec<PathBuf>,
}

impl Workspace {
    /// Unmount the archives no pane is in any more, asking first about a
    /// changed one if `[confirm] archive` says to. One that will not go
    /// (something else is still in it) is kept, and tried again the next
    /// time a pane moves or closes.
    pub(super) fn release_archives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                None => self.close_mount(mount, false, cx),
            }
        }
    }

    /// The mounts no pane is in.
    fn unused_archives(&self, cx: &mut Context<Self>) -> Vec<Mount> {
        let dirs: Vec<PathBuf> = self
            .all_panels(cx)
            .iter()
            .filter_map(|panel| panel.dir(cx))
            .collect();
        Archives::get(cx).map_or_else(Vec::new, |archives| archives.unused(&dirs))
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
        let now = cx
            .background_executor()
            .spawn(async move { archives::fingerprint(&at) });
        cx.spawn_in(window, async move |this, cx| {
            let now = now.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                if now == before {
                    workspace.stop_deciding(&mount);
                    // A pane may have entered it again while it was looked at.
                    if workspace.is_unused(&mount, cx) {
                        workspace.close_mount(mount, false, cx);
                    }
                } else {
                    workspace.ask_write_back(mount, window, cx);
                }
            });
        })
        .detach();
    }

    /// Ask what to do with `mount`, changed inside. With the palette open for
    /// something else, it waits for that to close.
    fn ask_write_back(&mut self, mount: Mount, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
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
        self.open_palette(
            Palette::pick(prompt, rows, window, cx),
            Some(Pick::Confirm(ConfirmFor::WriteBack { mount })),
            cx,
        );
    }

    /// The row chosen for a changed archive. Anything but writing back or
    /// discarding, closing the palette included, keeps it open.
    pub(super) fn write_back_chosen(&mut self, mount: Mount, row: usize, cx: &mut Context<Self>) {
        self.stop_deciding(&mount);
        // Gone back into while it was asked about: nothing to unmount.
        if !self.is_unused(&mount, cx) {
            return;
        }
        match row {
            WRITE_BACK => self.close_mount(mount, false, cx),
            DISCARD => self.close_mount(mount, true, cx),
            _ => self.held_archives.kept.push(mount.at),
        }
    }

    fn stop_deciding(&mut self, mount: &Mount) {
        self.held_archives.deciding.retain(|at| *at != mount.at);
    }

    fn is_unused(&self, mount: &Mount, cx: &mut Context<Self>) -> bool {
        self.unused_archives(cx)
            .iter()
            .any(|unused| unused.at == mount.at)
    }

    /// Unmount `mount`, off the UI thread, writing back what was changed in
    /// it or, with `discard`, putting the archive from before back. One
    /// that will not go is kept, and says why.
    fn close_mount(&mut self, mount: Mount, discard: bool, cx: &mut Context<Self>) {
        let Some(archives) = Archives::get(cx) else {
            return;
        };
        let mounter = archives.mounter();
        cx.update_global::<Archives, _>(|archives, _| archives.remove(&mount.at));
        let shown = super::file_log::shown(&mount.archive, cx);
        // Unmounted: whether it changed the archive file (a write back, or
        // the one from before put back), and what went wrong on the way.
        let unmounting = cx.background_executor().spawn(async move {
            let done = if discard {
                archives::discard_changes(&*mounter, &mount).map(|why| (true, why))
            } else {
                archives::unmount(&*mounter, &mount, false).map(|written| (written, None))
            };
            (mount, done)
        });
        cx.spawn(async move |this, cx| {
            let (mount, done) = unmounting.await;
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
                cx.update(|cx| FileLog::record(cx, Logged::new(what), failed));
            }
            let why = match done {
                Ok((_, None)) => return,
                // Unmounted, but not as asked.
                Ok((_, Some(why))) => format!("{name}: {why}"),
                Err(err) => {
                    cx.update(|cx| {
                        cx.update_global::<Archives, _>(|archives, _| archives.add(mount));
                    });
                    format!("cannot close {name}: {err}")
                }
            };
            let _ = this.update(cx, |workspace, cx| {
                let _ = workspace.show_notice(Err(why), cx);
            });
        })
        .detach();
    }
}
