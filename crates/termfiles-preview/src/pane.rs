//! What a preview shows: the path it was last given, and what of it has
//! been read.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Task};

use crate::content::{self, Content};

pub struct PreviewPane {
    /// Whether a file holds an archive, which the application tells.
    is_archive: fn(&Path) -> bool,
    /// The path shown, and what of it has been read; `None` while it is
    /// being read.
    shown: Option<(PathBuf, Option<Content>)>,
    /// Reading the path shown; replaced, and so dropped, by the next.
    _reading: Option<Task<()>>,
}

impl PreviewPane {
    /// An empty preview, telling archives by `is_archive`.
    pub fn new(is_archive: fn(&Path) -> bool) -> Self {
        Self {
            is_archive,
            shown: None,
            _reading: None,
        }
    }

    /// The path shown, if any.
    pub fn shown(&self) -> Option<&Path> {
        self.shown.as_ref().map(|(path, _)| path.as_path())
    }

    /// What is shown of it, once read.
    pub fn content(&self) -> Option<&Content> {
        self.shown.as_ref()?.1.as_ref()
    }

    /// Show `path`, reading it off the UI thread. The path shown already is
    /// left as it is, so a pane sending the same path again reads nothing
    /// again. What is read last is what is shown, however the reads finish.
    pub fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.shown() == Some(path.as_path()) {
            return;
        }
        self.shown = Some((path.clone(), None));
        let is_archive = self.is_archive;
        let read = cx.background_spawn({
            let path = path.clone();
            async move { content::load(&path, is_archive) }
        });
        self._reading = Some(cx.spawn(async move |this, cx| {
            let content = read.await;
            let _ = this.update(cx, |preview, cx| {
                if let Some((shown, slot)) = &mut preview.shown
                    && *shown == path
                {
                    *slot = Some(content);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
}
