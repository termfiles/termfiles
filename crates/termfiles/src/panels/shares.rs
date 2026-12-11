//! Keeping the window's proportions through a dock edit.
//!
//! The dock divides space well when it adds a group, halving the slot the
//! group lands beside, but not when an edit takes one away:
//!
//! - When a group loses its last panel — closed, floated, or dragged
//!   elsewhere — the dock drops its slot and gives the space to nobody: the
//!   split keeps what the survivors were drawn at and rescales all of them to
//!   fill, so they all grow in proportion and the window drifts with every
//!   move.
//! - When a move dissolves a split (for example, the last pane dragged out
//!   of a column) and splices what is left into the row around it, the row
//!   can be left with sizes that do not add up to the window at all.
//!
//! So after every such edit each slot is put back at the share it was drawn
//! at, with two rules for the slots that changed. A vacated slot goes to the
//! group just before it (the one after, for a first group) — the reverse of
//! opening a panel, which splits the last group in two, so opening a panel and
//! closing it again puts the window back as it was. A group the edit added
//! shares the slot it was split off.
//!
//! The dock gives no hook inside its edits, so the slots are measured just
//! before one ([`Shares::measure`]) and set right just after
//! ([`Shares::restore`]).

use gpui::{App, Context, Pixels, Window};
use gpui_kit::component::dock::{
    DockArea, DockPlacement, NodeId, PaneNode, PaneRef, PanelInfo, PanelState,
};

/// Every split's slots as drawn, taken just before a dock edit.
///
/// A slot is recognised afterwards by the tab groups in it rather than by its
/// own node: an edit can dissolve a split into its last child, or wrap a group
/// in a new split, and the group inside is the one that kept its identity.
pub(super) struct Shares {
    splits: Vec<SplitShares>,
}

struct SplitShares {
    split: NodeId,
    /// For each child, the tab groups in it.
    groups: Vec<Vec<NodeId>>,
    sizes: Vec<Pixels>,
}

impl Shares {
    /// The slots as they are drawn now.
    ///
    /// The sizes come from the dock's dump, not from its tree: the tree keeps
    /// only what an edit last decided, and a split dragged since then is drawn
    /// at sizes the tree has never seen. The dump is that tree with the drawn
    /// sizes filled in, node for node, so the two are walked side by side.
    pub(super) fn measure(dock: &DockArea, cx: &App) -> Self {
        fn walk(node: &PaneNode, state: &PanelState, splits: &mut Vec<SplitShares>) {
            let PaneRef::Split { children, .. } = node.kind() else {
                return;
            };
            if let PanelInfo::Stack { sizes, .. } = &state.info
                && sizes.len() == children.len()
            {
                splits.push(SplitShares {
                    split: node.id(),
                    groups: children.iter().map(groups_in).collect(),
                    sizes: sizes.clone(),
                });
            }
            for (child, state) in children.iter().zip(&state.children) {
                walk(child, state, splits);
            }
        }

        let mut splits = Vec::new();
        if let Some(tree) = dock.layout(DockPlacement::Center) {
            walk(tree.root(), &dock.dump(cx).center, &mut splits);
        }
        Self { splits }
    }

    /// The slots of the split `split` as they were drawn, if it was measured.
    pub(super) fn sizes_of(&self, split: NodeId) -> Option<&[Pixels]> {
        self.splits
            .iter()
            .find(|shares| shares.split == split)
            .map(|shares| shares.sizes.as_slice())
    }

    /// Put every split the edit changed back at the shares measured before
    /// it, by the rules in the module's documentation.
    ///
    /// A split the edit created was not measured, and keeps what the dock
    /// gave it; one it left alone is not touched either.
    pub(super) fn restore(
        self,
        dock: &mut DockArea,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) {
        let Some(tree) = dock.layout(DockPlacement::Center) else {
            return;
        };
        let updates: Vec<(NodeId, Vec<Pixels>)> = self
            .splits
            .iter()
            .filter_map(|before| match tree.find_node(before.split)?.kind() {
                PaneRef::Split {
                    children, sizes, ..
                } => Some((before.split, before.after_edit(children, sizes)?)),
                PaneRef::Tabs { .. } => None,
            })
            .collect();
        for (split, sizes) in updates {
            dock.set_split_sizes(split, sizes, window, cx);
        }
    }
}

impl SplitShares {
    /// The sizes this split should have now, given its children and the
    /// sizes the dock left it after the edit; `None` when the edit did not
    /// change its children, or cannot be read.
    ///
    /// Three steps: find which slot from before each child is
    /// ([`Self::origins`]), hand the vacated slots on
    /// ([`Self::hand_on_vacated`]), and divide each slot among the children
    /// that now fill it ([`divide`]).
    fn after_edit(&self, children: &[PaneNode], placed: &[Option<Pixels>]) -> Option<Vec<Pixels>> {
        if self.sizes.iter().any(|size| *size <= Pixels::ZERO) {
            return None; // never drawn: there is nothing to keep
        }
        let origins = self.origins(children);
        if origins.iter().copied().eq((0..self.groups.len()).map(Some)) {
            return None;
        }
        let shares = self.hand_on_vacated(&origins)?;
        let owners: Vec<usize> = (0..origins.len())
            .map(|ix| origins[ix].or_else(|| split_from(ix, &origins, placed)))
            .collect::<Option<_>>()?;
        Some(divide(&shares, &owners, placed))
    }

    /// Which slot from before each child now is: the one whose groups it
    /// holds. A child holding none is a group the edit added here.
    fn origins(&self, children: &[PaneNode]) -> Vec<Option<usize>> {
        children
            .iter()
            .map(|child| {
                let groups = groups_in(child);
                self.groups
                    .iter()
                    .position(|old| old.iter().any(|group| groups.contains(group)))
            })
            .collect()
    }

    /// Each slot's share after the slots no child came from have been given to
    /// their heirs: the nearest kept slot before, else the nearest after.
    /// `None` when no slot was kept.
    fn hand_on_vacated(&self, origins: &[Option<usize>]) -> Option<Vec<Pixels>> {
        let count = self.sizes.len();
        let kept: Vec<bool> = (0..count)
            .map(|slot| origins.contains(&Some(slot)))
            .collect();
        let mut shares = self.sizes.clone();
        for slot in (0..count).filter(|slot| !kept[*slot]) {
            let heir = (0..slot)
                .rev()
                .find(|other| kept[*other])
                .or_else(|| (slot + 1..count).find(|other| kept[*other]))?;
            shares[heir] += self.sizes[slot];
        }
        Some(shares)
    }
}

/// Divide each slot's share among the children it went to (`owners[ix]` is
/// the slot child `ix` fills): in the proportions the dock placed them at, or
/// evenly where it left a size open.
fn divide(shares: &[Pixels], owners: &[usize], placed: &[Option<Pixels>]) -> Vec<Pixels> {
    let mut sizes = vec![Pixels::ZERO; owners.len()];
    for (slot, share) in shares.iter().enumerate() {
        let members: Vec<usize> = (0..owners.len()).filter(|ix| owners[*ix] == slot).collect();
        let weights: Vec<f32> = members
            .iter()
            .map(|ix| {
                let placed = placed.get(*ix).copied().flatten()?;
                Some(f32::from(placed)).filter(|weight| *weight > 0.0)
            })
            .collect::<Option<_>>()
            .unwrap_or_else(|| vec![1.0; members.len()]);
        let total: f32 = weights.iter().sum();
        for (ix, weight) in members.iter().zip(weights) {
            sizes[*ix] = *share * (weight / total);
        }
    }
    sizes
}

/// The slot an added child at `ix` was split off, of its neighbours'.
///
/// Which neighbour cannot be known for sure; the dock halves the slot it
/// splits, so the one placed at the same size is taken, failing that the one
/// after it, then the one before. A wrong guess still fills the split, only
/// with the wrong neighbour sharing.
fn split_from(ix: usize, origins: &[Option<usize>], placed: &[Option<Pixels>]) -> Option<usize> {
    let size = |ix: usize| placed.get(ix).copied().flatten();
    let neighbours: Vec<usize> = [ix + 1, ix.wrapping_sub(1)]
        .into_iter()
        .filter(|other| origins.get(*other).copied().flatten().is_some())
        .collect();
    let same_size = neighbours
        .iter()
        .find(|other| size(ix).is_some() && size(ix) == size(**other));
    same_size
        .or(neighbours.first())
        .and_then(|other| origins[*other])
}

/// The tab groups in `node`, itself included.
fn groups_in(node: &PaneNode) -> Vec<NodeId> {
    let mut groups = Vec::new();
    node.walk(&mut |node| {
        if matches!(node.kind(), PaneRef::Tabs { .. }) {
            groups.push(node.id());
        }
    });
    groups
}

/// The tab group that takes the place of `group` when it goes, as
/// [`Shares`] gives it the space: in the split `group` is in, the child
/// just before it (just after, for a first child), and in that child the
/// group nearest the one going: its last, or its first. A group `usable`
/// turns down (hidden, or showing only a kept group's stand-in) is passed
/// over, for the next nearest in that child, then the split around, and on
/// up.
pub(super) fn heir_of(
    root: &PaneNode,
    group: NodeId,
    usable: &dyn Fn(NodeId) -> bool,
) -> Option<NodeId> {
    /// The splits from `node` down to `target`, each with the child taken.
    fn path<'a>(node: &'a PaneNode, target: NodeId, out: &mut Vec<(&'a PaneNode, usize)>) -> bool {
        if node.id() == target {
            return true;
        }
        let PaneRef::Split { children, .. } = node.kind() else {
            return false;
        };
        for (ix, child) in children.iter().enumerate() {
            out.push((node, ix));
            if path(child, target, out) {
                return true;
            }
            out.pop();
        }
        false
    }

    fn groups(node: &PaneNode) -> Vec<NodeId> {
        let mut found = Vec::new();
        node.walk(&mut |node| {
            if matches!(node.kind(), PaneRef::Tabs { .. }) {
                found.push(node.id());
            }
        });
        found
    }

    let mut splits = Vec::new();
    if !path(root, group, &mut splits) {
        return None;
    }
    for (split, ix) in splits.into_iter().rev() {
        let PaneRef::Split { children, .. } = split.kind() else {
            continue;
        };
        // The one that takes the space first, then the rest of the split
        // outward from the gap.
        let before = children[..ix].iter().rev().map(|child| (child, true));
        let after = children[ix + 1..].iter().map(|child| (child, false));
        let order: Vec<_> = if ix > 0 {
            before.chain(after).collect()
        } else {
            after.chain(before).collect()
        };
        for (child, is_before) in order {
            let mut candidates = groups(child);
            if is_before {
                candidates.reverse();
            }
            if let Some(found) = candidates.into_iter().find(|node| usable(*node)) {
                return Some(found);
            }
        }
    }
    None
}
