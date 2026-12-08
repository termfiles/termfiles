//! What the edit controls do to the groups and panes: resizing a group a
//! step at a time, trading the places of two, moving a pane into the group
//! beside, and naming and hiding a group.

use gpui::{App, Axis, Context, EntityId, Pixels, SharedString, Window, px};
use gpui_kit::component::dock::{DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef, PanelId};

use crate::layout;
use crate::palette::Palette;

use super::super::docking::{DropLanding, active_panel_of, insert_panel};
use super::super::panel::Panel;
use super::super::prompts::Pick;
use super::super::shares::Shares;
use super::super::workspace::Workspace;
use super::Direction;

/// How much a group grows or shrinks at a time: this share of the split it
/// is in.
const STEP_SHARE: f32 = 0.1;

/// The least a slot is made by a resize.
const MIN_SLOT: Pixels = px(80.0);

impl Workspace {
    /// The split that resizes `node` along `axis`, the nearest one round
    /// it that lays its children out that way, and which of its slots
    /// `node` is in.
    pub(super) fn slot_along(&self, node: NodeId, axis: Axis, cx: &App) -> Option<(NodeId, usize)> {
        let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
        let mut path = Vec::new();
        if !path_to(tree.root(), node, &mut path) {
            return None;
        }
        path.into_iter()
            .rev()
            .find_map(|(split, ix)| match split.kind() {
                PaneRef::Split { axis: along, .. } if along == axis => Some((split.id(), ix)),
                _ => None,
            })
    }

    /// Make the group `node` bigger along `axis` by a step, or smaller,
    /// taking from (or giving to) the slot beside it in its split.
    pub(in crate::panels) fn resize_group(
        &mut self,
        node: NodeId,
        axis: Axis,
        grow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((split, ix)) = self.slot_along(node, axis, cx) else {
            let _ = self.show_notice(
                Err("Nothing beside the group to resize it against".into()),
                cx,
            );
            return;
        };
        self.dock.update(cx, |dock, cx| {
            let shares = Shares::measure(dock, cx);
            if let Some(sizes) = shares
                .sizes_of(split)
                .and_then(|sizes| resized(sizes, ix, grow))
            {
                dock.set_split_sizes(split, sizes, window, cx);
            }
        });
    }

    /// Trade the group `node` with the group beside it `toward` that way
    /// (see [`Self::swap_groups`]).
    pub(in crate::panels) fn swap_group(
        &mut self,
        node: NodeId,
        toward: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(other) = self.beside(node, toward, cx) else {
            let _ = self.show_notice(Err(format!("No group {} of it", toward.name())), cx);
            return;
        };
        self.swap_groups(node, other, window, cx);
    }

    /// Trade the tabs of the groups `node` and `other`, with what is noted
    /// of each (its name, its icon): the two trade places, each slot keeping
    /// its size.
    ///
    /// The dock has no swap, and drops a group the moment its last tab
    /// leaves, so each group holds an empty panel while the tabs cross.
    pub(in crate::panels) fn swap_groups(
        &mut self,
        node: NodeId,
        other: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_immutable(node) || self.is_immutable(other) {
            self.refuse_immutable(cx);
            return;
        }
        let (Some(ours), Some(theirs)) = (
            self.group_contents(node, cx),
            self.group_contents(other, cx),
        ) else {
            return;
        };
        let shown = [node, other].map(|group| active_panel_of(self.dock.read(cx), group));
        let holds = [node, other].map(|_| Self::spawn_empty(None, cx));
        self.dock.update(cx, |dock, cx| {
            for (hold, group) in holds.iter().zip([node, other]) {
                let landing = DropLanding {
                    node: group,
                    placement: None,
                };
                insert_panel(
                    dock,
                    Panel::Empty(hold.clone()).handle(),
                    Some(landing),
                    window,
                    cx,
                );
            }
            let into = |node| InsertTarget::Tabs {
                node,
                ix: None,
                activate: false,
            };
            for panel in ours {
                dock.move_panel(panel, into(other), window, cx);
            }
            for panel in theirs {
                dock.move_panel(panel, into(node), window, cx);
            }
            for hold in holds {
                dock.remove_panel(hold, window, cx);
            }
            for panel in shown.into_iter().flatten() {
                dock.select_panel(panel, window, cx);
            }
        });
        self.groups.swap_nodes(node, other);
        cx.notify();
    }

    /// Move the docked pane `panel` into the group beside its own, `toward`
    /// that way, as a tab shown there.
    pub(in crate::panels) fn move_pane(
        &mut self,
        panel: EntityId,
        toward: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PanelId::from(panel);
        let Some(node) = self.group_of(id, cx) else {
            let _ = self.show_notice(Err("Only a docked pane moves between groups".into()), cx);
            return;
        };
        if self.is_empty_panel(id, cx) {
            return;
        }
        let Some(other) = self.beside(node, toward, cx) else {
            let _ = self.show_notice(Err(format!("No group {} of it", toward.name())), cx);
            return;
        };
        if self.in_immutable(id, cx) || self.is_immutable(other) {
            self.refuse_immutable(cx);
            return;
        }
        self.hold_group(id, window, cx);
        self.dock.update(cx, |dock, cx| {
            // The group it leaves may go, its space to its neighbour.
            let before = Shares::measure(dock, cx);
            let target = InsertTarget::Tabs {
                node: other,
                ix: None,
                activate: true,
            };
            dock.move_panel(id, target, window, cx);
            before.restore(dock, window, cx);
        });
    }

    /// Ask a name for the group `node`, its own to start from.
    pub(in crate::panels) fn ask_group_name(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self
            .groups
            .at(node)
            .and_then(|group| group.name.clone())
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.open_palette(
            Palette::ask_text(
                "Name for the group: letters, digits and _",
                "Name the group",
                &now,
                redraw,
                window,
                cx,
            ),
            Some(Pick::GroupName(node)),
            cx,
        );
    }

    /// The name typed for the group `node`: given it, unless it is not a
    /// group's name, or another group has it.
    pub(in crate::panels) fn group_named(
        &mut self,
        node: NodeId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if !layout::is_group_name(&name) {
            let error = format!("{name:?} cannot name a group: letters, digits and `_` only");
            let _ = self.show_notice(Err(error), cx);
            return;
        }
        if self
            .groups
            .named(&name)
            .is_some_and(|group| group.node != node)
        {
            let _ = self.show_notice(Err(format!("Another group is named {name:?}")), cx);
            return;
        }
        let name = SharedString::from(name);
        self.groups.set_name(node, name.clone());
        // A kept group's stand-in is titled by its group's name.
        for panel in self.group_contents(node, cx).unwrap_or_default() {
            if let Some(Panel::Empty(empty)) = self.docked_panel(panel, cx) {
                empty.update(cx, |empty, cx| {
                    empty.group = Some(name.clone());
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    /// Hide the group `node`, if something can show it again: its button in
    /// the bar, or a key that names it.
    pub(in crate::panels) fn hide_group(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_show_again(node) {
            let error =
                "Give the group an icon first: its button in the bar is what shows it again";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        }
        self.set_group_hidden(node, true, window, cx);
    }
}

/// The path from `node` down to `target`: each split on the way, and which
/// of its children the path goes into. Whether `target` was found.
fn path_to<'a>(node: &'a PaneNode, target: NodeId, path: &mut Vec<(&'a PaneNode, usize)>) -> bool {
    if node.id() == target {
        return true;
    }
    let PaneRef::Split { children, .. } = node.kind() else {
        return false;
    };
    for (ix, child) in children.iter().enumerate() {
        path.push((node, ix));
        if path_to(child, target, path) {
            return true;
        }
        path.pop();
    }
    false
}

/// `sizes` with slot `ix` a step bigger, or smaller, the step taken from (or
/// given to) the slot after it, or for the last, the one before. `None`
/// when nothing can change: no slot beside it, or the one giving room
/// already at [`MIN_SLOT`].
fn resized(sizes: &[Pixels], ix: usize, grow: bool) -> Option<Vec<Pixels>> {
    let total = sizes.iter().fold(Pixels::ZERO, |sum, size| sum + *size);
    let other = if ix + 1 < sizes.len() {
        ix + 1
    } else {
        ix.checked_sub(1)?
    };
    let (taker, giver) = if grow { (ix, other) } else { (other, ix) };
    let step = (total * STEP_SHARE).min(*sizes.get(giver)? - MIN_SLOT);
    if step <= Pixels::ZERO {
        return None;
    }
    let mut sizes = sizes.to_vec();
    sizes[taker] += step;
    sizes[giver] -= step;
    Some(sizes)
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn a_group_grows_from_the_slot_after_it_or_before_the_last() {
        let sizes = [px(300.0), px(300.0), px(400.0)];
        assert_eq!(
            resized(&sizes, 0, true),
            Some(vec![px(400.0), px(200.0), px(400.0)])
        );
        assert_eq!(
            resized(&sizes, 2, true),
            Some(vec![px(300.0), px(200.0), px(500.0)])
        );
        assert_eq!(
            resized(&sizes, 2, false),
            Some(vec![px(300.0), px(400.0), px(300.0)])
        );
    }

    #[test]
    fn a_slot_is_not_made_smaller_than_the_least() {
        let sizes = [px(900.0), px(100.0)];
        assert_eq!(
            resized(&sizes, 0, true),
            Some(vec![px(920.0), px(80.0)]),
            "only as far as the least"
        );
        assert_eq!(resized(&[px(920.0), px(80.0)], 0, true), None);
        assert_eq!(resized(&[px(500.0)], 0, true), None, "nothing beside it");
    }
}
