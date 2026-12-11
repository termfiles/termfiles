//! A pane showing the file log (see [`super::file_log`]): what this
//! termfiles has done to files, newest first, kept up to date as more is
//! done. A row that did more than its line says (for example, a copy of many items)
//! opens with a click to list it item by item, and closes with another.
//! One that can be undone has an Undo at its end (see [`super::undo`]),
//! and says `undone` once it is; an undo has a Redo, and says `redone`.
//!
//! It is in no directory and follows none, so it takes no part in links or
//! feeds; it can be named, attached and closed with others, and floated,
//! like any pane. A layout opens one with `log = {}`, and Workspace: Open
//! File Log (`workspace::NewFileLog`) opens one.

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, div, px, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};

use crate::layout;
use crate::settings::Settings;

use super::chrome::docked_title_suffix;
use super::file_log::{Entry, FileLog, Kind, row};
use super::panel::WindowPanel;
use super::workspace::Workspace;

pub struct FileLogPanel {
    pub(super) focus: FocusHandle,
    /// The entries opened to list what they did, by `seq`.
    open: HashSet<u64>,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable.
    pub(super) workspace: WeakEntity<Workspace>,
    /// Redraws it when the log changes.
    _log: Subscription,
}

impl FileLogPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            open: HashSet::new(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            _log: cx.observe_global::<FileLog>(|_, cx| cx.notify()),
        }
    }

    /// Open the entry `seq` to list what it did, or close it.
    pub(super) fn toggle(&mut self, seq: u64, cx: &mut Context<Self>) {
        if !self.open.remove(&seq) {
            self.open.insert(seq);
        }
        cx.notify();
    }

    /// Whether the entry `seq` lists what it did.
    pub(super) fn is_open(&self, seq: u64) -> bool {
        self.open.contains(&seq)
    }
}

impl EventEmitter<PanelEvent> for FileLogPanel {}

impl Focusable for FileLogPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for FileLogPanel {
    fn panel_name(&self) -> &'static str {
        "log"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for FileLogPanel {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("file log")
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

impl Render for FileLogPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let (background, text, muted, error, hover) = (
            theme.pane_background,
            theme.files_text,
            theme.files_text_muted,
            theme.files_error,
            theme.files_selection,
        );
        let entries = FileLog::newest_first(cx);
        let body = if entries.is_empty() {
            div()
                .p(px(8.0))
                .text_color(rgb(muted))
                .child("No file operations yet")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .children(
                    entries
                        .iter()
                        .map(|entry| self.entry(entry, (text, muted, error, hover), cx)),
                )
                .into_any_element()
        };
        div()
            .id("file-log")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(background))
            .text_color(rgb(text))
            .text_sm()
            .child(body)
    }
}

impl FileLogPanel {
    /// One entry: its line, a mark for one that lists more, and what it did
    /// item by item while it is open.
    fn entry(
        &self,
        entry: &Entry,
        (text, muted, error, hover): (u32, u32, u32, u32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let seq = entry.seq;
        let more = !entry.logged.details.is_empty();
        let open = more && self.is_open(seq);
        let mark = match (more, open) {
            (false, _) => " ",
            (true, false) => "▸",
            (true, true) => "▾",
        };
        let line = div()
            .id(SharedString::from(format!("log-{seq}")))
            .debug_selector(move || format!("log-entry-{seq}"))
            .flex()
            .flex_row()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(2.0))
            .text_color(rgb(if entry.failed.is_some() { error } else { text }))
            .when(more, |line| {
                line.cursor_pointer()
                    .hover(move |style| style.bg(rgb(hover)))
                    .on_click(cx.listener(move |panel, _, _, cx| panel.toggle(seq, cx)))
            })
            .child(div().text_color(rgb(muted)).child(mark))
            .child(div().flex_1().child(row(entry)))
            .children(self.undo_control(entry, muted, hover));
        let details = open.then(|| {
            div().flex().flex_col().pl(px(28.0)).pb(px(2.0)).children(
                entry
                    .logged
                    .details
                    .iter()
                    .map(|detail| div().text_color(rgb(muted)).child(detail.clone())),
            )
        });
        div().flex().flex_col().child(line).children(details)
    }
}

impl FileLogPanel {
    /// Its entry's Undo, for one that can be undone and has not been; or
    /// that it has been.
    fn undo_control(&self, entry: &Entry, muted: u32, hover: u32) -> Option<gpui::AnyElement> {
        if entry.undo.is_none() || entry.failed.is_some() {
            return None;
        }
        // An undo's own is its redo.
        let redo = matches!(entry.kind, Kind::Undid(_));
        if entry.undone {
            let said = if redo { "redone" } else { "undone" };
            return Some(div().text_color(rgb(muted)).child(said).into_any_element());
        }
        let seq = entry.seq;
        let workspace = self.workspace.clone();
        Some(
            div()
                .id(SharedString::from(format!("log-undo-{seq}")))
                .debug_selector(move || format!("log-undo-{seq}"))
                .px(px(6.0))
                .rounded(px(4.0))
                .text_color(rgb(muted))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(hover)))
                .child(if redo { "Redo" } else { "Undo" })
                .on_click(move |_, _, cx| {
                    // Not the row's click, which opens it.
                    cx.stop_propagation();
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |workspace, cx| workspace.undo_logged(seq, cx));
                    }
                })
                .into_any_element(),
        )
    }
}

impl WindowPanel for FileLogPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "File log".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "file log".to_string()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::FileLog)
    }
}
