//! Closing panes, and the window once none is left.

use gpui::{App, Context, EntityId, Window};
use gpui_kit::component::dock::{NodeId, PanelId};

use super::dock::docks::tree_of;
use super::dock::shares::heir_of;
use super::dock::{active_panel_of, remove_from_dock};
use super::workspace::Workspace;

impl Workspace {
    /// Close one panel, docked or floating: a pane, or a combined tab with
    /// everything in it. The last pane of a combined tab takes the tab along.
    ///
    /// A floating panel is not in the dock at all; dropping it from the list is
    /// what closes it. A docked one is closed by the dock, whose layout event
    /// then decides whether the window goes too.
    pub fn remove_panel(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_immutable(PanelId::from(panel), cx) || self.holds_immutable(panel, cx) {
            self.refuse_immutable(cx);
            return;
        }
        let panel = self.closes(panel, cx);
        self.take_out(panel, window, cx);
    }

    /// Take `panel` out of the window, whatever its group says, and give focus
    /// to what takes its place.
    pub fn take_out(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.floating_index(panel) {
            self.floating.remove(ix);
            self.close_window_if_empty(window, cx);
            cx.notify();
            return;
        }
        let Some(dock) = self.dock_of_panel(PanelId::from(panel), cx) else {
            return;
        };
        let heir = self.heir_if_focused(PanelId::from(panel), window, cx);
        self.hold_group(PanelId::from(panel), window, cx);
        dock.update(cx, |dock, cx| {
            remove_from_dock(dock, panel, window, cx);
        });
        // After the dock's own handoff, which goes by the order groups are
        // listed in rather than by where they are.
        let shown = heir
            .and_then(|node| self.shown_in(node, cx))
            .and_then(|panel| self.docked_panel(panel, cx));
        if let Some(panel) = shown {
            self.focus_panel(&panel, window, cx);
        }
    }

    /// Where focus goes when `panel` closes, if it has focus
    /// and is the last tab of its group: to the group that takes the space
    /// the group leaves (see [`Shares`](super::dock::shares::Shares)). `None` leaves it to the dock: the
    /// group keeps other tabs, one of which it shows, or nothing else has
    /// focus to lose.
    fn heir_if_focused(&self, panel: PanelId, window: &Window, cx: &App) -> Option<NodeId> {
        let focused = self
            .docked_panel(panel, cx)
            .is_some_and(|panel| panel.focus(cx).contains_focused(window, cx));
        let group = self.group_of(panel, cx)?;
        if !focused || self.tab_count(group, cx) != Some(1) {
            return None;
        }
        let dock = self.dock_of_node(group, cx)?;
        let usable = |node: NodeId| {
            active_panel_of(dock.read(cx), node)
                .and_then(|panel| self.docked_panel(panel, cx))
                .is_some_and(|panel| !panel.is_empty() && !panel.hidden(cx))
        };
        heir_of(tree_of(&dock, cx)?.root(), group, &usable)
    }

    /// Close the window if neither a docked nor a floating panel is left.
    ///
    /// The dock's own `is_empty` counts only panes it draws, so a window
    /// whose every group is hidden would close; what counts here is whether
    /// there is any pane at all.
    pub fn close_window_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docked = self.all_groups(cx).into_iter().any(|node| {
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
