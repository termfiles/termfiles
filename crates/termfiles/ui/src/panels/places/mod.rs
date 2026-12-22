//! A places pane: folders to go to, listed down it, as a file manager's
//! side panel has them. A click on one feeds it as a directory, as a pane
//! feeds its own (see [`super::feeds`]): to the panes the right-click menu's
//! Feed ▸ Directory To… names, or a layout's `feeds`. With none, a notice
//! says how to name them.
//!
//! The folders are `[places]` in the config file, or the usual ones, until
//! they are edited here (see [`crate::places`]): a folder dropped on the pane
//! is listed where a line shows, one listed is dragged elsewhere in the list,
//! and its right-click menu takes it off. A place dragged to
//! another pane is only gone to, shown or typed there (see
//! [`Origin::Places`]): the folder is never moved.
//!
//! A place's name is typed in its row ([`renaming`]), and its icon chosen in
//! the palette, as the bar's are.
//!
//! While it has focus, a cursor is on one of the places, which the keys move
//! and act on (the `Places` context in [`crate::keymap`]).
//!
//! Under the places are the drives mounted now (see
//! [`crate::places::drives`]), which come and go by themselves. A drive is
//! gone to as a place is, but is nobody's to edit: dragged up among the places,
//! it is listed as one of them, and stays there once it is unmounted.
//!
//! The row of a drive, or of a folder one is mounted on, says how full it is
//! ([`space`]).
//!
//! The pane is in no directory of its own, so it follows
//! none and takes nothing fed. A layout places one with `places = {}`, and
//! Workspace: New Places Pane (`workspace::NewPlaces`) opens one.

mod renaming;
mod space;

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Context, DragMoveEvent, EventEmitter, ExternalPaths, FocusHandle, Focusable, IntoElement,
    MouseButton, Render, ScrollHandle, WeakEntity, Window, div, px, rgb, svg,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use termfiles_files_protocol::{Entry, Kind};
use termfiles_files_ui::{DragPreview, Dragged, Origin};

use crate::actions::{context, places as actions};
use crate::layout;
use crate::places::{Edit, Place};

use super::bar::icon_path;
use super::dock::chrome::docked_title_suffix;
use super::drops::drop_area;
use super::feeds::Feed;
use super::files::render::files_style;
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;

/// A row's height, in pixels.
const ROW_HEIGHT: f32 = 28.0;

/// A row's line of text, in pixels.
const LINE: f32 = 20.0;

/// The room around the rows, in pixels.
const PADDING: f32 = 4.0;

/// The room the line between the places and the drives takes, in pixels.
const DIVIDER: f32 = 9.0;

/// `place` as it is dragged. It is not looked up on the disk: a folder on a
/// drive not mounted now can still be moved in the list.
fn dragged(place: &Place) -> Dragged {
    Dragged::Files {
        entries: vec![Entry {
            path: place.path.clone(),
            name: place.name.clone(),
            kind: Kind::Directory,
            len: 0,
            ok: true,
            modified: None,
        }],
        from: Origin::Places,
    }
}

/// The rows, top to bottom: the places, and then the drives.
fn rows(cx: &App) -> Vec<Place> {
    let mut rows = crate::places::get(cx).to_vec();
    rows.extend(crate::places::drives(cx));
    rows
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
    /// The row the keys act on, by its number, the drives counted on after the
    /// places: in the list as it is now, or past its end once it got shorter
    /// elsewhere (see [`Self::cursor`]).
    cursor: usize,
    /// The gap between rows a drag over the pane would drop into.
    gap: Option<usize>,
    /// The place right-clicked, for the menu; not a drive.
    pointed: Option<Place>,
    scroll: ScrollHandle,
    /// The name being typed in a row, if one is.
    renaming: Option<renaming::Renaming>,
    /// How full the rows' drives are.
    spaces: space::Spaces,
}

impl PlacesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            chosen: None,
            cursor: 0,
            gap: None,
            pointed: None,
            scroll: ScrollHandle::new(),
            renaming: None,
            spaces: space::Spaces::default(),
        }
    }

    /// The row under the cursor and the place or drive there; `None` with
    /// none.
    pub fn cursor(&self, cx: &App) -> Option<(usize, Place)> {
        let mut rows = rows(cx);
        let ix = self.cursor.min(rows.len().checked_sub(1)?);
        Some((ix, rows.swap_remove(ix)))
    }

    /// The row under the cursor and the place there, to edit; where it is a
    /// drive, a notice says why not.
    fn place_to_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(usize, Place)> {
        let (ix, place) = self.cursor(cx)?;
        if ix < crate::places::get(cx).len() {
            return Some((ix, place));
        }
        let why = format!(
            "{} is listed for as long as it is mounted: drag it up among the places to keep it",
            place.name
        );
        self.say(why, window, cx);
        None
    }

    /// Put the cursor on row `ix`, or the last, and show it.
    fn put_cursor(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.cursor = ix.min(rows(cx).len().saturating_sub(1));
        // The line above the drives is an item of the list too.
        let places = crate::places::get(cx).len();
        let past_line = places > 0 && self.cursor >= places;
        self.scroll
            .scroll_to_item(self.cursor + usize::from(past_line));
        cx.notify();
    }

    /// Move the cursor `by` rows, stopping at the ends.
    fn move_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some((ix, _)) = self.cursor(cx) {
            self.put_cursor(ix.saturating_add_signed(by), cx);
        }
    }

    /// Move the place under the cursor a row up or down, the cursor with it.
    fn move_under_cursor(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ix, place)) = self.place_to_edit(window, cx) else {
            return;
        };
        let places = crate::places::get(cx);
        let before = match down {
            false if ix == 0 => return,
            true if ix + 1 == places.len() => return,
            false => places.get(ix - 1),
            true => places.get(ix + 2),
        };
        let before = before.cloned();
        self.edit(Edit::Move { place, before }, window, cx);
    }

    /// List `paths`, folders dropped, where they were dropped.
    pub fn add(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.take_gap(cx);
        self.edit(Edit::Add { paths, before }, window, cx);
    }

    /// Move the place dropped, by its path in `paths`, to where it was
    /// dropped. A drive is listed there as a place.
    pub fn move_place(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let before = self.take_gap(cx);
        let place = { crate::places::get(cx).iter() }.find(|place| paths.contains(&place.path));
        if let Some(place) = place.cloned() {
            self.edit(Edit::Move { place, before }, window, cx);
        } else {
            let paths = paths.to_vec();
            self.edit(Edit::Add { paths, before }, window, cx);
        }
    }

    /// The place after the gap dropped into, if it is not the last.
    fn take_gap(&mut self, cx: &App) -> Option<Place> {
        let gap = self.gap.take()?;
        crate::places::get(cx).get(gap).cloned()
    }

    /// Edit the list, or say why not. The cursor stays on its place; where
    /// that is the one taken off, on the next.
    fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let under_cursor = self.cursor(cx);
        let Err(why) = crate::places::edit(edit, cx) else {
            if let Some((ix, place)) = under_cursor {
                let now = rows(cx).iter().position(|known| *known == place);
                self.put_cursor(now.unwrap_or(ix), cx);
            }
            return;
        };
        self.say(why, window, cx);
    }

    /// Say in a notice why something was not done.
    fn say(&self, why: String, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Choose another icon for `place`.
    fn change_icon(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let (panel, workspace) = (cx.entity().downgrade(), self.workspace.clone());
        // The workspace asks, once this pane is done.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                let now = place.icon.clone();
                let give = move |_: &mut Workspace,
                                 icon: String,
                                 window: &mut Window,
                                 cx: &mut Context<Workspace>| {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.edit(Edit::SetIcon { place, icon }, window, cx);
                    });
                };
                workspace.ask_icon("Icon for the place", Some(&now), window, cx, give);
            });
        });
    }

    /// The items for editing the list: what is done to the place
    /// right-clicked, and listing what the config file says again.
    fn edit_items(&self, menu: PopupMenu, cx: &Context<Self>) -> PopupMenu {
        type Act = fn(&mut PlacesPanel, Place, &mut Window, &mut Context<PlacesPanel>);
        let panel = cx.entity().downgrade();
        let menu = match self.pointed.clone() {
            Some(place) => {
                let item = |label: String, act: Act| {
                    let (panel, place) = (panel.clone(), place.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let (panel, place) = (panel.clone(), place.clone());
                        // Once the menu has closed, which gives focus back.
                        window.defer(cx, move |window, cx| {
                            let _ = panel.update(cx, |panel, cx| act(panel, place, window, cx));
                        });
                    })
                };
                menu.item(item("Rename".into(), Self::rename))
                    .item(item("Change Icon…".into(), Self::change_icon))
                    .item(item(
                        format!("Remove “{}” from Places", place.name),
                        |panel, place, window, cx| panel.edit(Edit::Remove(place), window, cx),
                    ))
            }
            None => menu,
        };
        let reset = PopupMenuItem::new("Reset Places").on_click(move |_, window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.edit(Edit::Reset, window, cx));
        });
        menu.item(reset.disabled(!crate::places::edited(cx)))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = rows(cx);
        self.read_spaces(&listed, cx);
        let cursor = { self.cursor(cx) }
            .map(|(ix, _)| ix)
            .filter(|_| self.focus.is_focused(window));
        let theme = &crate::settings::get(cx).theme;
        let (text, muted, hover, accent, border) = (
            theme.files_text,
            theme.files_text_muted,
            theme.files_selection,
            theme.accent,
            theme.files_border,
        );
        let style = files_style(theme);
        let mut name_field = self.name_field(cx);
        let typing = self.rename_focused(window, cx);
        let id = cx.entity_id();
        let places = crate::places::get(cx).len();
        let mut rows: Vec<_> =
            listed
                .iter()
                .enumerate()
                .map(|(ix, place)| {
                    let chosen = self.chosen.as_ref() == Some(&place.path);
                    let path = place.path.clone();
                    let pointed = place.clone();
                    let field = name_field
                        .take_if(|(row, _)| *row == ix)
                        .map(|(_, field)| field);
                    let named = field.is_some();
                    let space = self.spaces.get(place);
                    div()
                        .id(("place", ix))
                        .debug_selector(move || format!("place {ix}"))
                        .relative()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_none()
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .when(cursor == Some(ix) || named, |row| {
                            row.border_color(rgb(accent))
                        })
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
                            // The name goes first: what is free wraps to a line
                            // of its own, out of sight, where both do not fit.
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(LINE))
                                .flex()
                                .flex_wrap()
                                .content_start()
                                .gap_x_2()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .flex_grow_1()
                                        .min_w_0()
                                        .max_w_full()
                                        .h(px(LINE))
                                        .line_height(px(LINE))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(field.unwrap_or_else(|| {
                                            place.name.clone().into_any_element()
                                        })),
                                )
                                .children(space.filter(|_| !named).map(|space| {
                                    div()
                                        .debug_selector(move || format!("place-free {ix}"))
                                        .flex_none()
                                        .h(px(LINE))
                                        .line_height(px(LINE))
                                        .text_xs()
                                        .text_color(rgb(muted))
                                        .child(space::free(space))
                                })),
                        )
                        .children(space.map(|space| space::bar(space, theme)))
                        .when_some(space, |row, space| {
                            row.tooltip(move |window, cx| {
                                Tooltip::new(space::in_full(space)).build(window, cx)
                            })
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |panel, _, _window, _cx| {
                                panel.pointed = (ix < places).then(|| pointed.clone());
                            }),
                        )
                        // In the name being typed, the mouse is the field's.
                        .when(!named, |row| {
                            row.on_click(cx.listener(move |panel, _, window, cx| {
                                panel.cursor = ix;
                                panel.choose(path.clone(), window, cx);
                            }))
                            .on_drag(
                                dragged(place),
                                move |dragged, begun, _window, cx| {
                                    cx.new(|_| DragPreview::new(dragged, begun, style))
                                },
                            )
                        })
                        .into_any_element()
                })
                .collect();
        let empty = rows.is_empty().then(|| {
            div()
                .p_2()
                .text_color(rgb(muted))
                .child("Drop folders here to list them")
        });
        if (1..rows.len()).contains(&places) {
            let line = div()
                .debug_selector(|| "places-divider".to_string())
                .flex_none()
                .h(px(DIVIDER))
                .px_2()
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.0)).bg(rgb(border)));
            rows.insert(places, line.into_any_element());
        }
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
        let (panel, workspace) = (cx.entity().downgrade(), self.workspace.clone());
        div()
            .id(("places", id))
            .debug_selector(move || format!("places {id:?}"))
            // Its keys would take the field's while a name is typed.
            .when(!typing, |pane| pane.key_context(context::PLACES))
            .track_focus(&self.focus)
            .on_action(cx.listener(|panel, _: &actions::SelectPrevious, _, cx| {
                panel.move_cursor(-1, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::SelectNext, _, cx| {
                panel.move_cursor(1, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::GoToTop, _, cx| panel.put_cursor(0, cx)))
            .on_action(cx.listener(|panel, _: &actions::GoToBottom, _, cx| {
                panel.put_cursor(usize::MAX, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::Open, window, cx| {
                if let Some((_, place)) = panel.cursor(cx) {
                    panel.choose(place.path, window, cx);
                }
            }))
            .on_action(cx.listener(|panel, _: &actions::MoveUp, window, cx| {
                panel.move_under_cursor(false, window, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::MoveDown, window, cx| {
                panel.move_under_cursor(true, window, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::Rename, window, cx| {
                if let Some((_, place)) = panel.place_to_edit(window, cx) {
                    panel.rename(place, window, cx);
                }
            }))
            .on_action(
                cx.listener(|panel, _: &actions::ConfirmRename, window, cx| {
                    panel.finish_rename(true, window, cx);
                }),
            )
            .on_action(cx.listener(|panel, _: &actions::CancelRename, window, cx| {
                panel.finish_rename(false, window, cx);
            }))
            .on_action(cx.listener(|panel, _: &actions::ChangeIcon, window, cx| {
                if let Some((_, place)) = panel.place_to_edit(window, cx) {
                    panel.change_icon(place, window, cx);
                }
            }))
            .on_action(cx.listener(|panel, _: &actions::Remove, window, cx| {
                if let Some((_, place)) = panel.place_to_edit(window, cx) {
                    panel.edit(Edit::Remove(place), window, cx);
                }
            }))
            .on_action(cx.listener(|panel, _: &actions::Reset, window, cx| {
                panel.edit(Edit::Reset, window, cx);
            }))
            .relative()
            .size_full()
            .bg(rgb(theme.pane_background))
            .text_sm()
            .on_drag_move(cx.listener(Self::drag_moved::<Dragged>))
            .on_drag_move(cx.listener(Self::drag_moved::<ExternalPaths>))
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
