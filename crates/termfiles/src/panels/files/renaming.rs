//! Renaming an entry in its row: Files: Rename (`files::Rename`, F2) puts a
//! field in place of the name under the cursor, its name in it with all
//! but the extension selected. Enter sets the name typed, and so does focus
//! leaving the field (a click elsewhere); Escape (`files::CancelRename`)
//! leaves it as it was. Setting it renames as Rename always has, asking
//! first if `[confirm] rename` says to and settling a taken name as
//! `[name-taken]` says (see `panels::file_ops`).

use gpui::AnyElement;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::actions::files::{CancelRename, ConfirmRename};
use crate::panels::file_ops::NameFor;

use super::*;

/// A name being typed in a row.
pub(super) struct Renaming {
    /// The entry it renames.
    path: PathBuf,
    input: Entity<InputState>,
    _events: Subscription,
}

impl FilesPanel {
    pub(super) fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .pane
            .read(cx)
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // All of it for a folder, or a name with no extension (`.bashrc`
        // is all name); else the name before the last dot.
        let stem = match name.rfind('.') {
            Some(dot) if dot > 0 && !path.is_dir() => dot,
            _ => name.len(),
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(name.clone(), window, cx);
            input.set_selected_range(0..stem, cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |panel, _input, event: &InputEvent, window, cx| {
                if let InputEvent::Blur = event {
                    panel.finish_rename(true, window, cx);
                }
            },
        );
        self.renaming = Some(Renaming {
            path,
            input,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn confirm_rename(
        &mut self,
        _: &ConfirmRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_rename(true, window, cx);
    }

    pub(super) fn cancel_rename(
        &mut self,
        _: &CancelRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_rename(false, window, cx);
    }

    /// End the name being typed, `set` saying whether with the name typed,
    /// and give the listing focus if the field had it.
    fn finish_rename(&mut self, set: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Renaming { path, input, .. }) = self.renaming.take() else {
            return;
        };
        if input.read(cx).focus_handle(cx).contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
        let name = input.read(cx).value().to_string();
        let unchanged = path.file_name().is_some_and(|old| old == name.as_str());
        if !set || name.is_empty() || unchanged {
            return;
        }
        // The workspace renames, and reads this panel as it does: put off
        // until this update is done.
        let (panel, workspace) = (cx.entity_id(), self.workspace.clone());
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.named(NameFor::Rename { panel, path }, name, window, cx);
            });
        });
    }

    /// Whether the name field has focus, which takes vim's keys away from
    /// the listing as the search field's does.
    pub(super) fn rename_focused(&self, window: &Window, cx: &App) -> bool {
        self.renaming.as_ref().is_some_and(|renaming| {
            renaming
                .input
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
    }

    /// Whose name is being typed, and what draws the field it is typed in.
    pub(super) fn name_field(
        &self,
        theme: &Theme,
    ) -> Option<(PathBuf, impl Fn() -> AnyElement + 'static)> {
        let renaming = self.renaming.as_ref()?;
        let (input, ring, text) = (
            renaming.input.clone(),
            theme.files_directory,
            theme.files_text,
        );
        let field = move || {
            div()
                .key_context(context::FILES_RENAME)
                .debug_selector(|| "rename-field".to_string())
                .h(gpui::px(20.0))
                .flex()
                .items_center()
                .px_1()
                .rounded(gpui::px(4.0))
                .border_1()
                .border_color(gpui::rgb(ring))
                .text_color(gpui::rgb(text))
                .child(Input::new(&input).appearance(false).xsmall())
                .into_any_element()
        };
        Some((renaming.path.clone(), field))
    }
}

#[cfg(test)]
impl FilesPanel {
    /// Whether a name is being typed in a row.
    pub(in crate::panels) fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }
}
