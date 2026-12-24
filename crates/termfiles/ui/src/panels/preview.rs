//! A preview pane as a panel: the `termfiles-preview` crate's pane, which
//! reads and draws what one file or folder holds, docked, given paths and
//! framed here.
//!
//! It shows nothing until it is given a path: a file dropped on it, from a
//! file pane or from outside the window, or what a pane feeds it (see
//! [`super::feeds`]): a file pane's file, the one under its cursor, as the
//! user moves it (not where a listing puts it) and as the pane gains
//! focus, or a pane's directory, as it moves.
//!
//! A layout places one with `preview = {}`, and Workspace: New Preview Pane
//! (`workspace::NewPreview`) opens one. It is in no directory of its own.

use std::path::Path;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    WeakEntity, Window, div, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use termfiles_preview_ui::{PreviewPane, PreviewStyle, PreviewView};

use crate::actions::{context, preview as actions};
use crate::layout;
use crate::settings::Theme;

use super::dock::chrome::docked_title_suffix;
use super::drops::drop_area;
use super::panel::WindowPanel;
use super::workspace::Workspace;

/// How many seconds its keys go back or on in a sound or a video.
const SEEK: i32 = 5;

pub struct PreviewPanel {
    pub focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable.
    pub workspace: WeakEntity<Workspace>,
    /// What it shows, read and drawn by the preview crate.
    pub pane: Entity<PreviewPane>,
    /// What its layout said it shows at the start (`path`), which a saved
    /// layout says again: a path written out, or `"$args.N"`.
    pub start: Option<layout::StartPath>,
    /// Drawing again as the pane changes.
    _redraws: Subscription,
}

impl PreviewPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let pane = (crate::pane_makers::PaneMakers::get(cx).preview)(cx);
        // The pane is drawn as part of this panel, not as a view of its own:
        // what it has read, which comes in after `show`, is drawn only once
        // this panel is, so the panel draws again on each change of the pane.
        // Without it a file read showed "Reading…" until something else (a
        // move of the mouse) drew the window again.
        let redraws = cx.observe(&pane, |_, _, cx| cx.notify());
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            pane,
            start: None,
            _redraws: redraws,
        }
    }

    /// Show `path` (see [`PreviewPane::show`]).
    pub fn show(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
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
        let locked = super::dock::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &crate::settings::get(cx).theme,
        ))
    }
}

/// A preview's colors, from the theme.
pub fn preview_style(theme: &Theme) -> PreviewStyle {
    PreviewStyle {
        text: theme.files_text,
        muted: theme.files_text_muted,
        accent: theme.accent,
    }
}

impl Render for PreviewPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let style = preview_style(theme);
        let background = theme.pane_background;
        let id = cx.entity_id();
        div()
            .id(("preview", id))
            .debug_selector(move || format!("preview {id:?}"))
            .track_focus(&self.focus)
            // Its keys mean something only on what is played.
            .when(self.pane.read(cx).media().is_some(), |panel| {
                panel
                    .key_context(context::PREVIEW)
                    .on_action(cx.listener(|panel, _: &actions::TogglePlay, _, cx| {
                        panel.pane.update(cx, PreviewPane::toggle_play);
                    }))
                    .on_action(cx.listener(|panel, _: &actions::SeekBack, _, cx| {
                        panel.pane.update(cx, |pane, cx| pane.seek_by(-SEEK, cx));
                    }))
                    .on_action(cx.listener(|panel, _: &actions::SeekForward, _, cx| {
                        panel.pane.update(cx, |pane, cx| pane.seek_by(SEEK, cx));
                    }))
                    .on_action(cx.listener(|panel, _: &actions::ToggleMute, _, cx| {
                        panel.pane.update(cx, PreviewPane::toggle_mute);
                    }))
            })
            .relative()
            .size_full()
            .bg(rgb(background))
            .text_sm()
            .child(PreviewView::new(self.pane.clone(), style))
            .child(drop_area(cx))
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
        Some(layout::Pane::Preview {
            path: self.start.clone(),
        })
    }
}

impl Workspace {
    /// The user moved file pane `files`'s cursor to an entry: the previews
    /// it feeds its cursor show that entry.
    pub fn on_cursor_moved(
        &mut self,
        files: gpui::Entity<super::files::FilesPanel>,
        super::files::CursorMoved(path): &super::files::CursorMoved,
        cx: &mut Context<Self>,
    ) {
        self.feed_cursor(files.entity_id(), path, cx);
    }

    /// The pane `from` gained focus: when it is a file pane, the previews
    /// it feeds its cursor show the entry its cursor is on.
    pub fn feed_cursor_of(&self, from: gpui::EntityId, cx: &mut App) {
        let Some(super::panel::Panel::Files(files)) = self.panel(from, cx) else {
            return;
        };
        if let Some(path) = files.read(cx).cursor_path(cx) {
            self.feed_cursor(from, &path, cx);
        }
    }

    /// Show `path` in the previews `from` feeds the entry under its cursor,
    /// as it says (see [`super::feeds`]).
    pub fn feed_cursor(&self, from: gpui::EntityId, path: &Path, cx: &mut App) {
        for to in self.feeds.receivers(from, super::feeds::Feed::Cursor) {
            if let Some(super::panel::Panel::Preview(preview)) = self.panel(to, cx) {
                preview.update(cx, |preview, cx| preview.show(path.to_path_buf(), cx));
            }
        }
    }
}
