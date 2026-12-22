//! Putting panels into the dock and taking them out: where one lands
//! ([`DropLanding`]), and the dock calls that place it, which take two
//! where the dock's own take one (see [`insert_panel`]).
//!
//! Around it, the rest of what the window does with the dock:
//!
//! - [`chrome`] the dock's look and the panels' title-bar controls, and
//!   [`tab_bar`] a group's tabs, or its one pane's title;
//! - [`combined`] a tab that holds groups of its own, in a dock of its own,
//!   made and taken apart by [`combining`] and duplicated by [`copying`], and
//!   [`docks`] which dock holds a group or a pane;
//! - [`groups`] the tab groups a layout names or keeps, with [`empty`]
//!   holding a kept one;
//! - [`shares`] keeping the window's proportions (and who takes focus) when
//!   a group goes;
//! - [`wide_drop`] dropping a pane beside a whole split;
//! - [`floating`] the panels floating over the dock;
//! - [`shared`] what the workspace and the dock's renderer share.

pub mod chrome;
pub mod combined;
mod combining;
mod copying;
pub mod docks;
pub mod empty;
pub mod floating;
pub mod groups;
pub mod shared;
pub mod shares;
pub mod tab_bar;
pub mod wide_drop;

use std::sync::Arc;

use gpui::{App, Context, EntityId, Pixels, Window, px};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef, PanelId,
};

use super::panel::Panel;
use super::workspace::Workspace;
use shares::Shares;

/// Where a panel should go in the dock: a tab group, plus the edge of it to
/// split off, or no edge to merge in as another tab.
///
/// The workspace's own copy of the dock's `DropTarget`, whose constructor is
/// the dock's to call — this way placement can be tested without a drag.
#[derive(Clone, Copy)]
pub struct DropLanding {
    pub node: NodeId,
    pub placement: Option<Placement>,
}

impl Workspace {
    /// Where a panel lands at `panel`: as a tab in its group with no
    /// `placement`, or split off that edge of the group. `None` when the
    /// dock does not hold `panel`.
    pub fn landing_at(
        &self,
        panel: EntityId,
        placement: Option<Placement>,
        cx: &App,
    ) -> Option<DropLanding> {
        let node = self.group_of(PanelId::from(panel), cx)?;
        Some(DropLanding { node, placement })
    }

    /// Put a new panel in a group of its own right of `beside`'s, or of the
    /// last group when `beside` is not docked.
    pub fn open_beside(
        &mut self,
        handle: Arc<dyn BasePanelView>,
        beside: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let landing = self.landing_at(beside, Some(Placement::Right), cx);
        self.insert_docked(handle, landing, window, cx);
    }

    /// Put a new pane in a group of its own left of `beside`'s, `width` wide, but
    /// no more than a third of the room the two share: the rest of that group's
    /// room stays its own. Where `beside` is not docked, it goes as in
    /// [`Self::open_beside`].
    pub fn open_at_side(
        &mut self,
        panel: &Panel,
        beside: EntityId,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(landing) = self.landing_at(beside, Some(Placement::Left), cx) else {
            return self.open_beside(panel.handle(), beside, window, cx);
        };
        let Some(dock) = self.dock_of_node(landing.node, cx) else {
            return;
        };
        // Zoomed, the group is drawn over all the others: how much of that is
        // its own is not known.
        let zoomed = dock.read(cx).zoomed_group().is_some();
        let room = { self.dock_shared.bounds(landing.node) }
            .map(|drawn| drawn.size.width)
            .filter(|room| !zoomed && *room > Pixels::ZERO);
        let share = room.map_or(0.2, |room| (width / room).min(1.0 / 3.0));
        self.insert_docked(panel.handle(), Some(landing), window, cx);
        dock.update(cx, |dock, cx| {
            let sizes = dock.layout(DockPlacement::Center).and_then(|tree| {
                let group = tree.find_panel_node(PanelId::from(panel.id()))?;
                shared_out(tree.root(), group, share, room)
            });
            if let Some((split, sizes)) = sizes {
                dock.set_split_sizes(split, sizes, window, cx);
            }
        });
    }

    /// Put a new `panel` in the group of `beside`, as the tab after it, and
    /// give it focus. In a hidden group it is hidden too, and focus stays.
    pub fn open_next_to(
        &mut self,
        panel: &Panel,
        beside: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(landing) = self.landing_at(beside, None, cx) else {
            return;
        };
        let hidden = self.groups.is_hidden(landing.node);
        // The dock draws a group while any pane in it is visible.
        panel.set_hidden(hidden, cx);
        let tabs = self.group_contents(landing.node, cx).unwrap_or_default();
        let ix = { tabs.iter() }
            .position(|each| *each == PanelId::from(beside))
            .map(|ix| ix + 1);
        self.insert_docked(panel.handle(), Some(landing), window, cx);
        // It is the last tab by now, so none before it moves.
        let target = InsertTarget::Tabs {
            node: landing.node,
            ix,
            activate: true,
        };
        self.move_docked(PanelId::from(panel.id()), target, window, cx);
        if !hidden {
            self.focus_panel(panel, window, cx);
        }
    }
}

/// The split `group` was just added to, before the group it shares the room of,
/// and the sizes to give its children, for `group` to have `share` of that
/// room. A dock leaves the sizes open in a split it made for the two, which
/// have `room` between them. `None` where the sizes of others are open too, in
/// a split not drawn yet.
fn shared_out(
    node: &PaneNode,
    group: NodeId,
    share: f32,
    room: Option<Pixels>,
) -> Option<(NodeId, Vec<Pixels>)> {
    let PaneRef::Split {
        children, sizes, ..
    } = node.kind()
    else {
        return None;
    };
    let Some(ix) = children.iter().position(|child| child.id() == group) else {
        return { children.iter() }.find_map(|child| shared_out(child, group, share, room));
    };
    let mut sizes = match children.len() {
        // The two alone: only how they compare counts.
        2 if sizes.iter().any(Option::is_none) => vec![room.unwrap_or(px(1.0)) / 2.0; 2],
        _ => { sizes.iter().copied() }.collect::<Option<Vec<Pixels>>>()?,
    };
    let both = sizes[ix] + *sizes.get(ix + 1)?;
    sizes[ix] = both * share;
    sizes[ix + 1] = both - sizes[ix];
    Some((node.id(), sizes))
}

/// Take a panel out of the dock, handing back the handle the dock held.
///
/// The dock removes by concrete entity type, so the view is cast to the two
/// kinds this app docks. The dock tells the panel it was removed; whoever
/// keeps the returned handle decides whether the panel lives on.
///
/// When the panel was the last one in its group, the group goes too, and its
/// space goes to its neighbour (see [`Shares`]).
pub fn remove_from_dock(
    dock: &mut DockArea,
    panel: EntityId,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> Option<Arc<dyn BasePanelView>> {
    let handle = dock.panel(PanelId::from(panel))?.clone();
    let before = Shares::measure(dock, cx);
    if !Panel::of(handle.view())?.remove_from(dock, window, cx) {
        return None;
    }
    before.restore(dock, window, cx);
    Some(handle)
}

/// Put a panel into the dock: at `landing` (merged into that group, or split
/// off one of its edges), or with no landing in a group of its own right of
/// the last one.
///
/// Two dock calls, because neither does the whole job: `add_panel_view`
/// registers the panel but always merges into the *first* tab group, and
/// `move_panel` places it anywhere but only once the dock holds it.
///
/// `add_panel_view` also activates the panel in the first group, and the move
/// leaves that group's displayed index where the insert put it — so a group
/// the user never touched would switch tabs. What it was displaying is
/// captured first and restored at the end, unless the panel was meant for that
/// very group as a tab.
pub fn insert_panel(
    dock: &mut DockArea,
    handle: Arc<dyn BasePanelView>,
    landing: Option<DropLanding>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let id = handle.panel_id(cx);
    let target = match landing {
        Some(DropLanding {
            node,
            placement: None,
        }) => Some(InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        }),
        Some(DropLanding {
            node,
            placement: Some(placement),
        }) => Some(InsertTarget::Split {
            node,
            placement,
            size: None,
        }),
        None => tab_groups(dock).last().map(|&node| InsertTarget::Split {
            node,
            placement: Placement::Right,
            size: None,
        }),
    };

    let first = tab_groups(dock).first().copied();
    let displaced = match (target, first) {
        (Some(InsertTarget::Tabs { node, .. }), Some(first)) if node == first => None,
        (_, Some(first)) => active_panel_of(dock, first),
        (_, None) => None,
    };

    dock.add_panel_view(handle, DockPlacement::Center, None, window, cx);
    if let Some(target) = target {
        dock.move_panel(id, target, window, cx);
    }

    if let (Some(first), Some(displaced)) = (first, displaced)
        && active_panel_of(dock, first) != Some(displaced)
    {
        dock.select_panel(displaced, window, cx);
    }
}

/// Every tab group in the center tree, in pre-order — left-to-right,
/// top-to-bottom, which is also the order `add_panel_view` picks its first from.
pub fn tab_groups(dock: &DockArea) -> Vec<NodeId> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    tree.root().walk(&mut |node| {
        if matches!(node.kind(), PaneRef::Tabs { .. }) {
            groups.push(node.id());
        }
    });
    groups
}

/// The panel a tab group is displaying.
pub fn active_panel_of(dock: &DockArea, node: NodeId) -> Option<PanelId> {
    let tree = dock.layout(DockPlacement::Center)?;
    match tree.find_node(node)?.kind() {
        PaneRef::Tabs { panels, active_ix } => panels.get(active_ix).copied(),
        PaneRef::Split { .. } => None,
    }
}

/// Every panel in `dock`, a kept group's stand-in too, in reading order.
pub fn panels_of(dock: &DockArea) -> Vec<Panel> {
    let mut found = Vec::new();
    if let Some(tree) = dock.layout(DockPlacement::Center) {
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind() {
                let panels = panels.iter().filter_map(|panel| dock.panel(*panel));
                found.extend(panels.filter_map(|panel| Panel::of(panel.view())));
            }
        });
    }
    found
}
