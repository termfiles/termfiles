//! What is along the top of a docked group: its tabs, or the one pane's
//! title, and the shown pane's buttons.
//!
//! The dock's own tab bar divides its tabs with lines, and leaves no say in
//! it. So termfiles draws the bar itself, and the dock keeps what a tab does
//! (showing a pane, moving it, taking a drop), through its
//! [`TabGroupContext`]. The shown tab is marked as a file pane marks a row:
//! filled, with a faint line around it, and has the × that closes it. The
//! others are only their names. After them comes the `+` that opens another.

use std::cell::Cell;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Context, Div, Empty, EntityId, IntoElement, MouseButton, Pixels,
    Point, Render, ScrollHandle, Stateful, Window, div, px, rgb, rgba,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    AnyDrag, BasePanelView, DragPanel, InsertTarget, PanelHandle, TabGroupContext, ToggleZoom,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, IconName, Sizable as _};

use crate::actions::workspace::{ClosePanel, NewFilesTab, NewTerminalTab};
use crate::settings::Theme;

use super::super::panel::Panel;
use super::shared::DockShared;

/// The height of the bar, and of a floating panel's title bar: a tab, with
/// [`INSET`] above and below.
pub const HEIGHT: f32 = 36.0;

/// From the bar's edge to what is in it, as a file pane insets its rows.
pub const INSET: f32 = 6.0;

/// From the bar's edge to the first letter, of a tab or of a title alone, so
/// that a title stays put as it becomes a tab.
pub const TEXT_INSET: f32 = INSET + BORDER + TAB_PADDING;

const TAB_HEIGHT: f32 = HEIGHT - 2.0 * INSET;
const TAB_PADDING: f32 = 9.0;
const TAB_RADIUS: f32 = 6.0;
const TAB_GAP: f32 = 4.0;
const BORDER: f32 = 1.0;

/// The strip that drags a pane with no bar (see [`grip`]), and the grip drawn
/// on it.
const GRIP_HEIGHT: f32 = 8.0;
const GRIP_WIDTH: f32 = 32.0;

/// The × in a tab, as far from the tab's end as from its top and bottom.
const CLOSE_SIZE: f32 = 16.0;
const CLOSE_INSET: f32 = (TAB_HEIGHT - CLOSE_SIZE) / 2.0 - BORDER;
const CLOSE_RADIUS: f32 = 4.0;
const CLOSE_GAP: f32 = 4.0;

/// The line that shows where a dragged tab would go, in the middle of the
/// gap before a tab.
const MARK: f32 = 2.0;

/// From the pointer to a dragged tab's card: past the pointer's arrow.
const PREVIEW_AT: Point<Pixels> = Point {
    x: px(10.0),
    y: px(18.0),
};

/// Whether `group` has no bar: `[theme.title] hide-alone` is on, and it shows
/// one pane. An empty group keeps its bar, whose `+` is what fills it, and so
/// does a collapsed one, which is nothing else.
pub fn hidden(group: &TabGroupContext, theme: &Theme, cx: &mut App) -> bool {
    alone(group, theme, cx).is_some()
}

/// The height the bar of a group with `tabs` tabs takes: none where `hidden`
/// leaves it out.
pub fn height_with(tabs: usize, theme: &Theme) -> f32 {
    if theme.title_hide_alone && tabs == 1 {
        0.0
    } else {
        HEIGHT
    }
}

/// The place among `group`'s panes of the one it shows with no bar.
fn alone(group: &TabGroupContext, theme: &Theme, cx: &mut App) -> Option<usize> {
    if !theme.title_hide_alone || group.is_collapsed() {
        return None;
    }
    let mut visible = (0..group.panels().len()).filter(|ix| group.panels()[*ix].visible(cx));
    let (only, None) = (visible.next()?, visible.next()) else {
        return None;
    };
    match Panel::of(group.panels()[only].view())? {
        Panel::Empty(_) => None,
        _ => Some(only),
    }
}

/// Whether `group` shows a combined tab, whose groups draw cards of their own.
pub fn shows_combined(group: &TabGroupContext) -> bool {
    { group.active_panel() }
        .and_then(|panel| Panel::of(panel.view()))
        .is_some_and(|panel| matches!(panel, Panel::Combined(_)))
}

/// Along the top of a group with no bar, a strip that drags its pane as its
/// title would. A grip shows on it under the pointer; the rest of the time
/// it is not seen, and the pane under it takes no click there.
pub fn grip(
    group: &TabGroupContext,
    in_combined: bool,
    theme: &Theme,
    cx: &mut App,
) -> Option<AnyElement> {
    // Along the top of a combined tab are the grips of the groups in it.
    if shows_combined(group) {
        return None;
    }
    let ix = alone(group, theme, cx)?;
    let mark = theme.files_border;
    let strip = div()
        .id("pane-grip")
        .debug_selector(|| "pane-grip".to_string())
        .group("pane-grip")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(GRIP_HEIGHT))
        .flex()
        .justify_center()
        .items_center()
        .cursor_grab()
        // Kept from the pane under it, which would take it as its own too:
        // a terminal would select text as the pane is dragged. Not by
        // occluding the pane, which would keep a drop here from the dock.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w(px(GRIP_WIDTH))
                .h(px(MARK * 2.0))
                .rounded_full()
                .bg(rgb(mark))
                .invisible()
                .group_hover("pane-grip", |grip| grip.visible()),
        );
    Some(draggable(strip, group, ix, in_combined, theme, cx).into_any_element())
}

/// What the window says of a group as its bar is drawn.
#[derive(Clone, Copy)]
pub struct Now<'a> {
    /// Told of a tab dropped here from another dock.
    pub shared: &'a DockShared,
    /// The group is in a combined tab (see [`draggable`]).
    pub in_combined: bool,
    /// Tabs can be opened and closed in it: it is not immutable.
    pub mutable: bool,
    /// The drag under way would not land among its tabs, though it is over
    /// them (see [`super::wide_drop`]), or is of the combined tab it is in.
    pub elsewhere: bool,
}

/// One group's bar, and what it keeps from one drawing to the next.
#[derive(Default)]
pub struct TabStrip {
    scroll: ScrollHandle,
    /// The tab last shown: another is scrolled into view.
    shown: Cell<Option<usize>>,
}

impl TabStrip {
    pub fn render(
        &self,
        group: &TabGroupContext,
        now: Now,
        theme: &Theme,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let visible: Vec<usize> = (0..group.panels().len())
            .filter(|ix| group.panels()[*ix].visible(cx))
            .collect();
        let names = match visible.as_slice() {
            [] => return Empty.into_any_element(),
            [only] => title(group, *only, now, theme, window, cx).into_any_element(),
            many => self
                .tabs(group, many, now, theme, window, cx)
                .into_any_element(),
        };
        let suffix = group
            .active_panel()
            .and_then(PanelHandle::of)
            .and_then(|panel| panel.title_suffix(window, cx));
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(HEIGHT))
            .pr(px(INSET))
            .gap(px(TAB_GAP))
            .text_sm()
            .child(names)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .children(suffix)
                    .children(group.is_zoomed().then(|| zoom_out(group)))
                    .child(group_menu(group)),
            )
            .into_any_element()
    }

    fn tabs(
        &self,
        group: &TabGroupContext,
        visible: &[usize],
        now: Now,
        theme: &Theme,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let shown = group.active_panel().map(|panel| panel.panel_id(cx));
        let shown = visible
            .iter()
            .position(|ix| Some(group.panels()[*ix].panel_id(cx)) == shown);
        let before = self.shown.replace(shown);
        if before != shown
            && let Some(shown) = shown
        {
            self.scroll.scroll_to_item(shown);
            if before.is_none() {
                // gpui-pre 0.3.9 learns that the strip scrolls only as it
                // first draws it, and lets go of what it was to scroll to:
                // ask again once it has.
                let scroll = self.scroll.clone();
                window.defer(cx, move |window, _| {
                    scroll.scroll_to_item(shown);
                    window.refresh();
                });
            }
        }
        let tabs: Vec<_> = visible
            .iter()
            .enumerate()
            .map(|(place, ix)| {
                let tab = tab(group, *ix, Some(place) == shown, now, theme, window, cx);
                takes_tabs(tab, group, Some(*ix), now, theme, window)
            })
            .collect();
        let opens = now
            .mutable
            .then(|| takes_new_tab(group.active_panel()?, theme))
            .flatten();
        let strip = div()
            .id("tabs")
            .flex()
            .flex_row()
            .items_center()
            .min_w_0()
            .h_full()
            .pl(px(INSET))
            .gap(px(TAB_GAP))
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            .children(tabs);
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(TAB_GAP))
            .child(strip)
            .child(takes_tabs(
                after_tabs(opens),
                group,
                None,
                now,
                theme,
                window,
            ))
    }
}

/// The title of a group's one pane, where its tab's name would be, with its ×
/// beside it as in a tab, and the `+` after it. The whole of the bar's free part drags it, as a tab
/// does.
fn title(
    group: &TabGroupContext,
    ix: usize,
    now: Now,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let title = div()
        .id("title")
        .flex()
        .items_center()
        .min_w_0()
        .h_full()
        .pl(px(TEXT_INSET))
        .text_color(rgb(theme.title_text))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(name(&group.panels()[ix], window, cx)),
        );
    let rest = div()
        .id("title-rest")
        .debug_selector(|| "title-rest".to_string())
        .flex_1()
        .h_full();
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .min_w_0()
        .h_full()
        .gap(px(CLOSE_GAP))
        .child(draggable(title, group, ix, now.in_combined, theme, cx))
        .children(
            now.mutable
                .then(|| closable(&group.panels()[ix]))
                .flatten()
                .map(|panel| close_button(panel, theme)),
        )
        .children(
            now.mutable
                .then(|| takes_new_tab(&group.panels()[ix], theme))
                .flatten()
                .map(|panel| div().ml(px(TAB_GAP)).child(new_tab_button(panel))),
        )
        .child(draggable(rest, group, ix, now.in_combined, theme, cx))
}

fn tab(
    group: &TabGroupContext,
    ix: usize,
    shown: bool,
    now: Now,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (hover, hover_text) = (theme.files_selection, theme.title_text);
    let panel = &group.panels()[ix];
    let close = now.mutable.then(|| closable(panel)).flatten();
    // The name drags the tab, and not the ×, which a pointer that moves a
    // little as it clicks would drag instead.
    let name = div()
        .id("name")
        .flex()
        .items_center()
        .h_full()
        .pl(px(TAB_PADDING))
        .pr(px(if close.is_some() {
            CLOSE_GAP
        } else {
            TAB_PADDING
        }))
        .child(name(panel, window, cx));
    let name = draggable(name, group, ix, now.in_combined, theme, cx);
    div()
        .id(("tab", ix))
        .debug_selector(move || format!("tab-{ix}"))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(px(TAB_HEIGHT))
        .rounded(px(TAB_RADIUS))
        .border(px(BORDER))
        .whitespace_nowrap()
        .map(|tab| {
            if shown {
                tab.bg(rgb(theme.files_selection))
                    .border_color(rgb(theme.files_border))
                    .text_color(rgb(theme.title_text))
            } else {
                // The line is there unseen, so that a tab keeps its size as
                // it comes to be shown.
                tab.border_color(gpui::transparent_black())
                    .text_color(rgb(theme.files_text_muted))
                    .hover(move |tab| tab.bg(rgba(hover << 8 | 0x99)).text_color(rgb(hover_text)))
            }
        })
        .child(name)
        .children(close.map(|panel| {
            // Only the shown tab has a ×. The others keep its room, so that
            // no tab moves as another is shown: the × of one would come
            // under a pointer clicking twice.
            let room = div().flex_none().size(px(CLOSE_SIZE)).mr(px(CLOSE_INSET));
            if shown {
                room.child(close_button(panel, theme))
            } else {
                room
            }
        }))
        .on_click({
            let group = group.clone();
            move |_, window, cx| group.select_tab(ix, window, cx)
        })
}

/// The pane that the `+` of a group showing `panel` opens another beside;
/// `None` where there is no `+`, by `[theme.title] new-tab-button`. An empty
/// group always has it: there is no other pane there to open one from.
fn takes_new_tab(panel: &Arc<dyn BasePanelView>, theme: &Theme) -> Option<EntityId> {
    let panel = Panel::of(panel.view())?;
    let shown = theme.title_new_tab_button || matches!(panel, Panel::Empty(_));
    shown.then(|| panel.id())
}

/// The `+` that opens another pane as a tab in `panel`'s group.
fn new_tab_button(panel: EntityId) -> impl IntoElement + use<> {
    Button::new("new-tab")
        .icon(IconName::Plus)
        .tooltip("New tab")
        .xsmall()
        .ghost()
        .debug_selector(|| "new-tab-button".to_string())
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            menu.item(PopupMenuItem::new("Terminal").action(Box::new(NewTerminalTab(panel.into()))))
                .item(PopupMenuItem::new("Files").action(Box::new(NewFilesTab(panel.into()))))
        })
}

/// `panel`'s id, if it is one to close: an empty group's is what keeps the
/// group.
fn closable(panel: &Arc<dyn BasePanelView>) -> Option<EntityId> {
    match Panel::of(panel.view())? {
        Panel::Empty(_) => None,
        panel => Some(panel.id()),
    }
}

/// The × of the shown pane, in its tab or beside its title.
fn close_button(panel: EntityId, theme: &Theme) -> impl IntoElement + use<> {
    let (hover, hover_text) = (theme.files_border, theme.button_hover_text);
    div()
        .id("title-close")
        .debug_selector(|| "title-close".to_string())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(CLOSE_SIZE))
        .rounded(px(CLOSE_RADIUS))
        .text_color(rgb(theme.files_text_muted))
        .hover(move |button| button.bg(rgb(hover)).text_color(rgb(hover_text)))
        .child(Icon::default().path("icons/x.svg").xsmall())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(ClosePanel(panel.into())), cx);
        })
}

/// The bar's free part, past the last tab, with the `+` that opens another
/// beside the pane `opens` at its start. A tab dropped here goes last. It is
/// not scrolled with the tabs: both are there however many those are.
fn after_tabs(opens: Option<EntityId>) -> Stateful<Div> {
    div()
        .id("after-tabs")
        .debug_selector(|| "after-tabs".to_string())
        .relative()
        .h(px(TAB_HEIGHT))
        .flex()
        .items_center()
        .flex_grow_1()
        .flex_shrink_0()
        .min_w(px(2.0 * TAB_HEIGHT))
        .children(opens.map(new_tab_button))
}

fn name(panel: &Arc<dyn BasePanelView>, window: &mut Window, cx: &mut App) -> AnyElement {
    match PanelHandle::of(panel) {
        Some(panel) => panel.title(window, cx),
        None => panel.panel_name(cx).into_any_element(),
    }
}

/// Have `element` drag the pane at `ix` out of `group`, where the dock lets
/// it go: not the last pane of the last group, but in a combined tab, which goes
/// once empty.
fn draggable(
    element: Stateful<Div>,
    group: &TabGroupContext,
    ix: usize,
    in_combined: bool,
    theme: &Theme,
    cx: &App,
) -> Stateful<Div> {
    let drag = (group.is_draggable() || in_combined)
        .then(|| group.drag_panel(ix, cx))
        .flatten();
    let Some(drag) = drag else {
        return element;
    };
    let (panel, theme) = (group.panels()[ix].clone(), theme.clone());
    element.on_drag(drag, move |drag, begun, _, cx| {
        cx.stop_propagation();
        drag.set_drag_offset(begun);
        cx.new(|_| TabPreview {
            panel: panel.clone(),
            theme: theme.clone(),
            begun,
        })
    })
}

/// Have `element` take a dragged tab, and a floating pane dragged with
/// Shift, into `group`: before the tab at `ix`, which `element` is, or last.
/// A line before it says so, unless the drag would land [`elsewhere`](Now::elsewhere).
fn takes_tabs(
    element: Stateful<Div>,
    group: &TabGroupContext,
    ix: Option<usize>,
    now: Now,
    theme: &Theme,
    window: &Window,
) -> Stateful<Div> {
    const UNDER_DRAG: &str = "takes-tabs";
    if !group.is_droppable() {
        return element;
    }
    let accent = rgb(theme.accent);
    let shift = window.modifiers().shift;
    let mark = div()
        .absolute()
        .top_0()
        .bottom_0()
        // From inside the tab's line.
        .left(px(
            -(TAB_GAP + MARK) / 2.0 - if ix.is_some() { BORDER } else { 0.0 }
        ))
        .w(px(MARK))
        .rounded(px(MARK / 2.0))
        // Without a group of its own, gpui-pre 0.3.9 gives it no hitbox, and
        // then no style of a drag's either.
        .group("tab-mark")
        .group_drag_over::<DragPanel>(UNDER_DRAG, move |mark| mark.bg(accent))
        .when(shift, |mark| {
            mark.group_drag_over::<AnyDrag>(UNDER_DRAG, move |mark| mark.bg(accent))
        });
    element
        .group(UNDER_DRAG)
        .children((!now.elsewhere).then_some(mark))
        .on_drop({
            let (group, shared) = (group.clone(), now.shared.clone());
            move |drag: &DragPanel, window, cx| {
                if shared.is_crossing(group.node()) {
                    let target = InsertTarget::Tabs {
                        node: group.node(),
                        ix,
                        activate: ix.is_some(),
                    };
                    return shared.land(drag.panel(), target);
                }
                // Past the last tab, one of the group's own goes last, and
                // one from elsewhere is added without being shown.
                let to = ix
                    .or_else(|| (drag.source() == group.node()).then(|| group.panels().len() - 1));
                group.drop_panel(drag.clone(), to, ix.is_some(), window, cx);
            }
        })
        .on_drop({
            let group = group.clone();
            move |item: &AnyDrag, window, cx| group.drop_item(item.clone(), None, window, cx)
        })
}

/// The way out of a zoomed group.
fn zoom_out(group: &TabGroupContext) -> impl IntoElement + use<> {
    let group = group.clone();
    Button::new("zoom-out")
        .icon(IconName::Minimize)
        .xsmall()
        .ghost()
        .tab_stop(false)
        .tooltip_with_action("Zoom Out", &ToggleZoom, None)
        .on_click(move |_, window, cx| group.toggle_zoom(window, cx))
}

/// The menu at the bar's end.
fn group_menu(group: &TabGroupContext) -> impl IntoElement + use<> {
    let zoom = if group.is_zoomed() {
        "Zoom Out"
    } else {
        "Zoom In"
    };
    Button::new("menu")
        .icon(IconName::Ellipsis)
        .xsmall()
        .ghost()
        .tab_stop(false)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            menu.menu(zoom, Box::new(ToggleZoom))
        })
}

/// A dragged pane's name, on a card by the pointer: wherever it was picked up,
/// and below and right, clear of the line that shows where it would go.
struct TabPreview {
    panel: Arc<dyn BasePanelView>,
    theme: Theme,
    /// Where in what it was picked up by the drag began.
    begun: Point<Pixels>,
}

impl Render for TabPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TAB_HEIGHT))
            .px(px(TAB_PADDING))
            .rounded(px(TAB_RADIUS))
            .border(px(BORDER))
            .border_color(rgb(self.theme.files_border))
            .bg(rgb(self.theme.files_selection))
            .text_sm()
            .text_color(rgb(self.theme.title_text))
            .whitespace_nowrap()
            .shadow_md()
            .debug_selector(|| "tab-preview".to_string())
            .child(name(&self.panel, window, cx));
        // Within a box of its own: gpui places the view's root element itself,
        // applying no offset on it.
        let at = self.begun + PREVIEW_AT;
        div().child(div().relative().left(at.x).top(at.y).flex().child(card))
    }
}
