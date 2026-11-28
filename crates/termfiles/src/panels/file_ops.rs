//! Working on the files a file pane shows: copying or cutting them to paste
//! in another pane, dropping them on one, moving them to the trash or
//! deleting them for good, renaming one, and making a file or a directory.
//!
//! The files are the selection, or the row under the cursor when nothing
//! is selected (`FilesPane::targets`); a drop carries its own, from a
//! pane's rows or from outside the window (`termfiles_files::DraggedFiles`).
//! A drop on a terminal types their paths instead
//! (`TerminalPanel::type_paths`). The work is the file pane crate's
//! (`termfiles_files::{transfer, trash, delete_for_good, rename, create}`),
//! done off the UI thread; what can fail says why in a notice, and the
//! panes on a directory changed are read again.
//!
//! Each change can ask first, as `[confirm]` says
//! ([`crate::settings::ConfirmSettings`]): a copy or a move (a paste or a
//! drop), a rename once its name is typed, the trash, deleting for good.
//! Making a file asks its name, and nothing more.
//!
//! A name taken where a change would land is dealt with as `[name-taken]`
//! says ([`super::name_taken`]), after `[confirm]`'s question.
//!
//! The clipboard is the window's, so a pane pastes what another copied.
//! Copying also puts the paths, a line each, on the system clipboard as
//! text, for a terminal or another application; and paths another
//! application put there (as text, or as `file://` URIs) paste as a copy.

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, EntityId, Window};

use termfiles_files::{
    FileDrop, Transfer, create, delete_for_good, destinations, rename, transfer_each, trash,
};

use crate::archives::Mount;
use crate::palette::Palette;
use crate::settings::Settings;

use super::file_log::{FileLog, Logged, on_paths, shown, transferred};
use super::files::FilesPanel;
use super::name_taken::{Outcome, Settled, Wanted, make_room};
use super::panel::{Panel, home_relative};
use super::prompts::Pick;
use super::workspace::Workspace;

/// Files copied or cut, to paste.
pub(super) struct FileClipboard {
    paths: Vec<PathBuf>,
    /// Cut: pasting moves them, once.
    cut: bool,
    /// What was put on the system clipboard with them: while it is still
    /// there, a paste is of these.
    text: String,
}

/// What the palette is asking a name for.
pub(super) enum NameFor {
    /// A new name for the file at `path`, in pane `pane`.
    Rename { panel: EntityId, path: PathBuf },
    /// A file or directory to make in `dir`, shown in pane `pane`.
    Create { panel: EntityId, dir: PathBuf },
}

/// What the palette is asking to go ahead with, as `[confirm]` says to
/// (see [`crate::settings::ConfirmSettings`]).
pub(super) enum ConfirmFor {
    Transfer {
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
    },
    Rename {
        panel: EntityId,
        path: PathBuf,
        name: String,
    },
    Trash {
        paths: Vec<PathBuf>,
    },
    DeleteForGood {
        paths: Vec<PathBuf>,
    },
    /// What to do with an archive changed inside, that no pane is in any
    /// more. See [`super::leaving_archives`].
    WriteBack {
        mount: Mount,
    },
}

impl Workspace {
    /// Copy `paths`, or cut them, to paste in a pane.
    pub(super) fn copy_files(&mut self, paths: Vec<PathBuf>, cut: bool, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        let said = format!(
            "{} {} to paste",
            if cut { "Cut" } else { "Copied" },
            count(paths.len())
        );
        self.clipboard = Some(FileClipboard { paths, cut, text });
        let _ = self.show_notice(Ok(said), cx);
    }

    /// Paste into `into`: what was copied or cut here, or the paths on the
    /// system clipboard, copied.
    pub(super) fn paste_files(
        &mut self,
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let system = cx.read_from_clipboard().and_then(|item| item.text());
        let ours = self
            .clipboard
            .as_ref()
            .filter(|clip| system.as_deref().is_none_or(|text| text == clip.text));
        let (paths, how) = match ours {
            Some(clip) => (
                clip.paths.clone(),
                if clip.cut {
                    Transfer::Move
                } else {
                    Transfer::Copy
                },
            ),
            None => (
                system.as_deref().map(pasted_paths).unwrap_or_default(),
                Transfer::Copy,
            ),
        };
        if paths.is_empty() {
            let _ = self.show_notice(Err("nothing to paste".into()), cx);
            return;
        }
        self.transfer_files(paths, into, how, window, cx);
    }

    /// Move or copy what `drop` carries into its directory: copied with
    /// Ctrl held at the drop, moved otherwise.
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
        self.transfer_files(drop.paths, drop.into, how, window, cx);
    }

    /// Move or copy `paths` into `into`, as a paste or a drop does, asking
    /// first if `[confirm]` says to.
    fn transfer_files(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let confirm = &Settings::get(cx).confirm;
        let ask = match how {
            Transfer::Copy => confirm.copy,
            Transfer::Move => confirm.moves,
        };
        // A drop back where the files are does nothing, and is not asked
        // about.
        let nothing = paths
            .iter()
            .all(|path| *path == into || (how == Transfer::Move && path.parent() == Some(&into)));
        if !ask || nothing {
            return self.run_transfer(paths, into, how, window, cx);
        }
        let (prompt, verb) = match how {
            Transfer::Copy => ("Copy here?", "Copy"),
            Transfer::Move => ("Move here?", "Move"),
        };
        let row = format!(
            "{verb} {} into {}",
            naming(&paths),
            home_relative(&FilesPanel::shown(&into, cx))
        );
        let what = ConfirmFor::Transfer { paths, into, how };
        self.ask_confirm(prompt, row, what, window, cx);
    }

    /// Move or copy `paths` into `into`, the names taken there dealt with
    /// as `[name-taken]` says. The directories it changes are `into`, and
    /// for a move those the files came from.
    fn run_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pairs = match destinations(&paths, &into, how) {
            Ok(pairs) if pairs.is_empty() => return,
            Ok(pairs) => pairs,
            Err(err) => {
                let _ = self.show_notice(Err(err), cx);
                return;
            }
        };
        let wanted = pairs
            .iter()
            .map(|(from, to)| Wanted {
                sources: vec![from.clone()],
                ..Wanted::new(to.clone(), from.is_dir())
            })
            .collect();
        let verb = match how {
            Transfer::Move => "moved",
            Transfer::Copy => "copied",
        };
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = outcome else { return };
            let work: Vec<(PathBuf, Settled)> = pairs
                .into_iter()
                .zip(settled)
                .filter_map(|((from, _), settled)| Some((from, settled?)))
                .collect();
            if work.is_empty() {
                return;
            }
            let mut changed = vec![into];
            if how == Transfer::Move {
                changed.extend(parents(&paths));
                // A cut pastes once: what it moved is no longer where it was.
                if workspace
                    .clipboard
                    .as_ref()
                    .is_some_and(|clip| clip.cut && clip.paths == paths)
                {
                    workspace.clipboard = None;
                }
            }
            let verb = match how {
                Transfer::Move => "Moved",
                Transfer::Copy => "Copied",
            };
            let logged = transferred(verb, &work, cx);
            workspace.run_file_op(logged, changed, None, cx, move || {
                make_room(work.iter().map(|(_, settled)| settled))?;
                let pairs: Vec<(PathBuf, PathBuf)> = work
                    .into_iter()
                    .map(|(from, settled)| (from, settled.to))
                    .collect();
                transfer_each(&pairs, how).map(|()| None)
            });
        };
        self.settle_names(wanted, verb, window, cx, Box::new(then));
    }

    /// Move `paths` to the trash, asking first if `[confirm]` says to.
    pub(super) fn trash_files(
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
        let row = format!("Move {} to the trash", naming(&paths));
        self.ask_confirm("Trash?", row, ConfirmFor::Trash { paths }, window, cx);
    }

    fn run_trash(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let changed = parents(&paths);
        let logged = on_paths(
            &paths,
            |one| format!("Moved {one} to the trash"),
            |many| format!("Moved {many} to the trash"),
            cx,
        );
        self.run_file_op(logged, changed, None, cx, move || {
            trash(&paths).map(|()| None)
        });
    }

    /// Delete `paths` for good, asking first unless `[confirm]` says not to.
    pub(super) fn ask_delete_for_good(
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
            naming(&paths)
        );
        let what = ConfirmFor::DeleteForGood { paths };
        self.ask_confirm("Delete for good?", row, what, window, cx);
    }

    fn run_delete_for_good(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let changed = parents(&paths);
        let logged = on_paths(
            &paths,
            |one| format!("Deleted {one} for good"),
            |many| format!("Deleted {many} for good"),
            cx,
        );
        self.run_file_op(logged, changed, None, cx, move || {
            delete_for_good(&paths).map(|()| None)
        });
    }

    /// Ask whether to go ahead with `what`, `go_ahead` being the row that
    /// does, over one that cancels.
    fn ask_confirm(
        &mut self,
        prompt: &'static str,
        go_ahead: String,
        what: ConfirmFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = vec![go_ahead, "Cancel".to_string()];
        self.palette = Some(Palette::pick(prompt, rows, window, cx));
        self.pick = Some(Pick::Confirm(what));
        cx.notify();
    }

    /// Ask a new name for the file at `path`, shown in `pane`.
    pub(super) fn ask_rename(
        &mut self,
        panel: EntityId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.ask_name(
            "New name",
            "Rename to",
            &name,
            NameFor::Rename { panel, path },
            window,
            cx,
        );
    }

    /// Ask the name of a file to make in `dir` (a directory, ending in `/`),
    /// shown in `pane`.
    pub(super) fn ask_create(
        &mut self,
        panel: EntityId,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_name(
            "Name to make (end it with / for a folder)",
            "Make",
            "",
            NameFor::Create { panel, dir },
            window,
            cx,
        );
    }

    fn ask_name(
        &mut self,
        prompt: &'static str,
        label: &'static str,
        initial: &str,
        what: NameFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut gpui::App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.palette = Some(Palette::ask_text(
            prompt, label, initial, redraw, window, cx,
        ));
        self.pick = Some(Pick::Name(what));
        cx.notify();
    }

    /// The name typed for `what`. A rename asks first if `[confirm]` says
    /// to; making a file does not, its name being asked already.
    pub(super) fn named(
        &mut self,
        what: NameFor,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match what {
            NameFor::Rename { panel, path } => {
                let old = naming(std::slice::from_ref(&path));
                if Settings::get(cx).confirm.rename && old != name {
                    let row = format!("Rename {old} to {name}");
                    let what = ConfirmFor::Rename { panel, path, name };
                    return self.ask_confirm("Rename?", row, what, window, cx);
                }
                self.run_rename(panel, path, name, window, cx);
            }
            NameFor::Create { panel, dir } => self.run_create(panel, dir, name, window, cx),
        }
    }

    /// Rename `path` to `name`, or the name `[name-taken]` gives for a
    /// taken one.
    fn run_rename(
        &mut self,
        panel: EntityId,
        path: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = parents(std::slice::from_ref(&path));
        let to = path.parent().map(|parent| parent.join(&name));
        let a_name = !(name.is_empty() || name == "." || name == ".." || name.contains('/'));
        if to.as_ref() == Some(&path) {
            // The name it has: nothing to do.
            return;
        }
        let Some(to) = to.filter(|_| a_name) else {
            // Nothing to settle: the rename says what is wrong.
            let logged = Logged::new(format!("Renamed {} to {name}", shown(&path, cx)));
            return self.run_file_op(logged, changed, Some(panel), cx, move || {
                rename(&path, &name).map(Some)
            });
        };
        let wanted = Wanted {
            sources: vec![path.clone()],
            ..Wanted::new(to, path.is_dir())
        };
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(Some(settled)) = outcome.and_then(|settled| settled.into_iter().next()) else {
                return;
            };
            let mut what = format!(
                "Renamed {} to {}",
                shown(&path, cx),
                settled.to.file_name().unwrap_or_default().to_string_lossy()
            );
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            workspace.run_file_op(Logged::new(what), changed, Some(panel), cx, move || {
                make_room([&settled])?;
                let name = settled.to.file_name().unwrap_or_default().to_string_lossy();
                rename(&path, &name).map(Some)
            });
        };
        self.settle_names(vec![wanted], "renamed", window, cx, Box::new(then));
    }

    /// Make `name` in `dir` (see [`create`]), or what `[name-taken]` gives
    /// for a taken one: the last name in it, numbered.
    fn run_create(
        &mut self,
        panel: EntityId,
        dir: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = vec![dir.clone()];
        let as_dir = name.ends_with('/');
        let path = name.trim_end_matches('/');
        let makeable =
            !path.is_empty() && !path.starts_with('/') && !path.split('/').any(|part| part == "..");
        if !makeable {
            // `create` says what is wrong.
            let logged = Logged::new(format!("Made {name} in {}", shown(&dir, cx)));
            return self.run_file_op(logged, changed, Some(panel), cx, move || {
                create(&dir, &name).map(Some)
            });
        }
        let wanted = Wanted::new(dir.join(path), as_dir);
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(Some(settled)) = outcome.and_then(|settled| settled.into_iter().next()) else {
                return;
            };
            let Ok(path) = settled.to.strip_prefix(&dir).map(Path::to_path_buf) else {
                return;
            };
            let mut name = path.to_string_lossy().into_owned();
            if as_dir {
                name.push('/');
            }
            let mut what = format!(
                "Made {}{}",
                shown(&settled.to, cx),
                if as_dir { "/" } else { "" }
            );
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            workspace.run_file_op(Logged::new(what), changed, Some(panel), cx, move || {
                make_room([&settled])?;
                create(&dir, &name).map(Some)
            });
        };
        self.settle_names(vec![wanted], "made", window, cx, Box::new(then));
    }

    /// A row of a confirmation chosen: the first goes ahead; for an
    /// archive, the rows are its own.
    pub(super) fn confirmed(
        &mut self,
        what: ConfirmFor,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let ConfirmFor::WriteBack { mount } = what {
            return self.write_back_chosen(mount, row, cx);
        }
        if row != 0 {
            return;
        }
        match what {
            ConfirmFor::Transfer { paths, into, how } => {
                self.run_transfer(paths, into, how, window, cx)
            }
            ConfirmFor::Rename { panel, path, name } => {
                self.run_rename(panel, path, name, window, cx)
            }
            ConfirmFor::Trash { paths } => self.run_trash(paths, cx),
            ConfirmFor::DeleteForGood { paths } => self.run_delete_for_good(paths, cx),
            ConfirmFor::WriteBack { .. } => {}
        }
    }

    /// Reread the file panes showing any of `dirs`. A watched pane would
    /// see the change itself; this is for one whose directory could not be
    /// watched, and costs a watched one only a second read.
    fn reload_listings(&self, dirs: &[PathBuf], cx: &mut App) {
        for panel in self.all_panels(cx) {
            if let Panel::Files(files) = panel
                && dirs.contains(&files.read(cx).cwd(cx))
            {
                files.update(cx, |files, cx| files.reload(cx));
            }
        }
    }

    /// Do `op` off the UI thread (a copy can be large, and a move across
    /// filesystems is one), then say why if it failed, read the panes
    /// on `changed` again, and put the cursor of pane `cursor_in` on what
    /// it made or renamed, if it says. It goes in the file log
    /// ([`super::file_log`]) as `logged`, done or failed.
    pub(super) fn run_file_op(
        &mut self,
        logged: Logged,
        changed: Vec<PathBuf>,
        cursor_in: Option<EntityId>,
        cx: &mut Context<Self>,
        op: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
    ) {
        self.run_file_op_saying(None, logged, changed, cursor_in, cx, op);
    }

    /// [`Self::run_file_op`], showing `waiting` until it is done: for one
    /// that can take long enough to wonder about, as compressing can.
    pub(super) fn run_file_op_saying(
        &mut self,
        waiting: Option<String>,
        logged: Logged,
        changed: Vec<PathBuf>,
        cursor_in: Option<EntityId>,
        cx: &mut Context<Self>,
        op: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
    ) {
        if let Some(waiting) = &waiting {
            self.show_waiting(waiting.clone(), cx);
        }
        let done = cx.background_executor().spawn(async move { op() });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |workspace, cx| {
                if let Some(waiting) = &waiting {
                    workspace.end_waiting(waiting, cx);
                }
                FileLog::record(cx, logged, done.as_ref().err().cloned());
                match &done {
                    Err(err) => {
                        let _ = workspace.show_notice(Err(err.clone()), cx);
                    }
                    Ok(Some(made)) => {
                        let panel = cursor_in.and_then(|id| workspace.panel(id, cx));
                        if let (Some(Panel::Files(files)), Some(name)) = (panel, made.file_name()) {
                            let name = name.to_string_lossy().into_owned();
                            files.update(cx, |files, cx| {
                                files.pane.update(cx, |pane, _| pane.put_cursor_on(&name));
                                cx.notify();
                            });
                        }
                    }
                    Ok(None) => {}
                }
                // Also after an error: one halfway has done part of it.
                workspace.reload_listings(&changed, cx);
            });
        })
        .detach();
    }
}

/// The directories `paths` are in.
fn parents(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect()
}

/// What a question calls `paths`: the one's name, or how many.
fn naming(paths: &[PathBuf]) -> String {
    match paths {
        [one] => one.file_name().map_or_else(
            || one.display().to_string(),
            |name| name.to_string_lossy().into(),
        ),
        many => count(many.len()),
    }
}

/// "1 item", "3 items".
fn count(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// The paths in text another application put on the clipboard: a line
/// each, as a path or a `file://` URI; the ones that are there.
fn pasted_paths(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter_map(|line| match line.strip_prefix("file://") {
            // `file:///path` or `file://localhost/path`.
            Some(rest) => {
                let path = rest.strip_prefix("localhost").unwrap_or(rest);
                path.starts_with('/').then(|| percent_decode(path))
            }
            None => line.starts_with('/').then(|| PathBuf::from(line)),
        })
        .filter(|path| path.symlink_metadata().is_ok())
        .collect()
}

/// A URI's path with its `%XX` escapes undone, as bytes.
fn percent_decode(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt as _;
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_gives_the_paths_that_are_there() {
        let dir = crate::scratch::TempDir::new("paste");
        std::fs::create_dir_all(dir.join("日記 帳")).unwrap();
        let text = format!(
            "{}\nfile://{}/%E6%97%A5%E8%A8%98%20%E5%B8%B3\n  not a path\n/termfiles/no/such/path\n",
            dir.display(),
            dir.display()
        );
        assert_eq!(
            pasted_paths(&text),
            [dir.to_path_buf(), dir.join("日記 帳")]
        );
    }
}
