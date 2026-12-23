//! The drags that move panels, as the workspace sees them: measuring the
//! dock's slots before it acts on a drop, the wide drop beside a whole
//! split (see [`super::dock::wide_drop`]), a tab leaving a kept group, a
//! floating panel docked by a release with Shift, and Esc cancelling
//! any drag, a file's too, or else of editing the window
//! ([`escape_lets_go`]).

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, DragMoveEvent, Entity, EntityId, Pixels, Subscription, Window, canvas,
    fill,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::dock::{AnyDrag, DockArea, DockEvent, DragPanel, InsertTarget, PanelId};

use super::dock::docks::tree_of;
use super::dock::floating::FloatingDrag;
use super::dock::shared::TabDrag;
use super::dock::shares::Shares;
use super::dock::wide_drop::{WideDrop, edge_at, half, wide_drop};
use super::dock::{DropLanding, tab_groups};
use super::workspace::Workspace;

/// What the workspace follows of the drag under way, and of the drop just
/// made, which the dock carries out only after the release.
#[derive(Default)]
pub struct Drags {
    /// The docked panel being dragged by its tab, while one is.
    pub tab: Option<PanelId>,
    /// A floating panel is being dragged, as far as the last move said:
    /// with Shift it docks, which an immutable group refuses.
    pub floating: bool,
    /// The wide drop shown for the drag, if the pointer is in one's band.
    /// See [`super::dock::wide_drop`].
    pub wide: Option<(WideDrop, Dragged)>,
    /// Each dock's slots as drawn when the drag was released, until the dock
    /// has acted on the drop. See [`Workspace::measure_before_drop`].
    pub before_drop: Vec<(Entity<DockArea>, Shares)>,
    /// The tab whose drop is being made, until the drop is done: it is
    /// still in its old group while the dock moves it, which must not count
    /// as that group having a tab. See [`Workspace::tidy_kept`].
    pub leaving: Option<PanelId>,
}

/// What a drag carries, as far as a wide drop is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dragged {
    /// A docked panel's tab.
    Docked(PanelId),
    /// A floating panel's title bar, with Shift held to dock it.
    Floating(EntityId),
}

/// Have Esc cancel whatever is being dragged in `window`: a file, a
/// tab, a floating panel; with nothing dragged, stop editing the window
/// (see [`super::editing`]). Seen ahead of every pane's keys, so it
/// reaches no pane then, and passes on as ever otherwise.
///
/// gpui's drags are the app's, not an element's: none has a key of its
/// own, and a drag's view is drawn with no focus, so the keys go to
/// whatever pane had them. Hence a keystroke interceptor, which comes
/// first. A drag that has left the window is the platform's then, and Esc
/// there is the compositor's to take.
pub fn escape_lets_go(window: &Window, cx: &mut Context<Workspace>) -> Subscription {
    let own = window.window_handle();
    let workspace = cx.weak_entity();
    cx.intercept_keystrokes(move |event, window, cx| {
        let key = &event.keystroke;
        if key.key != "escape" || key.modifiers.modified() || window.window_handle() != own {
            return;
        }
        let cancelled = workspace
            .update(cx, |workspace, cx| {
                workspace.cancel_drag(window, cx)
                    || workspace.leave_edit_mode(cx)
                    || workspace.hide_cards(cx)
            })
            .unwrap_or(false);
        if cancelled {
            cx.stop_propagation();
        }
    })
}

impl Workspace {
    /// Cancel the drag under way, as if it had never begun: a floating
    /// panel goes back where it was grabbed, and no drop is made when the
    /// button comes up. Whether there was one.
    pub fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !cx.has_active_drag() {
            return false;
        }
        for floating in &mut self.floating {
            if let Some(grab) = floating.grab.take() {
                floating.origin = grab.from;
            }
        }
        self.forget_drag();
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    /// Forget the drag under way: no tab or floating panel dragged, and no
    /// wide drop shown. What is left of a drop already made stays.
    fn forget_drag(&mut self) {
        self.drag.tab = None;
        self.drag.floating = false;
        self.drag.wide = None;
        self.dock_shared.set_wide_shown(false);
        self.dock_shared.set_drag(None);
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
        self.drag.before_drop = { self.docks(cx).into_iter() }
            .map(|dock| {
                let shares = Shares::measure(dock.read(cx), cx);
                (dock, shares)
            })
            .collect();
        let workspace = cx.weak_entity();
        window.on_next_frame(move |_window, cx| {
            let _ = workspace.update(cx, |workspace, _cx| workspace.drag.before_drop.clear());
        });
    }

    /// A tab is being dragged: note which, and show the wide drop under the
    /// pointer, if there is one.
    pub fn on_tab_drag_move(&mut self, event: &DragMoveEvent<DragPanel>, cx: &mut Context<Self>) {
        let panel = event.drag(cx).panel();
        // The bar shows itself while a tab is dragged, to be dropped on (see
        // `super::bar`).
        if self.drag.tab.is_none() {
            let dock = self.dock_of_panel(panel, cx);
            let dragged = self.docked_panel(panel, cx).map(|panel| panel.id());
            let within = { self.all_groups(cx).into_iter() }
                .filter(|node| dragged.is_some_and(|dragged| self.is_around(dragged, *node, cx)))
                .collect();
            let home = dock.map_or_else(Vec::new, |dock| tab_groups(dock.read(cx)));
            self.dock_shared.set_drag(Some(TabDrag { home, within }));
            cx.notify();
        }
        self.drag.tab = Some(panel);
        self.track_wide_drop(event.event.position, Some(Dragged::Docked(panel)), cx);
    }

    /// Something the dock's host-owned channel carries is being dragged:
    /// a floating panel's title bar, which docks with Shift, or anything
    /// else, which does not.
    pub fn on_any_drag_move(
        &mut self,
        event: &DragMoveEvent<AnyDrag>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let panel = event
            .drag(cx)
            .value()
            .downcast_ref::<FloatingDrag>()
            .map(|drag| drag.panel);
        self.drag.floating = panel.is_some();
        let panel = panel.filter(|_| window.modifiers().shift);
        self.track_wide_drop(event.event.position, panel.map(Dragged::Floating), cx);
    }

    /// A drag moved to `at`: show the wide drop there, if there is one, or
    /// stop showing one. `dragged` is `None` for a drag that cannot dock.
    pub fn track_wide_drop(
        &mut self,
        at: gpui::Point<Pixels>,
        dragged: Option<Dragged>,
        cx: &mut Context<Self>,
    ) {
        let wide = dragged.and_then(|dragged| Some((self.wide_drop_at(at, dragged, cx)?, dragged)));
        if wide != self.drag.wide {
            self.dock_shared.set_wide_shown(wide.is_some());
            self.drag.wide = wide;
            cx.notify();
        }
    }

    /// The wide drop at `at` for what is `dragged`: in the innermost dock there
    /// that has one, or out of the combined tab that dock is in, at its edge.
    fn wide_drop_at(
        &self,
        at: gpui::Point<Pixels>,
        dragged: Dragged,
        cx: &App,
    ) -> Option<WideDrop> {
        let id = match dragged {
            Dragged::Docked(panel) => self.docked_panel(panel, cx)?.id(),
            Dragged::Floating(panel) => panel,
        };
        // A hidden group is not drawn, and the bounds it was last drawn
        // at are not where anything is now.
        let bounds = |node| {
            (!self.groups.is_hidden(node))
                .then(|| self.dock_shared.bounds(node))
                .flatten()
        };
        { self.docks_in_view(cx).into_iter().rev() }.find_map(|dock| {
            let root = tree_of(&dock, cx)?.root();
            let around = self.combined_with(&dock, cx);
            // Not in the combined tab being dragged, but maybe beside it.
            let within = { tab_groups(dock.read(cx)).into_iter().next() }
                .is_some_and(|node| self.is_around(id, node, cx));
            if within && around.as_ref().map(Entity::entity_id) != Some(id) {
                return None;
            }
            { (!within).then(|| wide_drop(root, bounds, at)).flatten() }.or_else(|| {
                let tab = PanelId::from(around?.entity_id());
                let content = bounds(root.id()).filter(|content| content.contains(&at))?;
                let placement = edge_at(content, at)?;
                let node = self.group_of(tab, cx)?;
                // Beside itself, it would be where it is.
                if tab == PanelId::from(id) && self.group_contents(node, cx)?.len() == 1 {
                    return None;
                }
                Some(WideDrop {
                    node,
                    placement,
                    zone: half(bounds(node)?, placement),
                })
            })
        })
    }

    /// Make the drop of the tab `panel`, let go at `at`, if it goes into
    /// another dock than its own, which the dock would ignore. Whether it was
    /// one, over a group's pane; on a group's tabs, the group says so itself, a
    /// little later (see [`DockShared::land`]).
    ///
    /// [`DockShared::land`]: super::dock::shared::DockShared::land
    fn drop_across(
        &mut self,
        panel: PanelId,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = self.dock_shared.shown_drop(at);
        let crossing = shown.filter(|(node, _)| self.dock_shared.is_crossing(*node));
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |workspace, cx| {
                workspace.dock_shared.set_drag(None);
                if let Some((panel, target)) = workspace.dock_shared.take_landed() {
                    workspace.move_docked(panel, target, window, cx);
                }
            });
        });
        let Some((node, placement)) = crossing else {
            return false;
        };
        let target = match placement {
            Some(placement) => InsertTarget::Split {
                node,
                placement,
                size: None,
            },
            None => InsertTarget::Tabs {
                node,
                ix: None,
                activate: true,
            },
        };
        self.move_docked(panel, target, window, cx);
        true
    }

    /// A mouse button was released, seen in the capture phase, ahead of the
    /// dock's own drop handlers.
    pub fn on_release(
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
        let tab = self.drag.tab.take();
        if let Some(panel) = tab {
            if self.is_empty_panel(panel, cx) {
                self.dock_shared.set_drag(None);
                self.track_wide_drop(Default::default(), None, cx);
                cx.stop_propagation();
                return;
            }
            self.hold_group(panel, window, cx);
            self.drag.leaving = Some(panel);
            // Until the drop is done: once it is, the tab is wherever it
            // went, and counts there like any other.
            let this = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |workspace, cx| {
                    workspace.drag.leaving = None;
                    workspace.tidy_kept(window, cx);
                });
            });
        }
        // Docking a floating panel asks for Shift at the release too.
        if matches!(self.drag.wide, Some((_, Dragged::Floating(_)))) && !window.modifiers().shift {
            self.track_wide_drop(Default::default(), None, cx);
        }
        // Taken here, ahead of the group under the pointer, which would
        // otherwise split itself.
        let taken = self.drop_wide(window, cx);
        if taken || tab.is_some_and(|panel| self.drop_across(panel, at, window, cx)) {
            self.dock_shared.set_drag(None);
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
        let floating = std::mem::take(&mut self.drag.floating);
        let docking = self.drag.tab.is_some() || (floating && window.modifiers().shift);
        let from = self
            .drag
            .tab
            .is_some_and(|panel| self.in_immutable(panel, cx));
        let onto = docking && self.dock_shared.locked_at(at).is_some();
        if !cx.has_active_drag() || !(from || onto) {
            return false;
        }
        self.forget_drag();
        self.refuse_immutable(cx);
        cx.stop_propagation();
        true
    }

    /// The drag was released over a wide drop: put the panel there, in
    /// place of whatever the group under the pointer would have done.
    /// Whether there was one to take.
    fn drop_wide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.dock_shared.set_wide_shown(false);
        let Some((wide, dragged)) = self.drag.wide.take() else {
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
                self.move_docked(panel, target, window, cx);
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
    pub fn on_dock_event(
        &mut self,
        dock: &Entity<DockArea>,
        event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, DockEvent::LayoutChanged) {
            let measured = { self.drag.before_drop.iter() }.position(|(each, _)| each == dock);
            if let Some(ix) = measured {
                let (_, before) = self.drag.before_drop.remove(ix);
                dock.update(cx, |dock, cx| before.restore(dock, window, cx));
            }
            self.tidy_kept(window, cx);
            self.close_emptied(window, cx);
            self.refresh_combined(cx);
            self.fit_combined(window, cx);
            self.note_locked(cx);
            self.refocus_covered(window, cx);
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
pub fn wide_drop_zone(zone: Bounds<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let color = cx.theme().tokens.drop_target;
    canvas(
        |_, _, _| {},
        move |_, _, window, _| window.paint_quad(fill(zone, color)),
    )
    .absolute()
    .size_full()
}
