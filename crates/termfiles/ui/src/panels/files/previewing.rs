//! The preview in a file pane's last column, while it shows columns and its
//! view options ask for one: a preview pane's, of the file under the cursor.
//!
//! Unlike a preview pane fed the cursor, it shows the file wherever the cursor
//! came from: a listing putting it there, too.

use super::*;
use crate::panels::preview::preview_style;
use termfiles_preview_ui::{PreviewPane, PreviewView};

pub struct Previewing {
    pane: Entity<PreviewPane>,
    /// Drawing the panel again as what is previewed is read or played.
    _redraws: Subscription,
}

impl FilesPanel {
    /// The file to preview, if there is one: a folder has a column of its own.
    fn file_to_preview(&self, cx: &App) -> Option<PathBuf> {
        let state = self.pane.read(cx).state();
        let view = state.view_options();
        let entry = state.cursor_entry()?;
        let asked = view.preview && view.arrangement == Arrangement::Columns;
        (asked && !entry.kind.is_dir()).then(|| entry.path.clone())
    }

    /// Preview the file under the cursor, or nothing where there is none to: a
    /// sound played stops then.
    pub(super) fn sync_preview(&mut self, cx: &mut Context<Self>) {
        let file = self.file_to_preview(cx);
        if self.preview.is_none() && file.is_some() {
            let pane = (crate::pane_makers::PaneMakers::get(cx).preview)(cx);
            let redraws = cx.observe(&pane, |_, _, cx| cx.notify());
            self.preview = Some(Previewing {
                pane,
                _redraws: redraws,
            });
        }
        let Some(preview) = &self.preview else {
            return;
        };
        preview.pane.update(cx, |pane, cx| match file {
            Some(file) => pane.show(file, cx),
            None if pane.shown().is_some() => pane.clear(cx),
            None => {}
        });
    }

    /// The preview, drawn, while there is a file to.
    pub(super) fn preview_column(&self, theme: &Theme, cx: &App) -> Option<impl IntoElement> {
        let preview = self.preview.as_ref()?;
        preview.pane.read(cx).shown()?;
        let view = PreviewView::new(preview.pane.clone(), preview_style(theme));
        Some(div().size_full().text_sm().child(view))
    }

    /// The preview pane drawn in the last column, once there has been one.
    #[cfg(feature = "testing")]
    pub fn previewed(&self) -> Option<&Entity<PreviewPane>> {
        self.preview.as_ref().map(|preview| &preview.pane)
    }
}
