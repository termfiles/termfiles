//! A places pane: folders to go to, listed down it, as a file manager's
//! side panel has them. A click on one feeds it as a directory, as a pane
//! feeds its own (see [`super::feeds`]): to the panes the right-click menu's
//! Feed ▸ Directory To… names, or a layout's `feeds`. With none, a notice
//! says how to name them.
//!
//! The folders are `[places]` in the config file, or the usual ones (see
//! [`crate::places`]). The pane is in no directory of its own, so it follows
//! none and takes nothing fed. A layout places one with `places = {}`, and
//! Workspace: New Places Pane (`workspace::NewPlaces`) opens one.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, WeakEntity, Window,
    div, px, rgb, svg,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::ContextMenuExt as _;

use crate::layout;

use super::bar::icon_path;
use super::dock::chrome::docked_title_suffix;
use super::feeds::Feed;
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;

/// A row's height, in pixels.
const ROW_HEIGHT: f32 = 28.0;

pub struct PlacesPanel {
    pub focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable, and to feed
    /// a folder clicked.
    pub workspace: WeakEntity<Workspace>,
    /// The folder clicked last, which is picked out.
    pub chosen: Option<PathBuf>,
}

impl PlacesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            chosen: None,
        }
    }

    /// Feed `path`, a folder clicked.
    pub fn choose(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = Some(path.clone());
        cx.notify();
        let (workspace, from) = (self.workspace.clone(), cx.entity_id());
        // The workspace looks at its panels as it feeds.
        window.defer(cx, move |_window, cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.feed_place(from, &path, cx));
        });
    }
}

impl EventEmitter<PanelEvent> for PlacesPanel {}

impl Focusable for PlacesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for PlacesPanel {
    fn panel_name(&self) -> &'static str {
        "places"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for PlacesPanel {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("places")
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

impl Render for PlacesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let (text, muted, hover, accent) = (
            theme.files_text,
            theme.files_text_muted,
            theme.files_selection,
            theme.accent,
        );
        let id = cx.entity_id();
        let rows = crate::places::get(cx)
            .iter()
            .enumerate()
            .map(|(ix, place)| {
                let chosen = self.chosen.as_ref() == Some(&place.path);
                let path = place.path.clone();
                div()
                    .id(("place", ix))
                    .debug_selector(move || format!("place {ix}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(rgb(if chosen { text } else { muted }))
                    .when(chosen, |row| row.bg(rgb(hover)))
                    .hover(move |row| row.bg(rgb(hover)).text_color(rgb(text)))
                    .child(
                        svg()
                            .flex_none()
                            .path(icon_path(&place.icon))
                            .size(px(16.0))
                            .text_color(rgb(if chosen { accent } else { muted })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(place.name.clone()),
                    )
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel.choose(path.clone(), window, cx);
                    }))
            });
        let workspace = self.workspace.clone();
        div()
            .id(("places", id))
            .debug_selector(move || format!("places {id:?}"))
            .track_focus(&self.focus)
            .size_full()
            .p_1()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(rgb(theme.pane_background))
            .text_sm()
            .children(rows)
            .context_menu(move |menu, window, cx| {
                pane_items(menu, id, PaneKind::Places, &workspace, window, cx)
            })
    }
}

impl WindowPanel for PlacesPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "Places".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "places".to_string()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::Places)
    }
}

impl Workspace {
    /// Places pane `from` had `path` clicked: the panes it feeds its
    /// directory go there, or show it, as a pane's own directory is fed. With
    /// none, a notice says how to name them.
    pub fn feed_place(
        &mut self,
        from: gpui::EntityId,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if self.feeds.receivers(from, Feed::Dir).is_empty() {
            let _ = self.show_notice(
                Err(
                    "This places pane feeds no pane yet: right-click it and choose \
                     Feed ▸ Directory To…"
                        .into(),
                ),
                cx,
            );
            return;
        }
        self.feed_dir(from, path, cx);
    }
}
