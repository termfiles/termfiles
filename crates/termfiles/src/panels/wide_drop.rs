//! Dropping a pane beside a whole split of groups, not just one of them.
//!
//! The dock splits only the group a pane is dropped on, so a pane dropped at
//! the right edge of the top group of a split lands beside that group alone,
//! leaving the split's other groups where they were. Near a group's outer
//! edge, then, a drop goes one level out instead: beside the split the group
//! is in, across the placement. The edge of the group must be the
//! edge of that split too, or the pane would land somewhere other than where
//! the pointer is.
//!
//! The dock has no hook for choosing a drop's target, so the workspace takes
//! the release itself while a wide drop is shown (see `Workspace`'s mouse-up
//! handling), and draws the zone itself; [`DropZones`] tells the groups to
//! keep their own, narrower one off the screen meanwhile.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Axis, Bounds, Pixels, Point, px};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{NodeId, PaneNode, PaneRef};

use super::editing::GroupEdit;

/// How close to a group's edge the pointer must be for a wide drop: this
/// much, but never more than a sixth of the group, so the group's own split
/// zones keep most of their room.
const EDGE_BAND: Pixels = px(48.0);

/// What the dock's renderer and the workspace share: where each node was
/// drawn, whether a wide drop is being shown, which groups are immutable,
/// which leave room under them for the bar, and while the window is being
/// edited, what each group's controls offer.
///
/// The renderer records the bounds as it lays the dock out, since the dock
/// keeps them to itself.
#[derive(Clone, Default)]
pub(super) struct DropZones(Rc<Zones>);

#[derive(Default)]
struct Zones {
    bounds: RefCell<HashMap<NodeId, Bounds<Pixels>>>,
    wide: Cell<bool>,
    /// The immutable groups, over which no drop is shown (see
    /// [`super::immutable`]).
    locked: RefCell<Vec<NodeId>>,
    /// The nodes along the window's bottom while the bar is shown, and
    /// the room each leaves under it for the bar (see [`super::bar_room`]).
    under_bar: RefCell<Vec<NodeId>>,
    bar_room: Cell<Pixels>,
    /// Each group's controls while the window is being edited; `None`
    /// while it is not (see [`super::editing`]).
    editing: RefCell<Option<HashMap<NodeId, GroupEdit>>>,
}

impl DropZones {
    /// Note where `node` was drawn this frame: `bounds`, short of the room
    /// it leaves under it for the bar, where nothing of it is.
    pub(super) fn record(&self, node: NodeId, mut bounds: Bounds<Pixels>) {
        bounds.size.height = (bounds.size.height - self.room_under(node)).max(Pixels::ZERO);
        self.0.bounds.borrow_mut().insert(node, bounds);
    }

    pub(super) fn bounds(&self, node: NodeId) -> Option<Bounds<Pixels>> {
        self.0.bounds.borrow().get(&node).copied()
    }

    /// Whether the groups should leave their own drop zone undrawn.
    pub(super) fn wide_shown(&self) -> bool {
        self.0.wide.get()
    }

    pub(super) fn set_wide_shown(&self, shown: bool) {
        self.0.wide.set(shown);
    }

    /// Note which nodes leave `room` under them for the bar.
    pub(super) fn set_under_bar(&self, under: Vec<NodeId>, room: Pixels) {
        *self.0.under_bar.borrow_mut() = under;
        self.0.bar_room.set(room);
    }

    /// The room `node` leaves under it for the bar: none unless it is along
    /// the bottom while the bar is shown.
    pub(super) fn room_under(&self, node: NodeId) -> Pixels {
        if self.0.under_bar.borrow().contains(&node) {
            self.0.bar_room.get()
        } else {
            Pixels::ZERO
        }
    }

    /// Note what each group's controls offer, while the window is being
    /// edited; `None` while it is not.
    pub(super) fn set_editing(&self, controls: Option<HashMap<NodeId, GroupEdit>>) {
        *self.0.editing.borrow_mut() = controls;
    }

    /// What the controls drawn over `node` offer, while the window is being
    /// edited.
    pub(super) fn editing(&self, node: NodeId) -> Option<GroupEdit> {
        self.0.editing.borrow().as_ref()?.get(&node).cloned()
    }

    /// Note which groups are immutable.
    pub(super) fn set_locked(&self, locked: Vec<NodeId>) {
        *self.0.locked.borrow_mut() = locked;
    }

    /// The immutable group drawn at `at`, if one is.
    pub(super) fn locked_at(&self, at: Point<Pixels>) -> Option<NodeId> {
        let bounds = self.0.bounds.borrow();
        self.0
            .locked
            .borrow()
            .iter()
            .copied()
            .find(|node| bounds.get(node).is_some_and(|drawn| drawn.contains(&at)))
    }
}

/// A drop beside a whole split: the split, which side, and where the pane
/// would go on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WideDrop {
    pub(super) node: NodeId,
    pub(super) placement: Placement,
    pub(super) zone: Bounds<Pixels>,
}

/// The wide drop the pointer at `at` points at in the dock rooted at `root`,
/// if any. `bounds` gives where each node was drawn.
pub(super) fn wide_drop(
    root: &PaneNode,
    bounds: impl Fn(NodeId) -> Option<Bounds<Pixels>>,
    at: Point<Pixels>,
) -> Option<WideDrop> {
    let mut path = Vec::new();
    let group = group_at(root, &bounds, at, &mut path)?;
    let placement = edge_at(bounds(group)?, at)?;
    let node = split_beside(&path, placement)?;
    Some(WideDrop {
        node,
        placement,
        zone: half(bounds(node)?, placement),
    })
}

/// One step down the tree: a split, and which of its children the path
/// went into.
struct Step<'a> {
    split: &'a PaneNode,
    axis: Axis,
    ix: usize,
    len: usize,
}

/// The tab group under `at`, with the splits above it in `path`, root first.
fn group_at<'a>(
    node: &'a PaneNode,
    bounds: &impl Fn(NodeId) -> Option<Bounds<Pixels>>,
    at: Point<Pixels>,
    path: &mut Vec<Step<'a>>,
) -> Option<NodeId> {
    match node.kind() {
        PaneRef::Tabs { .. } => bounds(node.id())
            .is_some_and(|drawn| drawn.contains(&at))
            .then(|| node.id()),
        PaneRef::Split { axis, children, .. } => {
            for (ix, child) in children.iter().enumerate() {
                path.push(Step {
                    split: node,
                    axis,
                    ix,
                    len: children.len(),
                });
                if let Some(group) = group_at(child, bounds, at, path) {
                    return Some(group);
                }
                path.pop();
            }
            None
        }
    }
}

/// The edge of `group` that `at` is within the band of, the nearest one if
/// it is near two (a corner).
fn edge_at(group: Bounds<Pixels>, at: Point<Pixels>) -> Option<Placement> {
    let across = EDGE_BAND.min(group.size.width / 6.0);
    let down = EDGE_BAND.min(group.size.height / 6.0);
    [
        (Placement::Left, at.x - group.left(), across),
        (Placement::Right, group.right() - at.x, across),
        (Placement::Top, at.y - group.top(), down),
        (Placement::Bottom, group.bottom() - at.y, down),
    ]
    .into_iter()
    .filter(|(_, distance, band)| *distance < *band)
    .min_by(|a, b| f32::from(a.1).total_cmp(&f32::from(b.1)))
    .map(|(placement, _, _)| placement)
}

/// The split to put a pane beside, for a drop at `group`'s `placement` edge:
/// the nearest split above it that runs across the placement. On the way up,
/// every split along the placement must have the path at its far end on
/// that side, so the group's edge is the split's edge too.
fn split_beside(path: &[Step<'_>], placement: Placement) -> Option<NodeId> {
    let along = placement.axis();
    let at_far_end = |step: &Step<'_>| match placement {
        Placement::Left | Placement::Top => step.ix == 0,
        Placement::Right | Placement::Bottom => step.ix + 1 == step.len,
    };
    for step in path.iter().rev() {
        if step.axis != along {
            return Some(step.split.id());
        }
        if !at_far_end(step) {
            return None;
        }
    }
    None
}

/// The half of `bounds` on `placement`'s side: where a pane split off there
/// goes, as the dock's own drop zone shows it.
fn half(bounds: Bounds<Pixels>, placement: Placement) -> Bounds<Pixels> {
    let mut zone = bounds;
    match placement {
        Placement::Left => zone.size.width = bounds.size.width / 2.0,
        Placement::Right => {
            zone.size.width = bounds.size.width / 2.0;
            zone.origin.x = bounds.origin.x + zone.size.width;
        }
        Placement::Top => zone.size.height = bounds.size.height / 2.0,
        Placement::Bottom => {
            zone.size.height = bounds.size.height / 2.0;
            zone.origin.y = bounds.origin.y + zone.size.height;
        }
    }
    zone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_is_at_the_edge_and_never_more_than_a_sixth() {
        let group = Bounds::new(
            Point::new(px(100.0), px(0.0)),
            gpui::size(px(600.0), px(120.0)),
        );
        let at = |x: f32, y: f32| edge_at(group, Point::new(px(x), px(y)));
        assert_eq!(at(690.0, 60.0), Some(Placement::Right));
        assert_eq!(at(110.0, 60.0), Some(Placement::Left));
        assert_eq!(at(640.0, 60.0), None, "inside the group's own right zone");
        // 120 tall: the band is 20, not 48.
        assert_eq!(at(400.0, 15.0), Some(Placement::Top));
        assert_eq!(at(400.0, 25.0), None);
        assert_eq!(at(695.0, 110.0), Some(Placement::Right), "the nearer edge");
    }

    #[test]
    fn a_zone_is_the_half_on_its_side() {
        let bounds = Bounds::new(
            Point::new(px(10.0), px(20.0)),
            gpui::size(px(200.0), px(100.0)),
        );
        assert_eq!(
            half(bounds, Placement::Right),
            Bounds::new(
                Point::new(px(110.0), px(20.0)),
                gpui::size(px(100.0), px(100.0))
            )
        );
        assert_eq!(
            half(bounds, Placement::Top),
            Bounds::new(
                Point::new(px(10.0), px(20.0)),
                gpui::size(px(200.0), px(50.0))
            )
        );
    }
}
