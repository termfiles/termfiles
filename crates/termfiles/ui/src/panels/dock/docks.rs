//! The window's docks, its own and that of each combined tab (see
//! [`super::combined`]): which one holds a group or a pane, what is in view
//! across them, and changing it there.
//!
//! The rest of the window names a group by its node and a pane by its panel,
//! and asks here for the dock either is in. The dock numbers its nodes across
//! every dock there is (gpui-base 0.7.3), so a node names one group in all of
//! them.

use std::sync::Arc;

use gpui::{App, Axis, Context, Entity, EntityId, Window, px};
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef, PaneTree,
    PanelId,
};

use super::super::panel::Panel;
use super::super::workspace::Workspace;
use super::combined::CombinedPanel;
use super::combining::zoom_out;
use super::empty::EmptyPanel;
use super::shares::Shares;
use super::{
    DropLanding, active_panel_of, insert_panel, panels_of, remove_from_dock, tab_bar, tab_groups,
};

/// Finding what is where.
impl Workspace {
    /// Every combined tab in the window, one before those in it.
    pub fn combined_panels(&self, cx: &App) -> Vec<Entity<CombinedPanel>> {
        let combined_in = |dock: &Entity<DockArea>| {
            { panels_of(dock.read(cx)).into_iter() }.filter_map(as_combined)
        };
        let mut found: Vec<_> = combined_in(&self.dock).collect();
        found.extend(
            self.floating
                .iter()
                .filter_map(|floating| as_combined(Panel::of(floating.handle.view())?)),
        );
        let mut next = 0;
        while let Some(combined) = found.get(next).cloned() {
            next += 1;
            found.extend(combined_in(&combined.read(cx).dock));
        }
        found
    }

    /// Every dock in the window: its own, and that of each combined tab.
    pub fn docks(&self, cx: &App) -> Vec<Entity<DockArea>> {
        let combined = self.combined_panels(cx).into_iter();
        std::iter::once(self.dock.clone())
            .chain(combined.map(|combined| combined.read(cx).dock.clone()))
            .collect()
    }

    /// The dock the group or split `node` is in.
    pub fn dock_of_node(&self, node: NodeId, cx: &App) -> Option<Entity<DockArea>> {
        { self.docks(cx).into_iter() }
            .find(|dock| tree_of(dock, cx).is_some_and(|tree| tree.find_node(node).is_some()))
    }

    /// The dock `panel` is in.
    pub fn dock_of_panel(&self, panel: PanelId, cx: &App) -> Option<Entity<DockArea>> {
        { self.docks(cx).into_iter() }.find(|dock| dock.read(cx).panel(panel).is_some())
    }

    /// The combined tab whose groups are in `dock`; `None` for the window's
    /// own.
    pub fn combined_with(
        &self,
        dock: &Entity<DockArea>,
        cx: &App,
    ) -> Option<Entity<CombinedPanel>> {
        { self.combined_panels(cx).into_iter() }.find(|combined| combined.read(cx).dock == *dock)
    }

    /// The combined tabs the group `node` is in, the innermost first.
    pub fn around_group(&self, node: NodeId, cx: &App) -> Vec<Entity<CombinedPanel>> {
        let mut around = Vec::new();
        let mut dock = self.dock_of_node(node, cx);
        while let Some(combined) = dock.and_then(|dock| self.combined_with(&dock, cx)) {
            dock = self.dock_of_panel(PanelId::from(combined.entity_id()), cx);
            around.push(combined);
        }
        around
    }

    /// The combined tabs the docked `panel` is in, the innermost first.
    pub fn around(&self, panel: PanelId, cx: &App) -> Vec<Entity<CombinedPanel>> {
        self.group_of(panel, cx)
            .map(|node| self.around_group(node, cx))
            .unwrap_or_default()
    }

    /// Every tab group in the window, one before those in its combined tabs.
    pub fn all_groups(&self, cx: &App) -> Vec<NodeId> {
        { self.docks(cx).into_iter() }
            .flat_map(|dock| tab_groups(dock.read(cx)))
            .collect()
    }

    /// The panes of `panel`, in reading order: itself, or for a combined tab
    /// those in it. A kept group's stand-in is none.
    pub fn panes_of(&self, panel: Panel, cx: &App) -> Vec<Panel> {
        match panel {
            Panel::Combined(combined) => self.panes_in(&combined.read(cx).dock, cx),
            Panel::Empty(_) => Vec::new(),
            pane => vec![pane],
        }
    }

    /// Every pane in `dock`, in reading order.
    pub fn panes_in(&self, dock: &Entity<DockArea>, cx: &App) -> Vec<Panel> {
        { panels_of(dock.read(cx)).into_iter() }
            .flat_map(|panel| self.panes_of(panel, cx))
            .collect()
    }

    /// The panel the group `node` shows.
    pub fn shown_in(&self, node: NodeId, cx: &App) -> Option<PanelId> {
        active_panel_of(self.dock_of_node(node, cx)?.read(cx), node)
    }

    /// The groups in view: each that is not hidden, nor in a tab that is
    /// behind another. One showing a combined tab is seen as the groups in
    /// that. A zoomed group leaves those behind it in the list.
    pub fn groups_in_view(&self, cx: &App) -> Vec<NodeId> {
        let mut found = self.groups_in_view_of(&self.dock, cx);
        for floating in &self.floating {
            if let Some(combined) = Panel::of(floating.handle.view()).and_then(as_combined) {
                found.extend(self.groups_in_view_of(&combined.read(cx).dock, cx));
            }
        }
        found
    }

    /// Those of `dock`, taking the dock itself to be in view.
    fn groups_in_view_of(&self, dock: &Entity<DockArea>, cx: &App) -> Vec<NodeId> {
        { tab_groups(dock.read(cx)).into_iter() }
            .filter(|node| !self.groups.is_hidden(*node))
            .flat_map(|node| {
                let shown = active_panel_of(dock.read(cx), node)
                    .and_then(|panel| self.docked_panel(panel, cx));
                match shown.and_then(as_combined) {
                    Some(combined) => self.groups_in_view_of(&combined.read(cx).dock, cx),
                    None => vec![node],
                }
            })
            .collect()
    }

    /// The docks in view, one before those in it.
    pub fn docks_in_view(&self, cx: &App) -> Vec<Entity<DockArea>> {
        { self.docks(cx).into_iter() }
            .filter(|dock| {
                { tab_groups(dock.read(cx)).into_iter().next() }
                    .is_some_and(|node| self.is_tab_in_view(node, cx))
            })
            .collect()
    }

    /// The pane each of the groups `nodes` shows.
    pub fn shown_panes(&self, nodes: &[NodeId], cx: &App) -> Vec<Panel> {
        { nodes.iter() }
            .filter_map(|node| self.docked_panel(self.shown_in(*node, cx)?, cx))
            .filter(Panel::is_pane)
            .collect()
    }

    /// Whether every combined tab the group `node` is in is the one its own
    /// group shows, and that group not hidden: whether the group is in view,
    /// or would be, were it shown.
    pub fn is_tab_in_view(&self, node: NodeId, cx: &App) -> bool {
        { self.around_group(node, cx).into_iter() }.all(|combined| {
            let id = PanelId::from(combined.entity_id());
            // One that floats is in no group, and in view.
            self.group_of(id, cx).is_none_or(|group| {
                self.shown_in(group, cx) == Some(id) && !self.groups.is_hidden(group)
            })
        })
    }

    /// Whether a zoomed group covers the group `node`.
    pub fn is_behind_zoom(&self, node: NodeId, cx: &App) -> bool {
        let covered = |node| {
            let zoomed = self
                .dock_of_node(node, cx)
                .and_then(|dock| dock.read(cx).zoomed_group());
            zoomed.is_some_and(|zoomed| zoomed != node)
        };
        let around = self.around_group(node, cx).into_iter();
        covered(node)
            || around
                .filter_map(|combined| self.group_of(PanelId::from(combined.entity_id()), cx))
                .any(covered)
    }

    /// Whether `pane` is hidden: in a hidden group, or in a combined tab that
    /// is.
    pub fn is_pane_hidden(&self, pane: &Panel, cx: &App) -> bool {
        pane.hidden(cx) || { self.around(PanelId::from(pane.id()), cx).into_iter() }
            .any(|combined| Panel::Combined(combined).hidden(cx))
    }

    /// What closing `panel` closes: the outermost combined tab that has no
    /// other panel left in it, and else `panel`.
    pub fn closes(&self, panel: EntityId, cx: &App) -> EntityId {
        let emptied = { self.around(PanelId::from(panel), cx).into_iter() }
            .take_while(|combined| panels_of(combined.read(cx).dock.read(cx)).len() == 1)
            .last();
        // A kept group stays, its last pane gone.
        let kept = { self.group_of(PanelId::from(panel), cx) }
            .and_then(|node| self.groups.at(node))
            .is_some_and(|group| group.keep);
        match emptied {
            Some(combined) if !kept => combined.entity_id(),
            _ => panel,
        }
    }
}

/// Changing it.
impl Workspace {
    /// Put a panel in at `landing`, or with none, in a group of its own at the
    /// right of the window.
    pub fn insert_docked(
        &mut self,
        handle: Arc<dyn BasePanelView>,
        landing: Option<DropLanding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = { landing.as_ref() }
            .and_then(|landing| self.dock_of_node(landing.node, cx))
            .unwrap_or_else(|| self.dock.clone());
        dock.update(cx, |dock, cx| {
            insert_panel(dock, handle, landing, window, cx);
        });
    }

    /// Show the docked `panel` in its group.
    pub fn select_docked(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dock) = self.dock_of_panel(panel, cx) {
            dock.update(cx, |dock, cx| dock.select_panel(panel, window, cx));
        }
    }

    /// Give `panel` focus, bringing it, and each combined tab it is in, to the
    /// front.
    pub fn focus_panel(&mut self, panel: &Panel, window: &mut Window, cx: &mut Context<Self>) {
        let around = self.around(PanelId::from(panel.id()), cx).into_iter().rev();
        let outer_first = around.map(|combined| combined.entity_id());
        for id in outer_first.chain([panel.id()]) {
            let id = PanelId::from(id);
            let shown = { self.group_of(id, cx) }.and_then(|node| self.shown_in(node, cx));
            if shown != Some(id) {
                self.select_docked(id, window, cx);
            }
        }
        panel.focus(cx).focus(window, cx);
    }

    /// Give focus to the tab now in front of the pane that has it, if one is: a
    /// tab dropped in its group, say. Keys go to the window through what has
    /// focus, and reach nothing through a pane that is not drawn.
    pub fn refocus_covered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = self.focused_panel(window, cx) else {
            return;
        };
        let id = PanelId::from(focused.id());
        let around = self.around(id, cx).into_iter().rev();
        let outer_first = around.map(|combined| PanelId::from(combined.entity_id()));
        let front = { outer_first.chain([id]) }.find_map(|id| {
            let shown = self.shown_in(self.group_of(id, cx)?, cx)?;
            (shown != id).then_some(shown)
        });
        if let Some(front) = front.and_then(|front| self.docked_panel(front, cx)) {
            self.focus_panel(&front, window, cx);
        }
    }

    /// Bring `panel` on screen, out of a hidden group and from behind a zoomed
    /// one too, and give it focus.
    pub fn reveal(&mut self, panel: &Panel, window: &mut Window, cx: &mut Context<Self>) {
        let id = PanelId::from(panel.id());
        let around = self.around(id, cx).into_iter().rev();
        let outer_first = around.map(|combined| PanelId::from(combined.entity_id()));
        for id in outer_first.chain([id]) {
            let Some(node) = self.group_of(id, cx) else {
                continue;
            };
            if self.groups.is_hidden(node) {
                self.set_group_hidden(node, false, window, cx);
            }
            if let Some(dock) = self.dock_of_node(node, cx)
                && { dock.read(cx).zoomed_group() }.is_some_and(|zoomed| zoomed != node)
            {
                zoom_out(&dock, window, cx);
            }
        }
        self.focus_panel(panel, window, cx);
    }

    /// Take a kept group's stand-in out of its group.
    pub fn remove_empty(
        &mut self,
        empty: Entity<EmptyPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dock) = self.dock_of_panel(PanelId::from(empty.entity_id()), cx) {
            dock.update(cx, |dock, cx| dock.remove_panel(empty, window, cx));
        }
    }

    /// Move the docked `panel` to `target`, in its own dock or another, the
    /// groups left keeping their sizes (see [`Shares`]). A combined tab does
    /// not go into itself.
    pub fn move_docked(
        &mut self,
        panel: PanelId,
        target: InsertTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let node = target_node(target);
        let (Some(from), Some(to)) = (self.dock_of_panel(panel, cx), self.dock_of_node(node, cx))
        else {
            return;
        };
        if from == to {
            from.update(cx, |dock, cx| {
                let before = Shares::measure(dock, cx);
                dock.move_panel(panel, target, window, cx);
                before.restore(dock, window, cx);
            });
            return;
        }
        let Some(moved) = self.docked_panel(panel, cx) else {
            return;
        };
        if self.is_around(moved.id(), node, cx) {
            return;
        }
        let focused = moved.focus(cx).contains_focused(window, cx);
        match &moved {
            Panel::Empty(empty) => self.remove_empty(empty.clone(), window, cx),
            moved => {
                from.update(cx, |dock, cx| {
                    remove_from_dock(dock, moved.id(), window, cx);
                });
            }
        }
        to.update(cx, |dock, cx| {
            let shown = active_panel_of(dock, node);
            let placement = match target {
                InsertTarget::Split { placement, .. } => Some(placement),
                InsertTarget::Tabs { .. } => None,
            };
            let landing = DropLanding { node, placement };
            insert_panel(dock, moved.handle(), Some(landing), window, cx);
            if let InsertTarget::Tabs { ix, activate, .. } = target {
                if ix.is_some() {
                    dock.move_panel(panel, target, window, cx);
                }
                if let Some(shown) = shown.filter(|_| !activate) {
                    dock.select_panel(shown, window, cx);
                }
            }
        });
        if focused {
            self.focus_panel(&moved, window, cx);
        }
    }

    /// Whether `panel` is a combined tab that the group `node` is in.
    pub fn is_around(&self, panel: EntityId, node: NodeId, cx: &App) -> bool {
        { self.around_group(node, cx).into_iter() }.any(|combined| combined.entity_id() == panel)
    }

    /// Tell each combined tab what it draws of the window: the pane that stands
    /// for it, the one focused last of those it shows, and the lock it is under.
    /// Done whenever the docks or the locks change, or a pane gains focus.
    pub fn refresh_combined(&mut self, cx: &mut Context<Self>) {
        for combined in self.combined_panels(cx) {
            let nodes = self.groups_in_view_of(&combined.read(cx).dock, cx);
            let shown = self.shown_panes(&nodes, cx);
            let last = self
                .feeds
                .most_recent(|id| shown.iter().any(|pane| pane.id() == id));
            let front = { shown.iter() }
                .find(|pane| Some(pane.id()) == last)
                .or_else(|| start_pane(&shown))
                .or(shown.first())
                .cloned();
            let node = self.group_of(PanelId::from(combined.entity_id()), cx);
            let locked = node.and_then(|node| self.locked_by(node, cx));
            let now = combined.read(cx);
            if now.front.as_ref().map(Panel::id) != front.as_ref().map(Panel::id)
                || now.locked != locked
            {
                combined.update(cx, |combined, _| {
                    combined.front = front;
                    combined.locked = locked;
                });
                cx.notify();
            }
        }
    }

    /// Lay out the combined tabs not drawn yet for the room there is now. The
    /// dock keeps a split's sizes in pixels until it is drawn, and only from
    /// then on in proportion, so one whose window or group has changed size
    /// since would be drawn at the shares of the size it was made at.
    pub fn fit_combined(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        for combined in self.combined_panels(cx) {
            let Some(node) = self.group_of(PanelId::from(combined.entity_id()), cx) else {
                continue;
            };
            // In one not drawn either, it is resized with that.
            let around = self.around_group(node, cx);
            if self.is_drawn(&combined, cx)
                || around
                    .first()
                    .is_some_and(|outer| !self.is_drawn(outer, cx))
            {
                continue;
            }
            let CombinedPanel {
                planned,
                planned_in,
                ..
            } = combined.read(cx);
            let by = match self.dock_shared.bounds(node) {
                Some(room) => {
                    let height = room.size.height - px(tab_bar::HEIGHT);
                    let width = room.size.width;
                    (f32::from(width) / planned.0, f32::from(height) / planned.1)
                }
                // In a group never shown, all there is to go by is the window.
                None => (
                    viewport.width / planned_in.width,
                    viewport.height / planned_in.height,
                ),
            };
            let usable = |by: f32| by.is_finite() && by > 0.0;
            // Off by the margin round a group alone, it is left as asked for.
            if usable(by.0)
                && usable(by.1)
                && ((by.0 - 1.0).abs() > 0.02 || (by.1 - 1.0).abs() > 0.02)
            {
                self.scale_combined(&combined, by, window, cx);
            }
        }
    }

    /// Whether `combined` has been drawn.
    pub fn is_drawn(&self, combined: &Entity<CombinedPanel>, cx: &App) -> bool {
        tree_of(&combined.read(cx).dock, cx)
            .is_some_and(|tree| self.dock_shared.bounds(tree.root().id()).is_some())
    }

    /// Make `combined`, not drawn yet, `by` times as wide and as tall, with
    /// every split in it.
    fn scale_combined(
        &mut self,
        combined: &Entity<CombinedPanel>,
        by: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dock, planned) = {
            let combined = combined.read(cx);
            (combined.dock.clone(), combined.planned)
        };
        let mut splits = Vec::new();
        if let Some(tree) = tree_of(&dock, cx) {
            split_sizes(tree.root(), planned, &mut splits);
        }
        dock.update(cx, |dock, cx| {
            for (split, axis, sizes) in splits {
                let by = match axis {
                    Axis::Horizontal => by.0,
                    Axis::Vertical => by.1,
                };
                let sizes = sizes.into_iter().map(|size| px(size * by)).collect();
                dock.set_split_sizes(split, sizes, window, cx);
            }
        });
        combined.update(cx, |combined, _| {
            combined.planned = (planned.0 * by.0, planned.1 * by.1);
            combined.planned_in = window.viewport_size();
        });
        for inner in { panels_of(dock.read(cx)).into_iter() }.filter_map(as_combined) {
            self.scale_combined(&inner, by, window, cx);
        }
    }

    /// Close each combined tab with nothing left in it.
    pub fn close_emptied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for combined in self.combined_panels(cx) {
            if panels_of(combined.read(cx).dock.read(cx)).is_empty() {
                self.take_out(combined.entity_id(), window, cx);
            }
        }
    }
}

/// The pane that focus starts on, of those shown: the first terminal, or else
/// the first file pane.
pub fn start_pane(shown: &[Panel]) -> Option<&Panel> {
    { shown.iter() }
        .find(|panel| matches!(panel, Panel::Terminal(_)))
        .or_else(|| { shown.iter() }.find(|panel| matches!(panel, Panel::Files(_))))
}

/// Each split in `node`, its axis and the sizes of its children, `extent`
/// being the size `node` has: a child with none of its own has an even share of
/// what the others leave.
fn split_sizes(node: &PaneNode, extent: (f32, f32), found: &mut Vec<(NodeId, Axis, Vec<f32>)>) {
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return;
    };
    let along = match axis {
        Axis::Horizontal => extent.0,
        Axis::Vertical => extent.1,
    };
    let sizes: Vec<Option<f32>> = (0..children.len())
        .map(|ix| sizes.get(ix).copied().flatten().map(f32::from))
        .collect();
    let taken: f32 = sizes.iter().flatten().sum();
    let open = sizes.iter().filter(|size| size.is_none()).count().max(1);
    let share = (along - taken).max(1.0) / open as f32;
    let sizes: Vec<f32> = { sizes.into_iter() }
        .map(|size| size.unwrap_or(share))
        .collect();
    for (child, size) in children.iter().zip(&sizes) {
        let extent = match axis {
            Axis::Horizontal => (*size, extent.1),
            Axis::Vertical => (extent.0, *size),
        };
        split_sizes(child, extent, found);
    }
    found.push((node.id(), axis, sizes));
}

/// The combined tab `panel` is, if it is one.
fn as_combined(panel: Panel) -> Option<Entity<CombinedPanel>> {
    match panel {
        Panel::Combined(combined) => Some(combined),
        _ => None,
    }
}

/// The group or split `target` puts a panel in or beside.
fn target_node(target: InsertTarget) -> NodeId {
    match target {
        InsertTarget::Tabs { node, .. } | InsertTarget::Split { node, .. } => node,
    }
}

/// How `dock`'s groups are arranged.
pub fn tree_of<'a>(dock: &Entity<DockArea>, cx: &'a App) -> Option<&'a PaneTree> {
    dock.read(cx).layout(DockPlacement::Center)
}
