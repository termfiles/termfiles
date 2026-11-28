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
//! The clipboard is the window's, so a pane pastes what another copied.
//! Copying also puts the paths, a line each, on the system clipboard as
//! text, for a terminal or another application; and paths another
//! application put there (as text, or as `file://` URIs) paste as a copy.

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, EntityId, Window};

use termfiles_files::{FileDrop, Transfer, create, delete_for_good, rename, transfer, trash};

use crate::palette::Palette;

use super::panel::Panel;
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

/// What the palette is asking to go ahead with.
pub(super) enum ConfirmFor {
    DeleteForGood { paths: Vec<PathBuf> },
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
    pub(super) fn paste_files(&mut self, into: PathBuf, cx: &mut Context<Self>) {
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
        self.transfer_files(paths, into, how, cx);
        if how == Transfer::Move {
            // A cut pastes once: what it moved is no longer where it was.
            self.clipboard = None;
        }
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
        self.transfer_files(drop.paths, drop.into, how, cx);
    }

    /// Move or copy `paths` into `into`, as a paste or a drop does. The
    /// directories it changes are `into`, and for a move those the files
    /// came from.
    fn transfer_files(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
        cx: &mut Context<Self>,
    ) {
        let mut changed = vec![into.clone()];
        if how == Transfer::Move {
            changed.extend(parents(&paths));
        }
        self.run_file_op(changed, None, cx, move || {
            transfer(&paths, &into, how).map(|()| None)
        });
    }

    /// Move `paths` to the trash.
    pub(super) fn trash_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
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
        let changed = parents(&paths);
        self.run_file_op(changed, None, cx, move || trash(&paths).map(|()| None));
    }

    /// Ask before deleting `paths` for good.
    pub(super) fn ask_delete_for_good(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let what = match paths.as_slice() {
            [one] => one.file_name().map_or_else(
                || one.display().to_string(),
                |name| name.to_string_lossy().into(),
            ),
            many => count(many.len()),
        };
        let rows = vec![
            format!("Delete {what} for good: there is no getting it back"),
            "Cancel".to_string(),
        ];
        self.palette = Some(Palette::pick("Delete for good?", rows, window, cx));
        self.pick = Some(Pick::Confirm(ConfirmFor::DeleteForGood { paths }));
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

    /// The name typed for `what`.
    pub(super) fn named(&mut self, what: NameFor, name: String, cx: &mut Context<Self>) {
        match what {
            NameFor::Rename { panel, path } => {
                let changed = parents(std::slice::from_ref(&path));
                self.run_file_op(changed, Some(panel), cx, move || {
                    rename(&path, &name).map(Some)
                });
            }
            NameFor::Create { panel, dir } => {
                let changed = vec![dir.clone()];
                self.run_file_op(changed, Some(panel), cx, move || {
                    create(&dir, &name).map(Some)
                });
            }
        }
    }

    /// A row of a confirmation chosen: the first goes ahead.
    pub(super) fn confirmed(&mut self, what: ConfirmFor, row: usize, cx: &mut Context<Self>) {
        if row != 0 {
            return;
        }
        match what {
            ConfirmFor::DeleteForGood { paths } => {
                let changed = parents(&paths);
                self.run_file_op(changed, None, cx, move || {
                    delete_for_good(&paths).map(|()| None)
                });
            }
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
    /// it made or renamed, if it says.
    fn run_file_op(
        &mut self,
        changed: Vec<PathBuf>,
        cursor_in: Option<EntityId>,
        cx: &mut Context<Self>,
        op: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
    ) {
        let done = cx.background_executor().spawn(async move { op() });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |workspace, cx| {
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
