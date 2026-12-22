//! Which dock holds a group or a pane, and changing it there.
//!
//! The rest of the window names a group by its node and a pane by its panel,
//! and asks here for the dock either is in. The dock numbers its nodes across
//! every dock there is (gpui-base 0.7.3), so a node names one group in all of
//! them.

use std::sync::Arc;

use gpui::{App, Context, Entity, Window};
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockPlacement, InsertTarget, NodeId, PaneTree, PanelId,
};

use super::super::workspace::Workspace;
use super::empty::EmptyPanel;
use super::shares::Shares;
use super::{DropLanding, active_panel_of, insert_panel, tab_groups};

impl Workspace {
    /// Every dock in the window.
    pub fn docks(&self, _cx: &App) -> Vec<Entity<DockArea>> {
        vec![self.dock.clone()]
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

    /// Every tab group in the window, in reading order.
    pub fn all_groups(&self, cx: &App) -> Vec<NodeId> {
        { self.docks(cx).into_iter() }
            .flat_map(|dock| tab_groups(dock.read(cx)))
            .collect()
    }

    /// The panel the group `node` shows.
    pub fn shown_in(&self, node: NodeId, cx: &App) -> Option<PanelId> {
        active_panel_of(self.dock_of_node(node, cx)?.read(cx), node)
    }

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

    /// Move the docked `panel` to `target`, the groups left keeping their
    /// sizes (see [`Shares`]).
    pub fn move_docked(
        &mut self,
        panel: PanelId,
        target: InsertTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dock) = self.dock_of_panel(panel, cx) else {
            return;
        };
        dock.update(cx, |dock, cx| {
            let before = Shares::measure(dock, cx);
            dock.move_panel(panel, target, window, cx);
            before.restore(dock, window, cx);
        });
    }
}

/// How `dock`'s groups are arranged.
pub fn tree_of<'a>(dock: &Entity<DockArea>, cx: &'a App) -> Option<&'a PaneTree> {
    dock.read(cx).layout(DockPlacement::Center)
}
