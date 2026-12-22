//! Putting groups together into a combined tab (see [`super::combined`]), and
//! taking one apart into groups again.
//!
//! The dock can neither take a part of its tree out nor put one in, so each is
//! done a panel at a time. Combining describes the groups chosen anew, for the
//! new tab's dock, and moves their panels there. Taking apart splits a place
//! for each group off the group the tab is in, and moves its panels over.
//! Either way the dock numbers the groups anew, and what is noted of each (its
//! name, its icon) follows to its new number.
//!
//! The sizes are worked out as rectangles: where each group was, and where it
//! should be, from which each split takes the sizes of its slots.

use std::collections::HashMap;

use gpui::{
    Along as _, App, AppContext as _, Axis, Bounds, Context, Entity, Pixels, Window, point, px,
    size,
};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    DockArea, DockLayout, InsertTarget, NodeId, PaneNode, PaneRef, PanelId,
};

use super::super::panel::Panel;
use super::super::workspace::Workspace;
use super::chrome::combined_dock;
use super::combined::CombinedPanel;
use super::docks::tree_of;
use super::shares::Shares;
use super::{DropLanding, remove_from_dock, tab_groups};

/// Groups as they are arranged, read before they are moved.
enum Arranged {
    Group {
        /// The number it had.
        node: NodeId,
        panels: Vec<PanelId>,
        /// Which of them it shows.
        shown: usize,
    },
    Split {
        axis: Axis,
        /// Each with its size along `axis`.
        children: Vec<(Pixels, Arranged)>,
    },
}

/// Where each node of a dock is, or would be.
type Places = HashMap<NodeId, Bounds<Pixels>>;

/// The groups showing a combined tab to look into, each with that tab's dock.
type Holders = HashMap<NodeId, Entity<DockArea>>;

impl Workspace {
    /// Whether the groups `chosen` can be put together into one tab: two or
    /// more, none of them immutable, and all in the window or in one floating
    /// combined tab.
    pub fn can_combine(&self, chosen: &[NodeId], cx: &App) -> bool {
        chosen.len() >= 2
            && self.common_dock(chosen, cx).is_some()
            && !chosen.iter().any(|node| self.is_immutable(*node, cx))
    }

    /// The innermost dock that every one of the groups `nodes` is in, itself or
    /// in a combined tab there.
    fn common_dock(&self, nodes: &[NodeId], cx: &App) -> Option<Entity<DockArea>> {
        let docks_of = |node: NodeId| {
            let around = self.around_group(node, cx).into_iter();
            let outer = around
                .filter_map(|combined| self.dock_of_panel(PanelId::from(combined.entity_id()), cx));
            { self.dock_of_node(node, cx).into_iter() }
                .chain(outer)
                .collect::<Vec<_>>()
        };
        let (first, others) = nodes.split_first()?;
        let others: Vec<_> = others.iter().map(|node| docks_of(*node)).collect();
        { docks_of(*first).into_iter() }
            .find(|dock| others.iter().all(|docks| docks.contains(dock)))
    }

    /// Where everything in `dock` is, and in the combined tabs in it that the
    /// groups `chosen` are in; and the groups that hold those tabs.
    fn places_around(
        &self,
        dock: &Entity<DockArea>,
        chosen: &[NodeId],
        window: &Window,
        cx: &App,
    ) -> (Places, Holders) {
        let mut places = places_in(dock, window, cx);
        let mut holders = Holders::new();
        for node in chosen {
            // From the outside in, for each to have its place in the one before.
            for combined in self.around_group(*node, cx).into_iter().rev() {
                let holder = self.group_of(PanelId::from(combined.entity_id()), cx);
                let Some((holder, room)) =
                    holder.and_then(|holder| Some((holder, *places.get(&holder)?)))
                else {
                    continue; // `dock` is in it.
                };
                let inner = combined.read(cx).dock.clone();
                if let Some(tree) = tree_of(&inner, cx) {
                    let shares = Shares::measure(inner.read(cx), cx);
                    lay_out(tree.root(), &shares, room, &mut places);
                }
                holders.insert(holder, inner);
            }
        }
        (places, holders)
    }

    /// Put the groups chosen together into one tab, arranged as they are now,
    /// those in combined tabs coming out of them. It goes in the place of the
    /// first of them in reading order that is in no combined tab the others are
    /// not in, so as to cover nothing left in one, or where there is none, beside
    /// the tab the first is in. The places of the others go to the groups beside
    /// them. Then nothing is chosen.
    pub fn combine_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.selection(cx);
        if chosen.len() < 2 {
            let error = "Choose two groups or more to put together into one tab";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        }
        let Some(dock) = self.common_dock(&chosen, cx) else {
            let error = "Choose groups that are not in a floating tab, or all in the same one";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        };
        if !self.can_combine(&chosen, cx) {
            self.refuse_immutable(cx);
            return;
        }
        let (places, holders) = self.places_around(&dock, &chosen, window, cx);
        let Some(arranged) = tree_of(&dock, cx)
            .and_then(|tree| arranged(tree.root(), Some(&chosen), &holders, &places, cx))
        else {
            return;
        };
        let groups = tab_groups(dock.read(cx));
        let landing = { groups.iter().find(|node| chosen.contains(node)) }
            .or_else(|| groups.iter().find(|node| holders.contains_key(node)));
        let Some(landing) = landing.copied() else {
            return;
        };
        let focused = self.focused_panel(window, cx);
        for dock in holders.values().chain([&dock]) {
            zoom_out(dock, window, cx);
        }

        let room = { chosen.iter().filter_map(|node| places.get(node).copied()) }
            .reduce(|room, place| room.union(&place))
            .unwrap_or_default();
        let extent = (f32::from(room.size.width), f32::from(room.size.height));
        let combined = self.new_combined(extent, window, cx);
        // Into the group ahead of its panels leaving, so the group stays.
        let landing = DropLanding {
            node: landing,
            placement: None,
        };
        let handle = Panel::Combined(combined.clone()).handle();
        self.insert_docked(handle, Some(landing), window, cx);

        let mut panels = Vec::new();
        arranged.each_group(&mut |_, ids| {
            panels.extend(ids.iter().filter_map(|id| self.docked_panel(*id, cx)));
        });
        for panel in &panels {
            match panel {
                Panel::Empty(empty) => self.remove_empty(empty.clone(), window, cx),
                panel => {
                    if let Some(dock) = self.dock_of_panel(PanelId::from(panel.id()), cx) {
                        dock.update(cx, |dock, cx| {
                            remove_from_dock(dock, panel.id(), window, cx);
                        });
                    }
                }
            }
        }
        let panels: HashMap<PanelId, Panel> = { panels.into_iter() }
            .map(|panel| (PanelId::from(panel.id()), panel))
            .collect();
        let layout = arranged.layout(&panels, cx);
        let inner = combined.read(cx).dock.clone();
        inner.update(cx, |inner, cx| inner.set_center(layout, window, cx));

        let mut renumbered = Vec::new();
        arranged.each_group(&mut |node, panels| {
            let now = { panels.first() }.and_then(|panel| self.group_of(*panel, cx));
            renumbered.extend(now.map(|now| (node, now)));
        });
        self.groups_moved(&renumbered, focused, window, cx);
    }

    /// A combined tab with nothing in it yet, `extent` being the size to lay out
    /// for. It is closed again if nothing is put in it before the workspace
    /// next hears from its dock.
    pub fn new_combined(
        &self,
        extent: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CombinedPanel> {
        let inner = combined_dock(&self.dock_shared, window, cx);
        cx.subscribe_in(&inner, window, Self::on_dock_event)
            .detach();
        let viewport = window.viewport_size();
        cx.new(|cx| CombinedPanel::new(inner, extent, viewport, cx))
    }

    /// Arrange `combined` as `like` is, with the panels `panels` has for those
    /// in it.
    pub fn fill_combined(
        &self,
        combined: &Entity<CombinedPanel>,
        like: &Entity<DockArea>,
        panels: &HashMap<PanelId, Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut places = Places::new();
        let (dock, (width, height)) = {
            let combined = combined.read(cx);
            (combined.dock.clone(), combined.planned)
        };
        let Some(arranged) = tree_of(like, cx).and_then(|tree| {
            let shares = Shares::measure(like.read(cx), cx);
            let room = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)));
            lay_out(tree.root(), &shares, room, &mut places);
            arranged(tree.root(), None, &Holders::new(), &places, cx)
        }) else {
            return;
        };
        let layout = arranged.layout(panels, cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
    }

    /// Take the innermost combined tab that the group `node` is in apart: its
    /// groups go beside the group it is a tab of, or in its place, when it is
    /// the only tab there.
    pub fn separate_combined(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(combined) = self.around_group(node, cx).into_iter().next() else {
            let error = "The group is not in a combined tab";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        };
        let id = PanelId::from(combined.entity_id());
        let Some((outer, dock)) = self
            .group_of(id, cx)
            .and_then(|outer| Some((outer, self.dock_of_node(outer, cx)?)))
        else {
            let error = "The combined tab floats: dock it to take it apart";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        };
        if self.is_immutable(outer, cx) || self.holds_immutable(combined.entity_id(), cx) {
            self.refuse_immutable(cx);
            return;
        }
        let focused = self.focused_panel(window, cx);
        zoom_out(&dock, window, cx);

        let mut places = places_in(&dock, window, cx);
        let mut room = places.get(&outer).copied().unwrap_or_default();
        let others = self.group_contents(outer, cx).map_or(0, |tabs| tabs.len()) > 1;
        let kept = self.groups.at(outer).is_some_and(|group| group.keep);
        if others || kept {
            room.size.width /= 2.0;
            places.insert(outer, room);
            room.origin.x += room.size.width;
        }
        let inner = combined.read(cx).dock.clone();
        let mut inner_places = Places::new();
        let Some(arranged) = tree_of(&inner, cx).and_then(|tree| {
            let shares = Shares::measure(inner.read(cx), cx);
            lay_out(tree.root(), &shares, room, &mut inner_places);
            arranged(tree.root(), None, &Holders::new(), &inner_places, cx)
        }) else {
            return;
        };

        let mut renumbered = Vec::new();
        if let Some(first) = self.split_off(&arranged, outer, Placement::Right, window, cx) {
            self.arrange(&arranged, first, &mut renumbered, window, cx);
        }
        self.take_out(combined.entity_id(), window, cx);

        for (was, now) in &renumbered {
            places.extend(inner_places.get(was).map(|place| (*now, *place)));
        }
        let mut sizes = Vec::new();
        if let Some(tree) = tree_of(&dock, cx) {
            slot_sizes(tree.root(), &places, &mut sizes);
        }
        dock.update(cx, |dock, cx| {
            for (split, sizes) in sizes {
                dock.set_split_sizes(split, sizes, window, cx);
            }
        });
        self.groups_moved(&renumbered, focused, window, cx);
    }

    /// Start a group for the first of `arranged`, with the first of its panels,
    /// on the `placement` side of the group `beside`.
    fn split_off(
        &mut self,
        arranged: &Arranged,
        beside: NodeId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        let panel = arranged.first_panel()?;
        let target = InsertTarget::Split {
            node: beside,
            placement,
            size: None,
        };
        self.move_docked(panel, target, window, cx);
        self.group_of(panel, cx)
    }

    /// Arrange `arranged` in the place of the group `slot`, which has the first
    /// of its panels already, noting each group's number before and now.
    fn arrange(
        &mut self,
        arranged: &Arranged,
        slot: NodeId,
        renumbered: &mut Vec<(NodeId, NodeId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match arranged {
            Arranged::Group {
                node,
                panels,
                shown,
            } => {
                for panel in panels.iter().skip(1) {
                    let target = InsertTarget::Tabs {
                        node: slot,
                        ix: None,
                        activate: false,
                    };
                    self.move_docked(*panel, target, window, cx);
                }
                if let Some(shown) = panels.get(*shown) {
                    self.select_docked(*shown, window, cx);
                }
                renumbered.push((*node, slot));
            }
            Arranged::Split { axis, children } => {
                let placement = match axis {
                    Axis::Horizontal => Placement::Right,
                    Axis::Vertical => Placement::Bottom,
                };
                // A place for every child first, while each is one group still:
                // a split in one would otherwise take in what comes after it.
                let mut slots = vec![slot];
                for (_, child) in children.iter().skip(1) {
                    let beside = slots[slots.len() - 1];
                    slots.extend(self.split_off(child, beside, placement, window, cx));
                }
                for ((_, child), slot) in children.iter().zip(slots) {
                    self.arrange(child, slot, renumbered, window, cx);
                }
            }
        }
    }

    /// Have what is noted of the groups follow them to their new numbers, and
    /// what is worked out from where they are brought up to date.
    fn groups_moved(
        &mut self,
        renumbered: &[(NodeId, NodeId)],
        focused: Option<Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.groups.renumber(renumbered);
        self.clear_selection(cx);
        self.refresh_combined(cx);
        self.note_locked(cx);
        if let Some(focused) = focused {
            self.focus_panel(&focused, window, cx);
        }
        cx.notify();
    }
}

impl Arranged {
    /// The place all the groups in it have between them.
    fn place(&self, places: &Places) -> Option<Bounds<Pixels>> {
        let mut all: Option<Bounds<Pixels>> = None;
        self.each_group(&mut |node, _| {
            if let Some(place) = places.get(&node) {
                all = Some(all.map_or(*place, |all| all.union(place)));
            }
        });
        all
    }

    fn first_panel(&self) -> Option<PanelId> {
        match self {
            Self::Group { panels, .. } => panels.first().copied(),
            Self::Split { children, .. } => children[0].1.first_panel(),
        }
    }

    /// Call `visit` with each group's number and panels, in reading order.
    fn each_group(&self, visit: &mut impl FnMut(NodeId, &[PanelId])) {
        match self {
            Self::Group { node, panels, .. } => visit(*node, panels),
            Self::Split { children, .. } => {
                for (_, child) in children {
                    child.each_group(visit);
                }
            }
        }
    }

    /// It as a dock is given it, with its panels from `panels`.
    fn layout(&self, panels: &HashMap<PanelId, Panel>, cx: &App) -> DockLayout {
        match self {
            Self::Group {
                panels: ids, shown, ..
            } => { ids.iter().filter_map(|id| panels.get(id)) }
                .fold(DockLayout::tabs(), |group, panel| {
                    group.panel_view(panel.handle(), cx)
                })
                .active_index(*shown),
            Self::Split { axis, children } => {
                let split = match axis {
                    Axis::Horizontal => DockLayout::h_split(),
                    Axis::Vertical => DockLayout::v_split(),
                };
                children.iter().fold(split, |split, (size, child)| {
                    split.child(child.layout(panels, cx), Some(*size))
                })
            }
        }
    }
}

/// What is in `node`, of the groups `only`, or with none given, all of them. A
/// split with one child left is that child, and one of the `holders` is what is
/// in the combined tab it shows.
fn arranged(
    node: &PaneNode,
    only: Option<&[NodeId]>,
    holders: &Holders,
    places: &Places,
    cx: &App,
) -> Option<Arranged> {
    if let Some(inner) = holders.get(&node.id()) {
        return arranged(tree_of(inner, cx)?.root(), only, holders, places, cx);
    }
    match node.kind() {
        PaneRef::Tabs { panels, active_ix } => {
            let wanted = only.is_none_or(|only| only.contains(&node.id()));
            (wanted && !panels.is_empty()).then(|| Arranged::Group {
                node: node.id(),
                panels: panels.to_vec(),
                shown: active_ix,
            })
        }
        PaneRef::Split { axis, children, .. } => {
            let mut children: Vec<_> = { children.iter() }
                .filter_map(|child| {
                    let child = arranged(child, only, holders, places, cx)?;
                    // What the groups taken from it had, not all of it.
                    Some((child.place(places)?.size.along(axis), child))
                })
                .collect();
            if children.len() <= 1 {
                return children.pop().map(|(_, child)| child);
            }
            Some(Arranged::Split { axis, children })
        }
    }
}

/// Where everything in `dock` is, its sizes as drawn.
fn places_in(dock: &Entity<DockArea>, window: &Window, cx: &App) -> Places {
    let mut places = Places::new();
    if let Some(tree) = tree_of(dock, cx) {
        let shares = Shares::measure(dock.read(cx), cx);
        let room = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
        lay_out(tree.root(), &shares, room, &mut places);
    }
    places
}

/// Note in `places` where `node` and all in it are, `node` having `room`, each
/// split shared out as in `shares`; one not drawn yet, evenly.
fn lay_out(node: &PaneNode, shares: &Shares, room: Bounds<Pixels>, places: &mut Places) {
    places.insert(node.id(), room);
    let PaneRef::Split { axis, children, .. } = node.kind() else {
        return;
    };
    let count = children.len();
    let sizes = { shares.sizes_of(node.id()) }
        .filter(|sizes| sizes.iter().all(|size| *size > Pixels::ZERO))
        .map_or_else(
            || vec![1.0; count],
            |sizes| sizes.iter().map(|size| f32::from(*size)).collect(),
        );
    let total: f32 = sizes.iter().sum();
    let mut at = room.origin;
    for (child, share) in children.iter().zip(sizes) {
        let share = share / total;
        let room = match axis {
            Axis::Horizontal => Bounds::new(at, size(room.size.width * share, room.size.height)),
            Axis::Vertical => Bounds::new(at, size(room.size.width, room.size.height * share)),
        };
        lay_out(child, shares, room, places);
        match axis {
            Axis::Horizontal => at.x += room.size.width,
            Axis::Vertical => at.y += room.size.height,
        }
    }
}

/// The sizes each split in `node` gives its slots for every group to be where
/// `places` says. One with a group that is in no place is left out.
fn slot_sizes(node: &PaneNode, places: &Places, found: &mut Vec<(NodeId, Vec<Pixels>)>) {
    let PaneRef::Split { axis, children, .. } = node.kind() else {
        return;
    };
    let sizes = { children.iter() }
        .map(|child| Some(place_of(child, places)?.size.along(axis)))
        .collect::<Option<Vec<_>>>();
    found.extend(sizes.map(|sizes| (node.id(), sizes)));
    for child in children {
        slot_sizes(child, places, found);
    }
}

/// The place all the groups in `node` have between them.
fn place_of(node: &PaneNode, places: &Places) -> Option<Bounds<Pixels>> {
    match node.kind() {
        PaneRef::Tabs { .. } => places.get(&node.id()).copied(),
        PaneRef::Split { children, .. } => { children.iter() }
            .map(|child| place_of(child, places))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(|place, next| place.union(&next)),
    }
}

/// Put a zoomed group of `dock` back among the others.
pub fn zoom_out(dock: &Entity<DockArea>, window: &mut Window, cx: &mut App) {
    dock.update(cx, |dock, cx| {
        if dock.zoomed_group().is_some() {
            dock.set_zoomed_out(window, cx);
        }
    });
}
