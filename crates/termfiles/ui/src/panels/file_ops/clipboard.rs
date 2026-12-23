//! Copying or cutting files to paste, and reading what another application
//! put on the system clipboard.

use super::super::hiding::update_shown;
use super::*;

/// Files copied or cut, to paste.
pub struct FileClipboard {
    pub paths: Vec<PathBuf>,
    /// Cut: pasting moves them, once.
    pub cut: bool,
    /// What was put on the system clipboard with them: while it is still
    /// there, a paste is of these.
    text: String,
    /// The archives the files are in, one inside another after it. An archive
    /// is mounted at the same place each time, so once these are open again
    /// the paths are right again.
    archives: Vec<PathBuf>,
}

impl Workspace {
    /// Copy `paths`, or cut them, to paste in a pane.
    pub fn copy_files(&mut self, paths: Vec<PathBuf>, cut: bool, cx: &mut Context<Self>) {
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
            super::super::file_log::items(paths.len())
        );
        let archives = archives_holding(&paths, cx);
        self.clipboard = Some(FileClipboard {
            paths,
            cut,
            text,
            archives,
        });
        let _ = self.show_notice(Ok(said), cx);
    }

    /// Paste into `into`: what was copied or cut here, or the paths on the
    /// system clipboard, copied. The archives they are in are opened again
    /// first, if they were closed since.
    pub fn paste_files(&mut self, into: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let system = cx.read_from_clipboard().and_then(|item| item.text());
        let ours = self
            .clipboard
            .as_ref()
            .filter(|clip| system.as_deref().is_none_or(|text| text == clip.text));
        let (paths, how, archives) = match ours {
            Some(clip) => (
                clip.paths.clone(),
                if clip.cut {
                    Transfer::Move
                } else {
                    Transfer::Copy
                },
                clip.archives.clone(),
            ),
            None => (
                system.as_deref().map(pasted_paths).unwrap_or_default(),
                Transfer::Copy,
                Vec::new(),
            ),
        };
        if paths.is_empty() {
            let _ = self.show_notice(Err("nothing to paste".into()), cx);
            return;
        }
        let is_open = |archive: &PathBuf| {
            Core::get(cx)
                .ask(|answer| Command::MountOf(archive.clone(), answer))
                .is_some()
        };
        if archives.iter().all(is_open) {
            return self.transfer_files(paths, into, how, window, cx);
        }
        let held = [paths.as_slice(), &archives, std::slice::from_ref(&into)].concat();
        let hold = self.hold_archives(held, cx);
        let opening = self.open_archives(archives, cx);
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = update_shown(&this, cx, |workspace, window, cx| {
                let gone = || paths.iter().find(|path| path.symlink_metadata().is_err());
                let refused = opened.err().or_else(|| {
                    let gone = home_relative(&FilesPanel::shown(gone()?, cx));
                    Some(format!("{gone} is no longer there"))
                });
                match refused {
                    Some(why) => {
                        let _ = workspace.show_notice(Err(format!("cannot paste: {why}")), cx);
                    }
                    None => workspace.transfer_files(paths, into, how, window, cx),
                }
                // In an update, whose end is when it is seen to be dropped.
                drop(hold);
            })
            .await;
        })
        .detach();
    }
}

/// The archives open that `paths` are in, each after the one it is in itself.
fn archives_holding(paths: &[PathBuf], cx: &App) -> Vec<PathBuf> {
    let core = Core::get(cx);
    let mut archives = Vec::new();
    for path in paths {
        let mut around = Vec::new();
        let mut path = path.clone();
        while let Some(mount) = core.ask(|answer| Command::MountHolding(path, answer)) {
            around.push(mount.archive.clone());
            path = mount.archive;
        }
        for archive in around.into_iter().rev() {
            if !archives.contains(&archive) {
                archives.push(archive);
            }
        }
    }
    archives
}

/// The paths in text another application put on the clipboard: a line
/// each, as a path or a `file://` URI; the ones that are there.
pub fn pasted_paths(text: &str) -> Vec<PathBuf> {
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
