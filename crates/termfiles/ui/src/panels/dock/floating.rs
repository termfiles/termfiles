//! Panels lifted out of the dock to float over it, and put back: a
//! floating panel's frame and title bar, dragged by the title bar, and
//! docked again by a Shift-release over a group.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Context, DragMoveEvent, Empty, EntityId, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Window, div, px, rgb,
};
use gpui_kit::component::dock::{AnyDrag, BasePanelView, PanelId};

use super::super::pane_cards::{PaneCard, pane_card};
use super::super::panel::Panel;
use super::super::workspace::Workspace;
use super::chrome::floating_title_suffix;
use super::tab_bar;
use super::{DropLanding, remove_from_dock};

/// A panel lifted out of the dock, drawn over the layout instead.
///
/// `handle` is the very handle the dock held, so the panel goes back in exactly
/// as it came out — no downcast to its concrete type, and an open terminal does
/// not restart. While afloat this list is the only owner that keeps it alive.
pub struct FloatingPanel {
    pub handle: Arc<dyn BasePanelView>,
    /// Where the top-left corner sits, in window coordinates.
    pub origin: gpui::Point<Pixels>,
    /// Where its title bar was grabbed; `None` between drags. Only the panel
    /// whose title bar was grabbed has one, which is what tells its drag
    /// moves apart from any other panel's.
    pub grab: Option<Grab>,
}

/// A floating panel's title bar, held by the pointer.
#[derive(Clone, Copy)]
pub struct Grab {
    /// How far the pointer was from the panel's corner when it was grabbed.
    pub offset: gpui::Point<Pixels>,
    /// Where the corner was then, for a drag cancelled with Esc to put it back.
    pub from: gpui::Point<Pixels>,
}

impl FloatingPanel {
    pub fn id(&self) -> EntityId {
        self.handle.view().entity_id()
    }
}

/// What a floating panel's title bar drags, so the dock will take it back.
///
/// It travels through the dock's host-owned drag channel (wrapped in
/// [`AnyDrag`]), and the dock answers with `DockEvent::DragDrop` on release.
#[derive(Clone)]
pub struct FloatingDrag {
    pub panel: EntityId,
}

impl Workspace {
    pub fn floating_index(&self, panel: EntityId) -> Option<usize> {
        self.floating
            .iter()
            .position(|floating| floating.id() == panel)
    }

    fn floating_panel_mut(&mut self, panel: EntityId) -> Option<&mut FloatingPanel> {
        self.floating
            .iter_mut()
            .find(|floating| floating.id() == panel)
    }

    /// Lift a panel out of the dock so it floats over the rest.
    ///
    /// The dock's layout event this fires is only queued, so the panel is in
    /// `floating` by the time [`Self::on_dock_event`] decides whether the
    /// window is empty. The origin is staggered so a second panel does not land
    /// exactly on the first.
    pub fn float_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.floating_index(panel).is_some() {
            return;
        }
        if self.in_immutable(PanelId::from(panel), cx) {
            self.refuse_immutable(cx);
            return;
        }
        self.hold_group(PanelId::from(panel), window, cx);
        let Some(handle) = { self.dock_of_panel(PanelId::from(panel), cx) }
            .and_then(|dock| dock.update(cx, |dock, cx| remove_from_dock(dock, panel, window, cx)))
        else {
            return;
        };
        let step = px(24.0) * self.floating.len() as f32;
        self.floating.push(FloatingPanel {
            handle,
            origin: gpui::Point::new(px(64.0) + step, px(64.0) + step),
            grab: None,
        });
        cx.notify();
    }

    /// Put a floating panel back into the dock, where the drop landed.
    pub fn dock_panel(
        &mut self,
        panel: EntityId,
        landing: DropLanding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.floating_index(panel) else {
            return;
        };
        // A combined tab does not go into itself.
        if self.is_around(panel, landing.node, cx) {
            return;
        }
        let handle = self.floating.remove(ix).handle;
        self.insert_docked(handle, Some(landing), window, cx);
        cx.notify();
    }
}

/// One floating panel: a frame at the stored origin, layered over the dock so
/// the panels underneath keep their sizes.
///
/// Its title bar is the drag handle. The panel follows the pointer while it
/// moves; a Shift-release over one of the dock's groups docks it there (see
/// [`Workspace::on_dock_event`]), and any other release leaves it where it was
/// put. The listeners find the panel by id, not by its place in the list, so a
/// panel closed or docked in between can never steer another one.
///
/// `card` is the one over it while cards are shown, if it is concerned.
///
/// `use<>` because the element borrows nothing from `cx`; without it the
/// result would capture `cx`'s lifetime and could not be collected.
pub fn floating_panel(
    floating: &FloatingPanel,
    card: Option<&PaneCard>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let id = floating.id();
    let view = floating.handle.view();
    let title = Panel::of(view.clone())
        .map(|panel| panel.floating_title(cx))
        .unwrap_or_default();
    let theme = crate::settings::get(cx).theme.clone();
    div()
        .id(("floating-floating", id))
        .absolute()
        .left(floating.origin.x)
        .top(floating.origin.y)
        .w(px(720.0))
        .h(px(480.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(theme.pane_radius))
        .border_1()
        .border_color(rgb(theme.pane_border))
        .bg(rgb(theme.pane_background))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::rgba(0x00000080).into(),
            offset: gpui::point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(
            div()
                .id(("floating-title", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(px(tab_bar::HEIGHT))
                .pl(px(tab_bar::TEXT_INSET))
                .pr(px(tab_bar::INSET))
                .bg(rgb(theme.title_background))
                .cursor_move()
                .debug_selector(|| "floating-title".to_string())
                // It has to be an `AnyDrag`, not the bare struct: the dock's
                // drag handlers gate on the dragged value's type and skip any
                // other without a word.
                .on_drag(AnyDrag::new(FloatingDrag { panel: id }), |_, _, _, cx| {
                    cx.new(|_| Empty)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |workspace, event: &MouseDownEvent, _window, _cx| {
                        // Subtracted from every move so the panel tracks the
                        // pointer instead of snapping its corner to it.
                        if let Some(floating) = workspace.floating_panel_mut(id) {
                            floating.grab = Some(Grab {
                                offset: event.position - floating.origin,
                                from: floating.origin,
                            });
                        }
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme.title_text))
                        .child(title),
                )
                .child(floating_title_suffix(id, &theme)),
        )
        .on_drag_move(cx.listener(
            move |workspace, event: &DragMoveEvent<AnyDrag>, _window, cx| {
                if let Some(floating) = workspace.floating_panel_mut(id)
                    && let Some(grab) = floating.grab
                {
                    floating.origin = event.event.position - grab.offset;
                    cx.notify();
                }
            },
        ))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |workspace, _event: &MouseUpEvent, _window, cx| {
                if let Some(floating) = workspace.floating_panel_mut(id) {
                    floating.grab = None;
                    cx.notify();
                }
            }),
        )
        .child(div().flex_1().min_h_0().child(view))
        .children(card.map(|card| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(pane_card(card, &theme))
        }))
}
