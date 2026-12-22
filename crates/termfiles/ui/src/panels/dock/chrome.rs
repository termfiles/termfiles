//! The dock's look: its skin, with the drop area gated on Shift, and the
//! controls in each panel's title bar.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Action, AnyElement, AnyView, App, AppContext, Axis, Bounds, Div, Entity, EntityId, IntoElement,
    SharedString, Stateful, Window, div, px, rgb, rgba,
};
use gpui_kit::base::{ElementExt as _, ResizeHandleContext};
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockAreaRenderer, DockContext, DockSkin, DropIndicator, NodeId,
    PanelState, TabGroupContext, TabGroupRenderer,
};
use gpui_kit::component::{Icon, Sizable as _};

// The title-bar buttons are actions rather than click handlers because a
// panel has no handle on the workspace: only the workspace holds both the
// dock and the floating list.
use crate::actions::workspace::{ClosePanel, FloatPanel, ToggleImmutableGroup};
use crate::settings::Theme;

use super::super::editing::{CONTROLS_PRIORITY, edit_controls};
use super::super::pane_cards::pane_card;
use super::shared::DockShared;
use super::tab_bar::{self, Now, TabStrip};

/// The drag session a dock reports for a drag it does not own — what a
/// floating panel's title bar drags. The dock numbers its own tab drags from 1.
pub const HOST_DRAG_SESSION: u64 = 0;

/// Whether a group should paint its drop area at all.
///
/// Docking a floating panel asks for Shift, so its landing zone is only drawn
/// while Shift is held. A dock tab's own drag keeps its area either way.
pub fn drop_indicator_visible(drag_session: u64, shift: bool) -> bool {
    drag_session != HOST_DRAG_SESSION || shift
}

/// The component skin with its drop area gated on Shift.
///
/// The drop area is painted inside the dock, so wrapping the renderer is the
/// only place the rule can go. Every other hook is passed straight through.
struct ShiftGatedSkin {
    shared: DockShared,
    /// Whether it is a combined tab's dock, which may be left empty: the tab
    /// then goes.
    in_combined: bool,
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
        let shared = self.shared.clone();
        self.inner
            .split_frame(node, axis, window, cx)
            .bg(gpui::transparent_black())
            .on_prepaint(move |bounds, _, _| shared.record(node, bounds))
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
        // Off, the gap between the cards already tells the groups apart, so the
        // handle draws nothing: the same 1px band the dock's hairline fills,
        // still dragged by (base owns the hit area and the cursor).
        if crate::settings::get(cx).theme.pane_divider {
            return self.inner.render_split_handle(handle, window, cx);
        }
        let band = div().flex_none();
        Some(
            match handle.axis() {
                Axis::Horizontal => band.w(px(1.0)).h_full(),
                _ => band.h(px(1.0)).w_full(),
            }
            .into_any_element(),
        )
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
            shared: self.shared.clone(),
            in_combined: self.in_combined,
            inner: self.inner.tab_group_renderer(),
            strip: TabStrip::default(),
            takes_drops: Cell::default(),
        })
    }
}

/// One group's appearance: a card, with termfiles' own bar along its top.
struct ShiftGatedTabs {
    shared: DockShared,
    /// As [`ShiftGatedSkin::in_combined`].
    in_combined: bool,
    inner: Rc<dyn TabGroupRenderer>,
    strip: TabStrip,
    /// The group, as of the last frame, if its pane shows where a drop would go.
    takes_drops: Cell<Option<NodeId>>,
}

impl TabGroupRenderer for ShiftGatedTabs {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let (shared, node) = (self.shared.clone(), group.node());
        let theme = crate::settings::get(cx).theme.clone();
        let (backdrop, radius, gap) = (theme.pane_gap, theme.pane_radius, px(theme.card_gap()));
        let collapsed = group.is_collapsed();
        let bare = tab_bar::hidden(group, &theme, cx);
        let grip = tab_bar::grip(group, self.in_combined, &theme, cx);
        // The groups of a combined tab are islands of their own, each with its
        // margin: the group round them is none, and only its tab bar is one.
        let combined = tab_bar::shows_combined(group);
        let gap = if combined { px(0.0) } else { gap };
        // A drop over a combined tab goes to the group in it that is under the
        // pointer.
        let takes_drops = !combined && self.shared.takes_drag(node);
        self.takes_drops.set(takes_drops.then_some(node));
        self.shared.show_drop(node, None);
        // Along the bottom while the bar is shown, the bar's height too,
        // under the card (see `super::super::bar::room`).
        let below = gap + self.shared.room_under(node);
        // Over the whole card, and over its corner notches.
        let over_card = |element: AnyElement| {
            gpui::deferred(
                div()
                    .absolute()
                    .top(gap)
                    .left(gap)
                    .right(gap)
                    .bottom(below)
                    .child(element),
            )
            .with_priority(CONTROLS_PRIORITY)
        };
        // The group is the island's margin: transparent (the dock paints
        // its own black here by default), so the window's background shows
        // all round the island. The island itself is the tab bar above and
        // the content below, each filled and rounded at its end.
        self.inner
            .frame(group, window, cx)
            .bg(gpui::transparent_black())
            .p(gap)
            .pb(below)
            // The island's lower corners, over what the panel painted into
            // them. Deferred, to paint after the whole group: a wrapper round
            // the panel would change how it is laid out.
            .when(!collapsed && !combined, |frame| {
                frame.child(gpui::deferred(
                    div()
                        .absolute()
                        .top(gap)
                        .left(gap)
                        .right(gap)
                        .bottom(below)
                        .child(corner_notches(bare, true, radius, backdrop))
                        .children(grip),
                ))
            })
            // While the window is being edited, the group's controls, and
            // while a pane's feeds or attachments are shown, its card (see
            // `super::super::editing` and `super::super::pane_cards`).
            .when_some(self.shared.editing(node), |frame, edit| {
                frame.child(over_card(
                    edit_controls(node, &edit, &theme).into_any_element(),
                ))
            })
            .when_some(self.shared.pane_card(node), |frame, card| {
                frame.child(over_card(pane_card(&card, &theme).into_any_element()))
            })
            // gpui reports the origin inside the padding but the size of the
            // whole frame: the zone is the frame itself.
            .on_prepaint(move |bounds, _, _| {
                let origin = bounds.origin - gpui::point(gap, gap);
                shared.record(node, Bounds::new(origin, bounds.size))
            })
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let theme = crate::settings::get(cx).theme.clone();
        let (fill, radius) = (rgb(theme.pane_background), theme.pane_radius);
        let bare = tab_bar::hidden(group, &theme, cx);
        if tab_bar::shows_combined(group) {
            return { self.inner.content_frame(group, window, cx) }
                .pt_0()
                .bg(gpui::transparent_black());
        }
        // The card's lower half. A collapsed group has no content, and its
        // tab bar rounds the card alone (below).
        self.inner
            .content_frame(group, window, cx)
            // The dock pads what is under its own tabs.
            .pt_0()
            .bg(fill)
            .rounded_b(px(radius))
            .when(bare, |frame| frame.rounded_t(px(radius)))
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let theme = crate::settings::get(cx).theme.clone();
        if tab_bar::hidden(group, &theme, cx) {
            return gpui::Empty.into_any_element();
        }
        let (fill, backdrop, radius) = (
            rgb(theme.title_background),
            theme.pane_gap,
            theme.pane_radius,
        );
        let now = Now {
            shared: &self.shared,
            in_combined: self.in_combined,
            mutable: !self.shared.is_locked(group.node()),
            elsewhere: self.shared.wide_shown() || !self.shared.takes_drag(group.node()),
        };
        let bar = self.strip.render(group, now, &theme, window, cx);
        // Alone, it is rounded all round.
        let combined = tab_bar::shows_combined(group);
        let collapsed = group.is_collapsed() || combined;
        // The card's upper half, rounded and clipped.
        div()
            .when(combined, |bar| bar.m(px(theme.card_gap())).mb_0())
            .relative()
            .flex_none()
            .overflow_hidden()
            .bg(fill)
            .rounded_t(px(radius))
            .when(collapsed, |bar| bar.rounded_b(px(radius)))
            .child(bar)
            .child(corner_notches(true, collapsed, radius, backdrop))
            .into_any_element()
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
        let node = self.takes_drops.get()?;
        if self.shared.wide_shown()
            || self.shared.locked_at(indicator.bounds().center()).is_some()
            || !drop_indicator_visible(indicator.drag_session_id(), window.modifiers().shift)
        {
            return None;
        }
        if indicator.drag_session_id() != HOST_DRAG_SESSION {
            let shown = (indicator.bounds(), indicator.placement());
            self.shared.show_drop(node, Some(shown));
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

/// The frame a text field is drawn in, in the theme's colors (the kit's own
/// look for the field is its light one): a faint wash of the text color,
/// which lifts it off what is behind, ringed in the directory color while
/// it has focus. Its text takes the color around it.
pub fn field_frame(theme: &Theme, focused: bool) -> Div {
    let ring = if focused {
        theme.files_directory
    } else {
        theme.files_border
    };
    div()
        .h(px(28.0))
        .flex()
        .items_center()
        .rounded(px(8.0))
        .bg(rgba(theme.files_text << 8 | 0x0f))
        .border_1()
        .border_color(rgb(ring))
        .text_color(rgb(theme.files_text))
}

/// Build the app's dock: the component skin, with its drop area gated on Shift,
/// noting where its nodes are drawn in `shared` (see [`DockShared`]).
///
/// `DockSkin::dock_area` builds the area around its own renderer, leaving no
/// seam to wrap, so the area is built here instead.
pub fn dock_area(
    id: impl Into<SharedString>,
    shared: &DockShared,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DockArea> {
    skinned(id.into(), shared, false, window, cx)
}

/// The dock of a combined tab, as [`dock_area`] builds the window's.
pub fn combined_dock(shared: &DockShared, window: &mut Window, cx: &mut App) -> Entity<DockArea> {
    skinned("combined".into(), shared, true, window, cx)
}

fn skinned(
    id: SharedString,
    shared: &DockShared,
    in_combined: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DockArea> {
    cx.new(|cx| {
        let skin = ShiftGatedSkin {
            inner: DockSkin::new(cx),
            shared: shared.clone(),
            in_combined,
        };
        DockArea::new(id, Some(1), window, cx).with_renderer(Rc::new(skin))
    })
}

/// A small button at the end of a panel's title bar, dispatching `action`.
/// `name` tells it from the bar's others.
///
/// Hand-rolled rather than the dock's own ×, which refuses to appear in a
/// dock's last tab group. The action is dispatched through `window`, not `cx`:
/// `App::dispatch_action` re-enters the window from inside this click and is
/// refused (it logs `window not found`), while the window form defers it.
fn title_button(
    name: &'static str,
    icon: &'static str,
    action: impl Action + Clone + 'static,
    theme: &Theme,
) -> impl IntoElement {
    let (hover_bg, hover_text) = (theme.button_hover_background, theme.button_hover_text);
    div()
        .id(name)
        .debug_selector(move || name.to_string())
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .text_color(rgb(theme.button_text))
        .hover(move |style| style.bg(rgb(hover_bg)).text_color(rgb(hover_text)))
        .cursor_pointer()
        .child(Icon::default().path(icon).xsmall())
        .on_click(move |_event, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(action.clone()), cx);
        })
}

fn title_controls() -> Div {
    div().flex().flex_row().items_center().gap(px(2.0))
}

/// A docked panel's title-bar controls: pop it out;
/// in an immutable group (`locked`, its node), only the lock that makes it
/// mutable again. Its × is in its tab, and the `+` after the tabs (see [`super::tab_bar`]).
pub fn docked_title_suffix(
    panel: EntityId,
    locked: Option<NodeId>,
    theme: &Theme,
) -> impl IntoElement {
    match locked {
        Some(node) => title_controls().child(lock_button(node, theme)),
        None => title_controls().child(title_button(
            "title-float",
            "icons/square-arrow-out-up-right.svg",
            FloatPanel(panel.into()),
            theme,
        )),
    }
}

/// The lock an immutable group's title bar shows: clicked, the group is
/// mutable again (see [`super::super::immutable`]).
fn lock_button(node: NodeId, theme: &Theme) -> impl IntoElement {
    title_button(
        "title-lock",
        "icons/lock.svg",
        ToggleImmutableGroup(node.into()),
        theme,
    )
}

/// The node of the group whose lock `panel`'s group is under, if it is under one: for its title
/// bar to show a lock.
pub fn locked_group(
    workspace: &gpui::WeakEntity<super::super::workspace::Workspace>,
    panel: EntityId,
    cx: &App,
) -> Option<NodeId> {
    let workspace = workspace.upgrade()?;
    let workspace = workspace.read(cx);
    let node = workspace.group_of(gpui_kit::component::dock::PanelId::from(panel), cx)?;
    workspace.locked_by(node, cx)
}

/// A floating panel's title-bar controls: only a ×. It goes back into the dock
/// by Shift-dragging its title bar, which also says *where* it lands.
pub fn floating_title_suffix(panel: EntityId, theme: &Theme) -> impl IntoElement {
    title_controls().child(title_button(
        "title-close",
        "icons/x.svg",
        ClosePanel(panel.into()),
        theme,
    ))
}

/// An empty group's title-bar controls: none, or its lock if it is immutable.
/// It cannot be popped out or closed: it is what keeps the group.
pub fn empty_title_suffix(locked: Option<NodeId>, theme: &Theme) -> Option<impl IntoElement> {
    locked.map(|node| title_controls().child(lock_button(node, theme)))
}

/// Fills the corners of the card (the parent, which must be `relative`) that
/// its rounded shape leaves out, in the `backdrop` color, so whatever a child
/// painted square into them is covered.
///
/// gpui clips children to a rectangle, never to a corner radius, so a
/// rounded frame does not round what is inside it (gpui-kit's own
/// `RoundedFrameCover` does the same, for scroll viewports). Painted last in
/// the card, over its children, on its `top` and/or `bottom` corners.
fn corner_notches(top: bool, bottom: bool, radius: f32, backdrop: u32) -> impl IntoElement {
    let color: gpui::Hsla = rgb(backdrop).into();
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let radius = px(radius);
            // The corner, and the way to the card's inside from it.
            let corners = [
                (top, bounds.origin, 1.0, 1.0),
                (top, bounds.top_right(), -1.0, 1.0),
                (bottom, bounds.bottom_right(), -1.0, -1.0),
                (bottom, bounds.bottom_left(), 1.0, -1.0),
            ];
            for (shown, corner, x_dir, y_dir) in corners {
                if !shown {
                    continue;
                }
                // The square of side `radius` at the corner, less the quarter
                // disc the card's rounded corner keeps.
                let mut path = gpui::PathBuilder::fill();
                path.move_to(corner);
                path.line_to(gpui::point(corner.x + radius * x_dir, corner.y));
                path.arc_to(
                    gpui::point(radius, radius),
                    px(0.0),
                    false,
                    x_dir * y_dir < 0.0,
                    gpui::point(corner.x, corner.y + radius * y_dir),
                );
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .size_full()
}
