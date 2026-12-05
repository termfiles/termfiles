//! The drags that move panels, as the workspace sees them: measuring the
//! dock's slots before it acts on a drop, the wide drop beside a whole
//! split (see [`super::wide_drop`]), a tab leaving a kept group, a
//! floating panel docked by a release with Shift, and Esc letting go of
//! any drag, a file's too ([`cancel_drags_on_escape`]).

use gpui::prelude::*;
use gpui::{App, Bounds, Context, Entity, EntityId, Pixels, Subscription, Window, canvas, fill};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::dock::{DockArea, DockEvent, DockPlacement, InsertTarget, PanelId};

use super::docking::DropLanding;
use super::floating::FloatingDrag;
use super::shares::Shares;
use super::wide_drop::wide_drop;
use super::workspace::Workspace;

/// What a drag carries, as far as a wide drop is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dragged {
    /// A docked panel's tab.
    Docked(PanelId),
    /// A floating panel's title bar, with Shift held to dock it.
    Floating(EntityId),
}

/// Have Esc let go of whatever is being dragged in `window`: a file, a
/// tab, a floating panel. Seen ahead of every pane's keys, so it reaches no
/// pane while a drag is under way, and passes on as ever otherwise.
///
/// gpui's drags are the app's, not an element's: none has a key of its
/// own, and a drag's view is drawn with no focus, so the keys go to
/// whatever pane had them. Hence a keystroke interceptor, which comes
/// first. A drag that has left the window is the platform's then, and Esc
/// there is the compositor's to take.
pub(super) fn cancel_drags_on_escape(window: &Window, cx: &mut Context<Workspace>) -> Subscription {
    let own = window.window_handle();
    let workspace = cx.weak_entity();
    cx.intercept_keystrokes(move |event, window, cx| {
        let key = &event.keystroke;
        if key.key != "escape" || key.modifiers.modified() || window.window_handle() != own {
            return;
        }
        let cancelled = workspace
            .update(cx, |workspace, cx| workspace.cancel_drag(window, cx))
            .unwrap_or(false);
        if cancelled {
            cx.stop_propagation();
        }
    })
}

impl Workspace {
    /// Let go of the drag under way, as if it had never begun: a floating
    /// panel goes back where it was grabbed, and no drop is made when the
    /// button comes up. Whether there was one.
    fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !cx.has_active_drag() {
            return false;
        }
        for floating in &mut self.floating {
            if let Some(grab) = floating.grab.take() {
                floating.origin = grab.from;
            }
        }
        self.dragging = None;
        self.dragging_floating = false;
        self.track_wide_drop(Default::default(), None, cx);
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    /// Measure the slots as a drag is released, before the dock acts on it.
    ///
    /// A tab dragged within the dock is moved by the dock alone, which tells
    /// the workspace only afterwards, with a layout event; that event is where
    /// the slots are set right (see [`Shares`]). This runs in the
    /// capture phase, ahead of the drop handlers. A release the dock ignores
    /// sends no event, so the measurement is dropped at the next frame rather
    /// than applied to some later, unrelated edit.
    fn measure_before_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            return;
        }
        self.before_drop = Some(Shares::measure(self.dock.read(cx), cx));
        let workspace = cx.weak_entity();
        window.on_next_frame(move |_window, cx| {
            let _ = workspace.update(cx, |workspace, _cx| workspace.before_drop = None);
        });
    }

    /// A drag moved to `at`: show the wide drop there, if there is one, or
    /// stop showing one. `dragged` is `None` for a drag that cannot dock.
    pub(super) fn track_wide_drop(
        &mut self,
        at: gpui::Point<Pixels>,
        dragged: Option<Dragged>,
        cx: &mut Context<Self>,
    ) {
        let wide = dragged.and_then(|dragged| {
            let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
            // A hidden group is not drawn, and the bounds it was last drawn
            // at are not where anything is now.
            let hidden = |node| self.groups.at(node).is_some_and(|group| group.hidden);
            let bounds = |node| {
                (!hidden(node))
                    .then(|| self.drop_zones.bounds(node))
                    .flatten()
            };
            let wide = wide_drop(tree.root(), bounds, at)?;
            Some((wide, dragged))
        });
        if wide != self.wide_drop {
            self.drop_zones.set_wide_shown(wide.is_some());
            self.wide_drop = wide;
            cx.notify();
        }
    }

    /// A mouse button was released, seen in the capture phase, ahead of the
    /// dock's own drop handlers.
    pub(super) fn on_release(
        &mut self,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_immutable_drop(at, window, cx) {
            return;
        }
        self.measure_before_drop(window, cx);
        // A tab dropped anywhere leaves its group: a kept group whose last
        // tab it is holds an empty panel first. The empty panel itself is
        // not dragged anywhere: it is what keeps its group, and nothing else
        // to the user.
        if let Some(panel) = self.dragging.take() {
            if self.is_empty_panel(panel, cx) {
                self.track_wide_drop(Default::default(), None, cx);
                cx.stop_propagation();
                return;
            }
            self.hold_group(panel, window, cx);
            self.leaving = Some(panel);
            // Until the drop is done: once it is, the tab is wherever it
            // went, and counts there like any other.
            let this = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |workspace, cx| {
                    workspace.leaving = None;
                    workspace.tidy_kept(window, cx);
                });
            });
        }
        // Docking a floating panel asks for Shift at the release too.
        if matches!(self.wide_drop, Some((_, Dragged::Floating(_)))) && !window.modifiers().shift {
            self.track_wide_drop(Default::default(), None, cx);
        }
        // Taken here, ahead of the group under the pointer, which would
        // otherwise split itself.
        if self.drop_wide(window, cx) {
            cx.stop_propagation();
        }
    }

    /// A drag that would change an immutable group, released at `at`: a
    /// tab out of one (or along it), or a tab, or a floating panel docked
    /// with Shift, into one. Taken here, ahead of the dock, and dropped
    /// nowhere. Whether it was one.
    fn refuse_immutable_drop(
        &mut self,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let floating = std::mem::take(&mut self.dragging_floating);
        let docking = self.dragging.is_some() || (floating && window.modifiers().shift);
        let from = self
            .dragging
            .is_some_and(|panel| self.in_immutable(panel, cx));
        let onto = docking && self.drop_zones.locked_at(at).is_some();
        if !cx.has_active_drag() || !(from || onto) {
            return false;
        }
        self.dragging = None;
        self.drop_zones.set_wide_shown(false);
        self.wide_drop = None;
        self.refuse_immutable(cx);
        cx.stop_propagation();
        true
    }

    /// The drag was released over a wide drop: put the panel there, in
    /// place of whatever the group under the pointer would have done.
    /// Whether there was one to take.
    fn drop_wide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.drop_zones.set_wide_shown(false);
        let Some((wide, dragged)) = self.wide_drop.take() else {
            return false;
        };
        cx.notify();
        match dragged {
            Dragged::Docked(panel) => {
                let target = InsertTarget::Split {
                    node: wide.node,
                    placement: wide.placement,
                    size: None,
                };
                self.dock
                    .update(cx, |dock, cx| dock.move_panel(panel, target, window, cx));
            }
            Dragged::Floating(panel) => {
                let landing = DropLanding {
                    node: wide.node,
                    placement: Some(wide.placement),
                };
                self.dock_panel(panel, landing, window, cx);
            }
        }
        true
    }

    /// Something the dock reported: its layout changed, or a floating panel's
    /// drag was released over one of its groups.
    ///
    /// `DragDrop` arrives only for a release over a group, so it is both where
    /// the panel landed and the signal that it landed at all. Docking needs
    /// Shift held at the release — a plain release over the dock is a panel
    /// being moved — and the mouse-up has already set the window's modifiers by
    /// the time this runs. Every event also re-decides the window, since a panel
    /// can leave the dock many ways and only the dock sees all of them.
    pub(super) fn on_dock_event(
        &mut self,
        _dock: &Entity<DockArea>,
        event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, DockEvent::LayoutChanged) {
            if let Some(before) = self.before_drop.take() {
                self.dock
                    .update(cx, |dock, cx| before.restore(dock, window, cx));
            }
            self.tidy_kept(window, cx);
        }
        if let DockEvent::DragDrop { item, target } = event
            && let Some(drag) = item.value().downcast_ref::<FloatingDrag>()
            && window.modifiers().shift
        {
            let landing = DropLanding {
                node: target.node(),
                placement: target.placement(),
            };
            self.dock_panel(drag.panel, landing, window, cx);
        }
        self.close_window_if_empty(window, cx);
    }
}

/// Where a wide drop would put the pane, drawn over the dock as the dock
/// draws its own drop zone. `zone` is in window coordinates, so it is painted
/// rather than laid out.
pub(super) fn wide_drop_zone(zone: Bounds<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let color = cx.theme().tokens.drop_target;
    canvas(
        |_, _, _| {},
        move |_, _, window, _| window.paint_quad(fill(zone, color)),
    )
    .absolute()
    .size_full()
}
