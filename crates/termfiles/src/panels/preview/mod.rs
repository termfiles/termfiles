//! A pane showing what one file or folder holds: a folder's or an archive's
//! entries, an image, Markdown as a document, or text, highlighted by what
//! its name says it is (see [`content`]).
//!
//! It shows nothing until it is given a path: a file dropped on it, from a
//! file pane or from outside the window, or the file under a file pane's
//! cursor, when the file pane names it in its `sends-to` (see
//! [`super::sends`]): then each move the user makes of that cursor (not
//! where a listing puts it), and that pane gaining the keyboard, shows the
//! file it is on. A terminal that sends to it shows its directory. A path
//! is read off the UI thread, and what is read last is what is shown,
//! however the reads finish.
//!
//! A layout places one with `preview = {}`, and Workspace: New Preview Pane
//! (`workspace::NewPreview`) opens one. It is in no directory of its own.

pub(in crate::panels) mod content;

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, ExternalPaths, FocusHandle, Focusable, IntoElement, ObjectFit,
    Render, SharedString, Task, WeakEntity, Window, div, img, px, rgb, svg,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::text::TextView;
use termfiles_files::DraggedFiles;

use crate::layout;
use crate::settings::Settings;

use super::bar::icon_path;
use super::chrome::docked_title_suffix;
use super::panel::{WindowPanel, home_relative};
use super::workspace::Workspace;
use content::{Content, ENTRY_LIMIT, TEXT_LIMIT};

pub struct PreviewPanel {
    pub(super) focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable.
    pub(super) workspace: WeakEntity<Workspace>,
    /// The path shown, and what of it has been read; `None` while it is
    /// being read.
    shown: Option<(PathBuf, Option<Content>)>,
    /// Reading the path shown; replaced, and so dropped, by the next.
    _reading: Option<Task<()>>,
}

impl PreviewPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            shown: None,
            _reading: None,
        }
    }

    /// The path shown, if any.
    pub(super) fn shown(&self) -> Option<&Path> {
        self.shown.as_ref().map(|(path, _)| path.as_path())
    }

    /// What is shown of it, once read.
    #[cfg(test)]
    pub(super) fn content(&self) -> Option<&Content> {
        self.shown.as_ref()?.1.as_ref()
    }

    /// Show `path`, reading it off the UI thread. The path shown already is
    /// left as it is, so a file pane gaining the keyboard reads nothing
    /// again.
    pub(super) fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.shown() == Some(path.as_path()) {
            return;
        }
        self.shown = Some((path.clone(), None));
        let read = cx.background_spawn({
            let path = path.clone();
            async move { content::load(&path) }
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
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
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
        let (background, text, muted, ring) = (
            theme.pane_background,
            theme.files_text,
            theme.files_text_muted,
            theme.files_directory,
        );
        let id = cx.entity_id();
        let body = match &self.shown {
            None => said(
                "Drop a file here, or name this pane in a file pane's `sends-to` to show \
                 the file its cursor is on",
                muted,
            ),
            Some((path, None)) => div()
                .flex()
                .flex_col()
                .size_full()
                .child(header(path, None, muted))
                .child(said("Reading…", muted))
                .into_any_element(),
            Some((path, Some(content))) => div()
                .flex()
                .flex_col()
                .size_full()
                .child(header(path, Some(content), muted))
                .child(
                    div()
                        .debug_selector(move || format!("preview-body {id:?}"))
                        .flex_1()
                        .min_h_0()
                        .child(body(id, path, content, theme.cursor, muted)),
                )
                .into_any_element(),
        };
        div()
            .id(("preview", id))
            .debug_selector(move || format!("preview {id:?}"))
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(background))
            .text_color(rgb(text))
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
            .child(body)
    }
}

/// A line saying something in place of what is shown.
fn said(what: &'static str, muted: u32) -> gpui::AnyElement {
    div()
        .p(px(8.0))
        .text_color(rgb(muted))
        .child(what)
        .into_any_element()
}

/// The path's name and folder, and what kind of thing it is.
fn header(path: &Path, content: Option<&Content>, muted: u32) -> impl IntoElement + use<> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let folder = path.parent().map(home_relative).unwrap_or_default();
    let kind = content.map(|content| match content {
        Content::Folder { entries, .. } => count(entries.len(), "entry", "entries"),
        Content::Archive { entries, .. } => {
            format!("archive, {}", count(entries.len(), "entry", "entries"))
        }
        Content::Image => "image".to_string(),
        Content::Markdown { .. } => "Markdown".to_string(),
        Content::Text { language, .. } => language.unwrap_or("text").to_string(),
        Content::Other { kind, size } => format!("{kind}, {}", content::size_text(*size)),
        Content::Unreadable(_) => "unreadable".to_string(),
    });
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(4.0))
        .child(div().flex_none().child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(rgb(muted))
                .child(folder),
        )
        .children(kind.map(|kind| {
            div()
                .flex_none()
                .text_xs()
                .text_color(rgb(muted))
                .debug_selector(|| "preview-kind".to_string())
                .child(kind)
        }))
}

/// "1 entry", "3 entries".
fn count(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// What is shown of `content`, filling the pane below the header.
fn body(
    id: gpui::EntityId,
    path: &Path,
    content: &Content,
    accent: u32,
    muted: u32,
) -> gpui::AnyElement {
    let scroll = |name: &'static str| {
        div()
            .id((name, id))
            .size_full()
            .overflow_y_scroll()
            .px(px(8.0))
            .pb(px(8.0))
    };
    let note = |text: String| {
        div()
            .pt(px(6.0))
            .text_xs()
            .text_color(rgb(muted))
            .child(text)
    };
    match content {
        Content::Folder { entries, cut } => scroll("preview-folder")
            .children(entries.iter().map(|(name, is_dir)| {
                let icon = if *is_dir { "folder" } else { "file" };
                let tint = if *is_dir { accent } else { muted };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        svg()
                            .path(icon_path(icon))
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(tint)),
                    )
                    .child(div().truncate().child(name.clone()))
            }))
            .children(cut.then(|| note(format!("Only the first {ENTRY_LIMIT} are listed."))))
            .into_any_element(),
        Content::Archive { entries, cut } => scroll("preview-archive")
            .children(
                entries
                    .iter()
                    .map(|entry| div().truncate().child(entry.clone())),
            )
            .children(cut.then(|| note(format!("Only the first {ENTRY_LIMIT} are listed."))))
            .into_any_element(),
        Content::Image => div()
            .size_full()
            .p(px(8.0))
            .child(
                img(path.to_path_buf())
                    .object_fit(ObjectFit::Contain)
                    .size_full(),
            )
            .into_any_element(),
        Content::Markdown { text, cut } => scroll("preview-markdown")
            .child(
                TextView::markdown(
                    SharedString::from(format!("preview-md-{id:?}")),
                    text.clone(),
                )
                .selectable(true),
            )
            .children(cut.then(|| note(cut_note())))
            .into_any_element(),
        Content::Text {
            text,
            language,
            cut,
        } => scroll("preview-text")
            .child(
                TextView::markdown(
                    SharedString::from(format!("preview-text-{id:?}")),
                    content::code_block(text, *language),
                )
                .selectable(true),
            )
            .children(cut.then(|| note(cut_note())))
            .into_any_element(),
        Content::Other { .. } => said("Nothing of it to show here", muted),
        Content::Unreadable(why) => div()
            .p(px(8.0))
            .text_color(rgb(muted))
            .child(why.clone())
            .into_any_element(),
    }
}

/// What a text cut short says.
fn cut_note() -> String {
    format!("Only the first {} KiB is shown.", TEXT_LIMIT / 1024)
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

    /// The pane `from` gained the keyboard: when it is a file pane, the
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
