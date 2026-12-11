//! Groups chosen while the window is being edited, to act on together
//! (see [`super::editing`]): sharing the room of their splits out evenly,
//! trading the places of two anywhere in the window, merging them into one,
//! and hiding, locking or closing them all at once.
//!
//! A group is chosen by a click on it, off its buttons, or its box, and
//! is then drawn in the accent color, numbered in the order chosen (see
//! [`super::editing::edit_controls`]). What is done to the groups chosen is
//! in one bar over the top of the window, drawn with the edit controls. The
//! choice is by the dock's node, so it stays with the place, not the tabs:
//! after a swap, the places chosen are still chosen. A group the dock no
//! longer has, or hidden, drops out of it; leaving the mode deselects all.

use gpui::{App, Context, Pixels, Window};
use gpui_kit::component::dock::{DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef};

use crate::palette::Palette;

use super::docking::tab_groups;
use super::prompts::Pick;
use super::shares::Shares;
use super::workspace::Workspace;

/// What the bar over the window shows of the groups chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SelectionEdit {
    /// How many groups are chosen.
    pub(super) count: usize,
    /// The group chosen first, which the others are merged into.
    pub(super) first: Option<NodeId>,
    /// Whether evening them out would change any split.
    pub(super) can_equalize: bool,
    /// Whether every one is immutable, so the lock makes them mutable.
    pub(super) all_immutable: bool,
    /// Whether any can be hidden and shown again.
    pub(super) any_hideable: bool,
}

impl Workspace {
    /// The groups chosen, as the dock has them now: shown, in the order
    /// they were chosen.
    pub(super) fn selection(&self, cx: &App) -> Vec<NodeId> {
        let groups = tab_groups(self.dock.read(cx));
        self.editing
            .iter()
            .flat_map(|editing| &editing.selected)
            .copied()
            .filter(|node| groups.contains(node) && !self.groups.is_hidden(*node))
            .collect()
    }

    pub(super) fn selection_edit(&self, cx: &App) -> SelectionEdit {
        let chosen = self.selection(cx);
        SelectionEdit {
            count: chosen.len(),
            first: chosen.first().copied(),
            can_equalize: !self.equal_shares(&chosen, cx).is_empty(),
            all_immutable: !chosen.is_empty() && chosen.iter().all(|node| self.is_immutable(*node)),
            any_hideable: chosen.iter().any(|node| self.can_show_again(*node)),
        }
    }

    /// Choose the group `node`, or deselect it if it was chosen. Groups are
    /// chosen only while the window is being edited.
    pub(super) fn toggle_selected(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let mut chosen = self.selection(cx);
        let Some(editing) = &mut self.editing else {
            return;
        };
        match chosen.iter().position(|each| *each == node) {
            Some(ix) => {
                chosen.remove(ix);
            }
            None => chosen.push(node),
        }
        editing.selected = chosen;
        cx.notify();
    }

    /// Deselect every group chosen.
    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.selected.clear();
        }
        cx.notify();
    }

    /// Give each group chosen the same share of every split it is side by
    /// side in with another chosen one: in each split, the slots holding a
    /// chosen group share out what they had between them evenly. So two
    /// groups in one row come out as wide as each other, and a group beside
    /// a column holding another as wide as the column.
    pub(super) fn equalize_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.selection(cx);
        let shares = self.equal_shares(&chosen, cx);
        if shares.is_empty() {
            let error = "Choose two groups or more side by side, in a row or a column";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        }
        self.dock.update(cx, |dock, cx| {
            for (split, sizes) in shares {
                dock.set_split_sizes(split, sizes, window, cx);
            }
        });
    }

    /// The sizes [`Self::equalize_selected`] gives each split that changes,
    /// with `chosen` the groups chosen.
    fn equal_shares(&self, chosen: &[NodeId], cx: &App) -> Vec<(NodeId, Vec<Pixels>)> {
        let dock = self.dock.read(cx);
        let Some(tree) = dock.layout(DockPlacement::Center) else {
            return Vec::new();
        };
        let measured = Shares::measure(dock, cx);
        let mut shares = Vec::new();
        tree.root().walk(&mut |node| {
            let PaneRef::Split { children, .. } = node.kind() else {
                return;
            };
            let slots: Vec<usize> = (0..children.len())
                .filter(|ix| holds_any(&children[*ix], chosen))
                .collect();
            if slots.len() < 2 {
                return;
            }
            let Some(sizes) = measured.sizes_of(node.id()) else {
                return;
            };
            if let Some(evened) = evened(sizes, &slots) {
                shares.push((node.id(), evened));
            }
        });
        shares
    }

    /// Trade the places of the two groups chosen.
    pub(super) fn swap_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [a, b] = self.selection(cx)[..] else {
            let _ = self.show_notice(Err("Choose two groups to swap".into()), cx);
            return;
        };
        self.swap_groups(a, b, window, cx);
    }

    /// Move every tab of the groups chosen into the group `into`, as tabs
    /// there; each group so emptied goes, its place to the groups beside
    /// it, unless it is kept. Then nothing is chosen.
    pub(super) fn merge_selected_into(
        &mut self,
        into: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from: Vec<NodeId> = self
            .selection(cx)
            .into_iter()
            .filter(|node| *node != into)
            .collect();
        if from.is_empty() {
            let error = "Choose the groups to merge into this one first";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        }
        if self.is_immutable(into) || from.iter().any(|node| self.is_immutable(*node)) {
            self.refuse_immutable(cx);
            return;
        }
        for node in from {
            for panel in self.group_contents(node, cx).unwrap_or_default() {
                // A kept group's stand-in stays, and keeps it.
                if self.is_empty_panel(panel, cx) {
                    continue;
                }
                self.hold_group(panel, window, cx);
                self.dock.update(cx, |dock, cx| {
                    let before = Shares::measure(dock, cx);
                    let target = InsertTarget::Tabs {
                        node: into,
                        ix: None,
                        activate: false,
                    };
                    dock.move_panel(panel, target, window, cx);
                    before.restore(dock, window, cx);
                });
            }
        }
        self.clear_selection(cx);
    }

    /// Hide the groups chosen that can be shown again; say how many could
    /// not.
    pub(super) fn hide_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (hide, keep): (Vec<NodeId>, Vec<NodeId>) = self
            .selection(cx)
            .into_iter()
            .partition(|node| self.can_show_again(*node));
        for node in hide {
            self.set_group_hidden(node, true, window, cx);
        }
        if !keep.is_empty() {
            let error = format!(
                "{} left shown: with no icon or name, nothing could show them again",
                groups_word(keep.len())
            );
            let _ = self.show_notice(Err(error), cx);
        }
    }

    /// Make the groups chosen immutable, or once they all are, mutable
    /// again.
    pub(super) fn toggle_selected_immutable(&mut self, cx: &mut Context<Self>) {
        let chosen = self.selection(cx);
        if chosen.is_empty() {
            return;
        }
        let immutable = !chosen.iter().all(|node| self.is_immutable(*node));
        for node in &chosen {
            self.groups.set_immutable(*node, immutable);
        }
        self.sync_immutable(cx);
        let said = format!(
            "{} {}",
            groups_word(chosen.len()),
            if immutable {
                "immutable now"
            } else {
                "mutable again"
            }
        );
        let _ = self.show_notice(Ok(said), cx);
    }

    /// Ask before closing every pane in the groups chosen.
    pub(super) fn ask_close_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.selection(cx);
        if chosen.is_empty() {
            return;
        }
        if chosen.iter().any(|node| self.is_immutable(*node)) {
            self.refuse_immutable(cx);
            return;
        }
        let panes: usize = chosen
            .iter()
            .filter_map(|node| self.tab_count(*node, cx))
            .sum();
        let rows = vec![
            format!("Close {panes} panes in {}", groups_word(chosen.len())),
            "Cancel".to_string(),
        ];
        self.open_palette(
            Palette::pick("Close the chosen groups?", rows, window, cx),
            Some(Pick::CloseGroups(chosen)),
            cx,
        );
    }

    /// A row of the question about closing the groups `nodes` chosen: the
    /// first closes every pane in them.
    pub(super) fn close_groups_answered(
        &mut self,
        nodes: Vec<NodeId>,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row != 0 {
            return;
        }
        for node in nodes {
            let panels: Vec<_> = self
                .group_contents(node, cx)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|panel| self.docked_panel(panel, cx))
                .filter(|panel| !panel.is_empty())
                .map(|panel| panel.id())
                .collect();
            for panel in panels {
                self.remove_panel(panel, window, cx);
            }
        }
        self.clear_selection(cx);
    }

    /// Whether the group `node`, hidden, could be shown again: by its
    /// button in the bar, or a key that names it.
    pub(super) fn can_show_again(&self, node: NodeId) -> bool {
        self.groups
            .at(node)
            .is_some_and(|group| group.icon.is_some() || group.name.is_some())
    }
}

/// Whether `node` holds any of the groups `chosen`, or is one.
fn holds_any(node: &PaneNode, chosen: &[NodeId]) -> bool {
    let mut found = false;
    node.walk(&mut |inner| found |= chosen.contains(&inner.id()));
    found
}

/// `sizes` with the slots `slots` sharing out what they had between them
/// evenly; `None` when they have that already.
pub(super) fn evened(sizes: &[Pixels], slots: &[usize]) -> Option<Vec<Pixels>> {
    let total = slots
        .iter()
        .filter_map(|ix| sizes.get(*ix))
        .fold(Pixels::ZERO, |sum, size| sum + *size);
    let each = total * (1.0 / slots.len() as f32);
    let mut evened = sizes.to_vec();
    for ix in slots {
        *evened.get_mut(*ix)? = each;
    }
    let changed = slots
        .iter()
        .any(|ix| (f32::from(sizes[*ix]) - f32::from(each)).abs() >= 1.0);
    changed.then_some(evened)
}

/// "1 group", "3 groups".
fn groups_word(count: usize) -> String {
    match count {
        1 => "1 group".to_string(),
        count => format!("{count} groups"),
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn the_chosen_slots_share_their_room_evenly() {
        let sizes = [px(200.0), px(500.0), px(300.0)];
        assert_eq!(
            evened(&sizes, &[0, 2]),
            Some(vec![px(250.0), px(500.0), px(250.0)]),
            "the slot between keeps its size"
        );
        assert_eq!(evened(&sizes, &[0, 1, 2]), Some(vec![px(1000.0 / 3.0); 3]));
        assert_eq!(
            evened(&[px(300.0), px(300.0)], &[0, 1]),
            None,
            "even already"
        );
    }
}
