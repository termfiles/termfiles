//! A places pane: folders to go to, listed down it, as a file manager's
//! side panel has them. A click on one feeds it as a directory, as a pane
//! feeds its own (see [`super::feeds`]): to the panes the right-click menu's
//! Feed ▸ Directory To… names, or a layout's `feeds`. With none, a notice
//! says how to name them.
//!
//! The folders are `[places]` in the config file, or the usual ones, until
//! they are edited here (see [`crate::places`]): a folder dropped on the pane
//! is listed where a line shows, one listed is dragged elsewhere in the list,
//! and its right-click menu takes it off. A place dragged is a
//! [`DraggedPlace`], not files: dropped on a file pane, those would be moved
//! there.
//!
//! The pane is in no directory of its own, so it follows
//! none and takes nothing fed. A layout places one with `places = {}`, and
//! Workspace: New Places Pane (`workspace::NewPlaces`) opens one.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Context, DragMoveEvent, EventEmitter, ExternalPaths, FocusHandle, Focusable, IntoElement,
    MouseButton, Pixels, Point, Render, ScrollHandle, WeakEntity, Window, div, px, rgb, svg,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use termfiles_files_ui::Dragged;

use crate::layout;
use crate::places::{Edit, Place};

use super::bar::icon_path;
use super::dock::chrome::docked_title_suffix;
use super::drops::drop_area;
use super::feeds::Feed;
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;

/// A row's height, in pixels.
const ROW_HEIGHT: f32 = 28.0;

/// The room around the rows, in pixels.
const PADDING: f32 = 4.0;

/// One of the places, being dragged to elsewhere in the list.
struct DraggedPlace(Place);

/// What follows the pointer as a place is dragged: its name, at the pointer.
struct PlacePreview {
    name: String,
    /// Where in the row the drag began: gpui draws this where the row was,
    /// moved as far as the pointer.
    pointer: Point<Pixels>,
}

impl Render for PlacePreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        div().pl(self.pointer.x).pt(self.pointer.y).child(
            div()
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .shadow_md()
                .whitespace_nowrap()
                .text_sm()
                .bg(rgb(theme.files_selection))
                .text_color(rgb(theme.files_text))
                .child(self.name.clone()),
        )
    }
}

/// The gap between rows nearest to `y`, down from the top of the first of
/// `count`: 0 is before the first, `count` after the last.
fn gap_at(y: f32, count: usize) -> usize {
    ((y / ROW_HEIGHT).round().max(0.0) as usize).min(count)
}

pub struct PlacesPanel {
    pub focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable, and to feed
    /// a folder clicked.
    pub workspace: WeakEntity<Workspace>,
    /// The folder clicked last, which is picked out.
    pub chosen: Option<PathBuf>,
    /// The gap between rows a drag over the pane would drop into.
    gap: Option<usize>,
    /// The place right-clicked, for the menu.
    pointed: Option<Place>,
    scroll: ScrollHandle,
}

impl PlacesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            chosen: None,
            gap: None,
            pointed: None,
            scroll: ScrollHandle::new(),
        }
    }

    /// List `paths`, folders dropped, where they were dropped.
    pub fn add(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.take_gap(cx);
        self.edit(Edit::Add { paths, before }, window, cx);
    }

    /// The place after the gap dropped into, if it is not the last.
    fn take_gap(&mut self, cx: &App) -> Option<Place> {
        let gap = self.gap.take()?;
        crate::places::get(cx).get(gap).cloned()
    }

    /// Edit the list, or say why not.
    fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Err(why) = crate::places::edit(edit, cx) else {
            return;
        };
        let workspace = self.workspace.clone();
        // The workspace may be what is handing this pane the drop.
        window.defer(cx, move |_window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                let _ = workspace.show_notice(Err(why), cx);
            });
        });
    }

    /// A `T` is dragged: note the gap it is over, if it is over the pane.
    fn drag_moved<T: 'static>(
        &mut self,
        event: &DragMoveEvent<T>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = event.event.position;
        let gap = event.bounds.contains(&at).then(|| {
            let top = event.bounds.top() + self.scroll.offset().y + px(PADDING);
            gap_at(f32::from(at.y - top), crate::places::get(cx).len())
        });
        if self.gap != gap {
            self.gap = gap;
            cx.notify();
        }
    }

    /// The items for editing the list: taking off the place right-clicked,
    /// and listing what the config file says again.
    fn edit_items(&self, menu: PopupMenu, cx: &Context<Self>) -> PopupMenu {
        let item = |label: String, edit: Edit| {
            let panel = cx.entity().downgrade();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let edit = edit.clone();
                let _ = panel.update(cx, |panel, cx| panel.edit(edit, window, cx));
            })
        };
        let remove = self.pointed.clone().map(|place| {
            let label = format!("Remove “{}” from Places", place.name);
            item(label, Edit::Remove(place))
        });
        let reset = item("Reset Places".into(), Edit::Reset).disabled(!crate::places::edited(cx));
        menu.when_some(remove, |menu, remove| menu.item(remove))
            .item(reset)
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
                let (dragged, pointed) = (place.clone(), place.clone());
                div()
                    .id(("place", ix))
                    .debug_selector(move || format!("place {ix}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_none()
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
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, _, _window, _cx| {
                            panel.pointed = Some(pointed.clone());
                        }),
                    )
                    .on_drag(DraggedPlace(dragged), |dragged, pointer, _window, cx| {
                        let name = dragged.0.name.clone();
                        cx.new(|_| PlacePreview { name, pointer })
                    })
            });
        // Where a drag would drop, while there is one: it may have ended
        // elsewhere, which this pane is not told.
        let line = self.gap.filter(|_| cx.has_active_drag()).map(|gap| {
            div()
                .debug_selector(move || format!("places-gap {gap}"))
                .absolute()
                .left(px(PADDING))
                .right(px(PADDING))
                .top(px(PADDING + gap as f32 * ROW_HEIGHT - 1.0))
                .h(px(2.0))
                .bg(rgb(accent))
        });
        let empty = crate::places::get(cx).is_empty().then(|| {
            div()
                .p_2()
                .text_color(rgb(muted))
                .child("Drop folders here to list them")
        });
        let (panel, workspace) = (cx.entity().downgrade(), self.workspace.clone());
        div()
            .id(("places", id))
            .debug_selector(move || format!("places {id:?}"))
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(rgb(theme.pane_background))
            .text_sm()
            .on_drag_move(cx.listener(Self::drag_moved::<DraggedPlace>))
            .on_drag_move(cx.listener(Self::drag_moved::<Dragged>))
            .on_drag_move(cx.listener(Self::drag_moved::<ExternalPaths>))
            .on_drop(cx.listener(|panel, dragged: &DraggedPlace, window, cx| {
                let (place, before) = (dragged.0.clone(), panel.take_gap(cx));
                panel.edit(Edit::Move { place, before }, window, cx);
            }))
            // Before a row notes that it is the one.
            .capture_any_mouse_down(cx.listener(|panel, _, _window, _cx| panel.pointed = None))
            .child(
                div()
                    .id("places-list")
                    .relative()
                    .size_full()
                    .p(px(PADDING))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows)
                    .children(empty)
                    .children(line),
            )
            .child(drop_area(cx))
            .context_menu(move |menu, window, cx| {
                let menu = match panel.upgrade() {
                    Some(panel) => panel.update(cx, |panel, cx| panel.edit_items(menu, cx)),
                    None => menu,
                };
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
