//! What the workspace and the dock's renderer share, since the dock keeps
//! where it drew each node to itself and the renderer has no handle on the
//! workspace: [`DockShared`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point};
use gpui_kit::component::dock::NodeId;

use super::editing::GroupEdit;

/// What the dock's renderer and the workspace share: where each node was
/// drawn, whether a wide drop is being shown, which groups are immutable,
/// which leave room under them for the bar, and while the window is being
/// edited, what each group's controls offer.
///
/// The renderer records the bounds as it lays the dock out, since the dock
/// keeps them to itself.
#[derive(Clone, Default)]
pub(super) struct DockShared(Rc<Shared>);

#[derive(Default)]
struct Shared {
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

impl DockShared {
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
