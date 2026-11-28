//! Copying or cutting files to paste, and reading what another application
//! put on the system clipboard.

use super::*;

/// Files copied or cut, to paste.
pub(in crate::panels) struct FileClipboard {
    pub(super) paths: Vec<PathBuf>,
    /// Cut: pasting moves them, once.
    pub(super) cut: bool,
    /// What was put on the system clipboard with them: while it is still
    /// there, a paste is of these.
    text: String,
}

impl Workspace {
    /// Copy `paths`, or cut them, to paste in a pane.
    pub(in crate::panels) fn copy_files(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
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
        self.clipboard = Some(FileClipboard { paths, cut, text });
        let _ = self.show_notice(Ok(said), cx);
    }

    /// Paste into `into`: what was copied or cut here, or the paths on the
    /// system clipboard, copied.
    pub(in crate::panels) fn paste_files(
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
