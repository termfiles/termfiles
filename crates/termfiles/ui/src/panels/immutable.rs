//! Immutable tab groups: a group whose tabs, and button in the bar, stay
//! as they are. While it is immutable, no tab is opened in it (its `+`,
//! `workspace::NewTerminalIn`), closed (its `×`, a pane it is attached to
//! closing), floated out, or dragged into it, out of it, or along it; and
//! its button is not added to the bar, given another icon, or taken out.
//! What is refused is reported in a notice. It can still be hidden and shown,
//! and resized (its size is not kept), and its panes used as ever. A
//! terminal in it whose shell ends gets a new shell in the same place, so
//! the tab stays.
//!
//! A layout starts a group immutable with `immutable = true`. It is made
//! immutable and mutable again from a pane's right-click menu, the command
//! palette (`workspace::ToggleImmutable`, for the focused group),
//! the lock in its title bar (which makes it mutable), and its button's
//! menu in the bar.
//!
//! A drag is refused at its release, ahead of the dock (which has only a
//! lock for the whole of it, gpui-base 0.7.3): one from an immutable group,
//! or onto one, is dropped nowhere. The dock is told which groups are
//! immutable through [`super::dock::shared::DockShared`], so it draws no drop
//! indicator over one.

use gpui::{App, Context, EntityId};
use gpui_kit::component::dock::{NodeId, PanelId};

use super::workspace::Workspace;

/// What a refused change says.
const REFUSED: &str = "the group is immutable: make it mutable first (the lock in its title bar)";

impl Workspace {
    /// The group whose lock the group `node` is under, if it is under one: its
    /// own, or that of the group a combined tab it is in is a tab of, which
    /// keeps its tabs as they are, and so what is in them.
    pub fn locked_by(&self, node: NodeId, cx: &App) -> Option<NodeId> {
        let around = self.around_group(node, cx).into_iter();
        std::iter::once(node)
            .chain(
                around
                    .filter_map(|combined| self.group_of(PanelId::from(combined.entity_id()), cx)),
            )
            .find(|node| self.groups.at(*node).is_some_and(|group| group.immutable))
    }

    /// Whether the group `node` is immutable.
    pub fn is_immutable(&self, node: NodeId, cx: &App) -> bool {
        self.locked_by(node, cx).is_some()
    }

    /// Whether `panel` is a combined tab with an immutable group in it.
    pub fn holds_immutable(&self, panel: EntityId, cx: &App) -> bool {
        { self.groups.iter().filter(|group| group.immutable) }
            .any(|group| self.is_around(panel, group.node, cx))
    }

    /// Make the group `node` immutable, or mutable: out of every lock it is
    /// under.
    pub fn set_immutable(&mut self, node: NodeId, immutable: bool, cx: &App) {
        if immutable {
            self.groups.set_immutable(node, true);
            return;
        }
        while let Some(locked) = self.locked_by(node, cx) {
            self.groups.set_immutable(locked, false);
        }
    }

    /// Whether the docked panel `panel` is in an immutable group.
    pub fn in_immutable(&self, panel: PanelId, cx: &App) -> bool {
        self.group_of(panel, cx)
            .is_some_and(|node| self.is_immutable(node, cx))
    }

    /// Say that a change was refused, an immutable group being in its way.
    /// Hands back `true`, for a guard to return on.
    pub fn refuse_immutable(&mut self, cx: &mut Context<Self>) -> bool {
        let _ = self.show_notice(Err(REFUSED.into()), cx);
        true
    }

    /// Make the group `node` immutable, or mutable again.
    pub fn toggle_immutable(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let immutable = !self.is_immutable(node, cx);
        self.set_immutable(node, immutable, cx);
        self.sync_immutable(cx);
        let said = if immutable {
            "The group is immutable now"
        } else {
            "The group is mutable again"
        };
        let _ = self.show_notice(Ok(said.into()), cx);
    }

    /// Tell the dock's renderer which of the groups in view are immutable. One
    /// hidden, or in a tab behind another, is not where it was last drawn, and
    /// what is there now takes drops. Done whenever the locks or the docks
    /// change, or a group is hidden or shown.
    pub fn note_locked(&self, cx: &App) {
        let locked = { self.all_groups(cx).into_iter() }
            .filter(|node| {
                self.is_immutable(*node, cx)
                    && !self.groups.is_hidden(*node)
                    && self.is_tab_in_view(*node, cx)
            })
            .collect();
        self.dock_shared.set_locked(locked);
    }

    /// Tell the dock which groups are immutable, and redraw their title
    /// bars, which show a lock for it.
    pub fn sync_immutable(&mut self, cx: &mut Context<Self>) {
        self.note_locked(cx);
        self.refresh_combined(cx);
        for panel in self.all_panels(cx) {
            panel.notify(cx);
        }
        for dock in self.docks(cx) {
            dock.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }
}
