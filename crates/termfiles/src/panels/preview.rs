//! A preview pane as a panel: the `termfiles-preview` crate's pane, which
//! reads and draws what one file or folder holds, docked, given paths and
//! framed here.
//!
//! It shows nothing until it is given a path: a file dropped on it, from a
//! file pane or from outside the window, or the file under a file pane's
//! cursor, when the file pane names it in its `sends-to` (see
//! [`super::sends`]): then each move the user makes of that cursor (not
//! where a listing puts it), and that pane gaining focus, shows the
//! file it is on. A terminal that sends to it shows its directory.
//!
//! A layout places one with `preview = {}`, and Workspace: New Preview Pane
//! (`workspace::NewPreview`) opens one. It is in no directory of its own.

use std::path::Path;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, IntoElement, Render,
    WeakEntity, Window, div, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use termfiles_files::DraggedFiles;
use termfiles_preview::{PreviewPane, PreviewStyle, PreviewView, content};

use crate::layout;
use crate::settings::Settings;

use super::chrome::docked_title_suffix;
use super::panel::WindowPanel;
use super::workspace::Workspace;

pub struct PreviewPanel {
    pub(super) focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable.
    pub(super) workspace: WeakEntity<Workspace>,
    /// What it shows, read and drawn by the preview crate.
    pub(super) pane: Entity<PreviewPane>,
}

impl PreviewPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            // An archive is told as the file pane tells it, by its name or
            // what it starts with.
            pane: cx.new(|_| PreviewPane::new(crate::archives::holds_archive)),
        }
    }

    /// Show `path` (see [`PreviewPane::show`]).
    pub(super) fn show(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.pane.update(cx, |pane, cx| pane.show(path, cx));
        cx.notify();
    }
}

impl EventEmitter<PanelEvent> for PreviewPanel {}

impl Focusable for PreviewPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for PreviewPanel {
    fn panel_name(&self) -> &'static str {
        "preview"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for PreviewPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .pane
            .read(cx)
            .shown()
            .and_then(Path::file_name)
            .map(|name| format!("preview: {}", name.to_string_lossy()));
        div().child(name.unwrap_or_else(|| "preview".to_string()))
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let locked = super::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &Settings::get(cx).theme,
        ))
    }
}

impl Render for PreviewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let style = PreviewStyle {
            text: theme.files_text,
            muted: theme.files_text_muted,
            accent: theme.cursor,
        };
        let (background, ring) = (theme.pane_background, theme.files_directory);
        let id = cx.entity_id();
        div()
            .id(("preview", id))
            .debug_selector(move || format!("preview {id:?}"))
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(background))
            .text_sm()
            .border_1()
            .border_color(gpui::transparent_black())
            .drag_over::<DraggedFiles>(move |style, _, _, _| style.border_color(rgb(ring)))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(rgb(ring)))
            .on_drop(cx.listener(|preview, files: &DraggedFiles, _window, cx| {
                if let Some(path) = content::first(files.paths()) {
                    preview.show(path, cx);
                }
            }))
            .on_drop(cx.listener(|preview, paths: &ExternalPaths, _window, cx| {
                if let Some(path) = content::first(paths.paths().to_vec()) {
                    preview.show(path, cx);
                }
            }))
            .child(PreviewView::new(self.pane.clone(), style))
    }
}

impl WindowPanel for PreviewPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "Preview".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "preview".to_string()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::Preview)
    }
}

impl Workspace {
    /// The file pane `files`'s cursor came to an entry: the previews it
    /// sends to show it.
    pub(super) fn on_cursor_moved(
        &mut self,
        files: &gpui::Entity<super::files::FilesPanel>,
        super::files::CursorMoved(path): &super::files::CursorMoved,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview_on(files.entity_id(), path, cx);
    }

    /// The pane `from` gained focus: when it is a file pane, the
    /// previews it sends to show the entry its cursor is on.
    pub(super) fn preview_cursor_of(&self, from: gpui::EntityId, cx: &mut App) {
        let Some(super::panel::Panel::Files(files)) = self.panel(from, cx) else {
            return;
        };
        if let Some(path) = files.read(cx).cursor_path(cx) {
            self.preview_on(from, &path, cx);
        }
    }

    /// Show `path` in the previews `from` sends to, as its `send` says
    /// (see [`super::sends`]).
    pub(super) fn preview_on(&self, from: gpui::EntityId, path: &Path, cx: &mut App) {
        for to in self.sends.receivers(from) {
            if let Some(super::panel::Panel::Preview(preview)) = self.panel(to, cx) {
                preview.update(cx, |preview, cx| preview.show(path.to_path_buf(), cx));
            }
        }
    }
}
