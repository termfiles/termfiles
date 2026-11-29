//! The dock's look: its skin, with the drop area gated on Shift, and the
//! controls in each panel's title bar.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Action, Anchor, AnyElement, AnyView, App, AppContext, Axis, Div, Entity, EntityId, IntoElement,
    SharedString, Stateful, Window, div, px, rgb,
};
use gpui_kit::base::{ElementExt as _, ResizeHandleContext};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockAreaRenderer, DockContext, DockSkin, DropIndicator, NodeId,
    PanelState, TabGroupContext, TabGroupRenderer,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, IconName, Sizable as _};

// The title-bar buttons are actions rather than click handlers because a
// panel has no handle on the workspace: only the workspace holds both the
// dock and the floating list.
use crate::actions::workspace::{
    ClosePanel, FloatPanel, NewFilesTab, NewTerminalTab, ToggleImmutableGroup,
};
use crate::settings::Theme;

use super::wide_drop::DropZones;

/// The drag session a dock reports for a drag it does not own — what a
/// floating panel's title bar drags. The dock numbers its own tab drags from 1.
pub(super) const HOST_DRAG_SESSION: u64 = 0;

/// Whether a group should paint its drop area at all.
///
/// Docking a floating panel asks for Shift, so its landing zone is only drawn
/// while Shift is held. A dock tab's own drag keeps its area either way.
pub(super) fn drop_indicator_visible(drag_session: u64, shift: bool) -> bool {
    drag_session != HOST_DRAG_SESSION || shift
}

/// The component skin with its drop area gated on Shift.
///
/// The drop area is painted inside the dock, so wrapping the renderer is the
/// only place the rule can go. Every other hook is passed straight through.
struct ShiftGatedSkin {
    zones: DropZones,
    inner: Rc<DockSkin>,
}

impl DockAreaRenderer for ShiftGatedSkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.inner.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let zones = self.zones.clone();
        self.inner
            .split_frame(node, axis, window, cx)
            .on_prepaint(move |bounds, _, _| zones.record(node, bounds))
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.inner.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.inner.render_split_handle(handle, window, cx)
    }

    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_dock(dock, content, window, cx)
    }

    fn build_placeholder(
        &self,
        state: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        self.inner.build_placeholder(state, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(ShiftGatedTabs {
            zones: self.zones.clone(),
            inner: self.inner.tab_group_renderer(),
        })
    }
}

/// One group's appearance, with the drop area the one hook that differs.
struct ShiftGatedTabs {
    zones: DropZones,
    inner: Rc<dyn TabGroupRenderer>,
}

impl TabGroupRenderer for ShiftGatedTabs {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let (zones, node) = (self.zones.clone(), group.node());
        self.inner
            .frame(group, window, cx)
            .on_prepaint(move |bounds, _, _| zones.record(node, bounds))
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.inner.content_frame(group, window, cx)
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_tab_bar(group, window, cx)
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_active_panel(panel, group, window, cx)
    }

    /// Read when the group paints, and a drag repaints on every move, so
    /// pressing or releasing Shift mid-drag shows on the next frame.
    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        // None over an immutable group, which takes no drop.
        if self.zones.wide_shown()
            || self.zones.locked_at(indicator.bounds().center()).is_some()
            || !drop_indicator_visible(indicator.drag_session_id(), window.modifiers().shift)
        {
            return None;
        }
        self.inner.render_drop_indicator(indicator, window, cx)
    }

    fn render_empty(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.inner.render_empty(group, window, cx)
    }
}

/// Build the app's dock: the component skin, with its drop area gated on Shift,
/// noting where its nodes are drawn in `zones` (see [`DropZones`]).
///
/// `DockSkin::dock_area` builds the area around its own renderer, leaving no
/// seam to wrap, so the area is built here instead.
pub(super) fn dock_area(
    id: impl Into<SharedString>,
    zones: &DropZones,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DockArea> {
    cx.new(|cx| {
        let inner = DockSkin::new(cx);
        let zones = zones.clone();
        DockArea::new(id, Some(1), window, cx)
            .with_renderer(Rc::new(ShiftGatedSkin { inner, zones }))
    })
}

/// A small control at the end of a panel's title bar: a × to close, a ⇱ to pop
/// the panel out.
///
/// Hand-rolled rather than the dock's own ×, which refuses to appear in a
/// dock's last tab group. The action is dispatched through `window`, not `cx`:
/// `App::dispatch_action` re-enters the window from inside this click and is
/// refused (it logs `window not found`), while the window form defers it.
fn title_button(
    panel: EntityId,
    glyph: &'static str,
    action: impl Action + Clone + 'static,
    theme: &Theme,
) -> impl IntoElement {
    let (hover_bg, hover_text) = (theme.button_hover_background, theme.button_hover_text);
    div()
        .id(format!("title-button-{glyph}-{panel:?}"))
        .debug_selector(move || format!("title-button-{glyph}"))
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(theme.button_text))
        .hover(move |style| style.bg(rgb(hover_bg)).text_color(rgb(hover_text)))
        .cursor_pointer()
        .child(glyph)
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(action.clone()), cx);
        })
}

fn title_controls() -> Div {
    div().flex().flex_row().items_center().gap(px(2.0))
}

/// A docked panel's title-bar controls: add a tab beside it, pop it out,
/// close; in an immutable group (`locked`, its node), only the lock that
/// makes it mutable again.
pub(super) fn docked_title_suffix(
    panel: EntityId,
    locked: Option<NodeId>,
    theme: &Theme,
) -> impl IntoElement {
    match locked {
        Some(node) => title_controls().child(lock_button(node, theme)),
        None => title_controls()
            .child(new_tab_button(panel))
            .child(title_button(panel, "⇱", FloatPanel(panel.into()), theme))
            .child(title_button(panel, "×", ClosePanel(panel.into()), theme)),
    }
}

/// The lock an immutable group's title bar shows: clicked, the group is
/// mutable again (see [`super::immutable`]).
fn lock_button(node: NodeId, theme: &Theme) -> impl IntoElement {
    let (hover_bg, hover_text) = (theme.button_hover_background, theme.button_hover_text);
    div()
        .id(SharedString::from(format!("title-lock-{node:?}")))
        .debug_selector(|| "title-lock".to_string())
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(theme.button_text))
        .hover(move |style| style.bg(rgb(hover_bg)).text_color(rgb(hover_text)))
        .cursor_pointer()
        .child(Icon::default().path("icons/lock.svg").xsmall())
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(ToggleImmutableGroup(node.into())), cx);
        })
}

/// The node of `panel`'s group, if that group is immutable: for its title
/// bar to show a lock.
pub(super) fn locked_group(
    workspace: &gpui::WeakEntity<super::workspace::Workspace>,
    panel: EntityId,
    cx: &App,
) -> Option<NodeId> {
    let workspace = workspace.upgrade()?;
    let workspace = workspace.read(cx);
    let node = workspace.group_of(gpui_kit::component::dock::PanelId::from(panel), cx)?;
    workspace.is_immutable(node).then_some(node)
}

/// A floating panel's title-bar controls: only a ×. It goes back into the dock
/// by Shift-dragging its title bar, which also says *where* it lands.
pub(super) fn floating_title_suffix(panel: EntityId, theme: &Theme) -> impl IntoElement {
    title_controls().child(title_button(panel, "×", ClosePanel(panel.into()), theme))
}

/// An empty group's title-bar controls: only the `+` to put a tab back in
/// it. It cannot be popped out or closed: it is what keeps the group. An
/// immutable one has only its lock.
pub(super) fn empty_title_suffix(
    panel: EntityId,
    locked: Option<NodeId>,
    theme: &Theme,
) -> impl IntoElement {
    match locked {
        Some(node) => title_controls().child(lock_button(node, theme)),
        None => title_controls().child(new_tab_button(panel)),
    }
}

/// The `+` that opens another panel as a tab in this panel's group.
fn new_tab_button(panel: EntityId) -> impl IntoElement {
    Button::new(format!("new-tab-{panel:?}"))
        .icon(IconName::Plus)
        .tooltip("New tab")
        .xsmall()
        .ghost()
        .debug_selector(|| "new-tab-button".to_string())
        // Under the button, like the dock's own ellipsis menu.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _window, _cx| {
            menu.item(PopupMenuItem::new("Terminal").action(Box::new(NewTerminalTab(panel.into()))))
                .item(PopupMenuItem::new("Files").action(Box::new(NewFilesTab(panel.into()))))
        })
}
