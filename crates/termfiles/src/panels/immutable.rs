//! Immutable tab groups: a group whose tabs, and button in the bar, stay
//! as they are. While it is immutable nothing that would change what a
//! layout saves of it is done: no tab is opened in it (its `+`,
//! `workspace::NewTerminalIn`), closed (its `×`, a pane it is attached to
//! closing), floated out, or dragged into it, out of it, or along it; and
//! its button is not added to the bar, given another icon, or taken out.
//! What is refused says so in a notice. It can still be hidden and shown,
//! and its panes used as ever. A terminal in it whose shell ends gets a new
//! shell in the same place, so the tab stays.
//!
//! A layout starts a group immutable with `immutable = true`. It is made
//! immutable and mutable again from a pane's right-click menu, the command
//! palette (`workspace::ToggleImmutable`, for the group with the keyboard),
//! the lock in its title bar (which makes it mutable), and its button's
//! menu in the bar.
//!
//! A drag is refused at its release, ahead of the dock (which has only a
//! lock for the whole of it, gpui-base 0.7.2): one from an immutable group,
//! or onto one, is dropped nowhere. The dock is told which groups are
//! immutable through [`super::wide_drop::DropZones`], so it draws no drop
//! indicator over one.

use gpui::{App, Context, Window};
use gpui_kit::component::dock::{NodeId, PanelId};

use super::workspace::Workspace;

/// The group of the docked panel `panel`, and whether it is immutable:
/// for its right-click menu, which offers to make it the other.
pub(super) fn group_lock(
    workspace: &gpui::WeakEntity<Workspace>,
    panel: gpui::EntityId,
    cx: &App,
) -> Option<(NodeId, bool)> {
    let workspace = workspace.upgrade()?;
    let workspace = workspace.read(cx);
    let node = workspace.group_of(PanelId::from(panel), cx)?;
    Some((node, workspace.is_immutable(node)))
}

/// The menu item that makes a group the other of `immutable`.
pub(super) fn lock_label(immutable: bool) -> &'static str {
    if immutable {
        "Make Group Mutable"
    } else {
        "Make Group Immutable"
    }
}

/// What a refused change says.
const REFUSED: &str = "the group is immutable: make it mutable first (the lock in its title bar)";

impl Workspace {
    /// Whether the group `node` is immutable.
    pub(super) fn is_immutable(&self, node: NodeId) -> bool {
        self.groups.at(node).is_some_and(|group| group.immutable)
    }

    /// Whether the docked panel `panel` is in an immutable group.
    pub(super) fn in_immutable(&self, panel: PanelId, cx: &App) -> bool {
        self.group_of(panel, cx)
            .is_some_and(|node| self.is_immutable(node))
    }

    /// Say that a change was refused, an immutable group being in its way.
    /// Hands back `true`, for a guard to return on.
    pub(super) fn refuse_immutable(&mut self, cx: &mut Context<Self>) -> bool {
        let _ = self.show_notice(Err(REFUSED.into()), cx);
        true
    }

    /// Make the group `node` immutable, or mutable again.
    pub(super) fn toggle_immutable(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let immutable = !self.is_immutable(node);
        self.groups.set_immutable(node, immutable);
        self.sync_immutable(cx);
        let said = if immutable {
            "The group is immutable now"
        } else {
            "The group is mutable again"
        };
        let _ = self.show_notice(Ok(said.into()), cx);
    }

    /// `workspace::ToggleImmutable`: for the group of the pane with the
    /// keyboard, docked.
    pub(super) fn toggle_focused_immutable(&mut self, window: &Window, cx: &mut Context<Self>) {
        let focused = self
            .all_panels(cx)
            .into_iter()
            .find(|panel| panel.focus(cx).contains_focused(window, cx))
            .map(|panel| PanelId::from(panel.id()));
        match focused.and_then(|panel| self.group_of(panel, cx)) {
            Some(node) => self.toggle_immutable(node, cx),
            None => {
                let _ = self.show_notice(Err("no docked pane has the keyboard".into()), cx);
            }
        }
    }

    /// Tell the dock which groups are immutable, and redraw their title
    /// bars, which show a lock for it.
    pub(super) fn sync_immutable(&mut self, cx: &mut Context<Self>) {
        let locked = self
            .groups
            .iter()
            .filter(|group| group.immutable)
            .map(|group| group.node)
            .collect();
        self.drop_zones.set_locked(locked);
        for panel in self.all_panels(cx) {
            panel.notify(cx);
        }
        self.dock.update(cx, |_, cx| cx.notify());
        cx.notify();
    }
}
