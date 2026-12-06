//! Closing panes, and the window once none is left.

use gpui::{App, Context, EntityId, Window};
use gpui_kit::component::dock::{DockPlacement, NodeId, PanelId};

use super::docking::{active_panel_of, remove_from_dock, tab_groups};
use super::shares::heir_of;
use super::workspace::Workspace;

impl Workspace {
    /// Close one panel, docked or floating.
    ///
    /// A floating panel is not in the dock at all; dropping it from the list is
    /// what closes it. A docked one is closed by the dock, whose layout event
    /// then decides whether the window goes too.
    pub(super) fn remove_panel(
        &mut self,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.floating_index(panel) {
            self.floating.remove(ix);
            self.close_window_if_empty(window, cx);
            cx.notify();
            return;
        }
        if self.in_immutable(PanelId::from(panel), cx) {
            self.refuse_immutable(cx);
            return;
        }
        let heir = self.heir_if_focused(PanelId::from(panel), window, cx);
        self.hold_group(PanelId::from(panel), window, cx);
        self.dock.update(cx, |dock, cx| {
            remove_from_dock(dock, panel, window, cx);
        });
        // After the dock's own handoff, which goes by the order groups are
        // listed in rather than by where they are.
        let shown = heir
            .and_then(|node| active_panel_of(self.dock.read(cx), node))
            .and_then(|panel| self.docked_panel(panel, cx));
        if let Some(panel) = shown {
            panel.focus(cx).focus(window, cx);
        }
    }

    /// Where the keyboard goes when `panel` closes, if it has the keyboard
    /// and is the last tab of its group: to the group that takes the space
    /// the group leaves (see [`Shares`](super::shares::Shares)). `None` leaves it to the dock: the
    /// group keeps other tabs, one of which it shows, or nothing else has the
    /// keyboard to lose.
    fn heir_if_focused(&self, panel: PanelId, window: &Window, cx: &App) -> Option<NodeId> {
        let focused = self
            .docked_panel(panel, cx)
            .is_some_and(|panel| panel.focus(cx).contains_focused(window, cx));
        let group = self.group_of(panel, cx)?;
        if !focused || self.tab_count(group, cx) != Some(1) {
            return None;
        }
        let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
        let usable = |node: NodeId| {
            active_panel_of(self.dock.read(cx), node)
                .and_then(|panel| self.docked_panel(panel, cx))
                .is_some_and(|panel| !panel.is_empty() && !panel.hidden(cx))
        };
        heir_of(tree.root(), group, &usable)
    }

    /// Close the window if neither a docked nor a floating panel is left.
    ///
    /// The dock's own `is_empty` counts only panes it draws, so a window
    /// whose every group is hidden would close; what counts here is whether
    /// there is any pane at all.
    pub(super) fn close_window_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docked = tab_groups(self.dock.read(cx)).into_iter().any(|node| {
            self.group_contents(node, cx)
                .is_some_and(|panels| !panels.is_empty())
        });
        if self.floating.is_empty() && !docked {
            window.remove_window();
        }
        // A pane that closed may have been the last in an archive.
        self.release_archives(window, cx);
    }
}
