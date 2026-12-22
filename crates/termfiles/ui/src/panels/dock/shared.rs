//! What the workspace and the dock's renderer share, since the dock keeps
//! where it drew each node to itself and the renderer has no handle on the
//! workspace: [`DockShared`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point};
use gpui_kit::component::dock::NodeId;

use super::super::editing::GroupEdit;
use super::super::pane_cards::PaneCard;

/// What the dock's renderer and the workspace share: where each node was
/// drawn, whether a wide drop is being shown, which groups are immutable,
/// which leave room under them for the bar, while the window is being
/// edited, what each group's controls offer, and while a pane's feeds are
/// shown, the card over each group concerned.
///
/// The renderer records the bounds as it lays the dock out, since the dock
/// keeps them to itself.
#[derive(Clone, Default)]
pub struct DockShared(Rc<Shared>);

#[derive(Default)]
struct Shared {
    bounds: RefCell<HashMap<NodeId, Bounds<Pixels>>>,
    wide: Cell<bool>,
    /// While a tab is dragged, the groups of the dock it is in: the others take
    /// no drop of it.
    drag_groups: RefCell<Option<Vec<NodeId>>>,
    /// The immutable groups in view, over which no drop is shown (see
    /// [`super::super::immutable`]).
    locked: RefCell<Vec<NodeId>>,
    /// The nodes along the window's bottom while the bar is shown, and
    /// the room each leaves under it for the bar (see [`super::super::bar::room`]).
    under_bar: RefCell<Vec<NodeId>>,
    bar_room: Cell<Pixels>,
    /// Each group's controls while the window is being edited; `None`
    /// while it is not (see [`super::super::editing`]).
    editing: RefCell<Option<HashMap<NodeId, GroupEdit>>>,
    /// The card over each group concerned while a pane's feeds or
    /// attachments are shown (see [`super::super::pane_cards`]).
    pane_cards: RefCell<HashMap<NodeId, PaneCard>>,
}

impl DockShared {
    /// Note where `node` was drawn this frame: `bounds`, short of the room
    /// it leaves under it for the bar, where nothing of it is.
    pub fn record(&self, node: NodeId, mut bounds: Bounds<Pixels>) {
        bounds.size.height = (bounds.size.height - self.room_under(node)).max(Pixels::ZERO);
        self.0.bounds.borrow_mut().insert(node, bounds);
    }

    pub fn bounds(&self, node: NodeId) -> Option<Bounds<Pixels>> {
        self.0.bounds.borrow().get(&node).copied()
    }

    /// Whether the groups should leave their own drop zone undrawn.
    pub fn wide_shown(&self) -> bool {
        self.0.wide.get()
    }

    pub fn set_wide_shown(&self, shown: bool) {
        self.0.wide.set(shown);
    }

    /// Note the groups of the dock a dragged tab is in; `None` once none is
    /// dragged.
    pub fn set_drag_groups(&self, groups: Option<Vec<NodeId>>) {
        *self.0.drag_groups.borrow_mut() = groups;
    }

    /// Whether the group `node` takes the drag under way.
    pub fn takes_drag(&self, node: NodeId) -> bool {
        let groups = self.0.drag_groups.borrow();
        groups.as_ref().is_none_or(|groups| groups.contains(&node))
    }

    /// Note which nodes leave `room` under them for the bar.
    pub fn set_under_bar(&self, under: Vec<NodeId>, room: Pixels) {
        *self.0.under_bar.borrow_mut() = under;
        self.0.bar_room.set(room);
    }

    /// The room `node` leaves under it for the bar: none unless it is along
    /// the bottom while the bar is shown.
    pub fn room_under(&self, node: NodeId) -> Pixels {
        if self.0.under_bar.borrow().contains(&node) {
            self.0.bar_room.get()
        } else {
            Pixels::ZERO
        }
    }

    /// Note what each group's controls offer, while the window is being
    /// edited; `None` while it is not.
    pub fn set_editing(&self, controls: Option<HashMap<NodeId, GroupEdit>>) {
        *self.0.editing.borrow_mut() = controls;
    }

    /// What the controls drawn over `node` offer, while the window is being
    /// edited.
    pub fn editing(&self, node: NodeId) -> Option<GroupEdit> {
        self.0.editing.borrow().as_ref()?.get(&node).cloned()
    }

    /// Note the card over each group concerned while cards are shown; none
    /// while none are.
    pub fn set_pane_cards(&self, cards: HashMap<NodeId, PaneCard>) {
        *self.0.pane_cards.borrow_mut() = cards;
    }

    /// The card to draw over `node`, while cards are shown.
    pub fn pane_card(&self, node: NodeId) -> Option<PaneCard> {
        self.0.pane_cards.borrow().get(&node).cloned()
    }

    /// Note which groups in view are immutable.
    pub fn set_locked(&self, locked: Vec<NodeId>) {
        *self.0.locked.borrow_mut() = locked;
    }

    /// Whether the group `node` is immutable.
    pub fn is_locked(&self, node: NodeId) -> bool {
        self.0.locked.borrow().contains(&node)
    }

    /// The immutable group drawn at `at`, if one is.
    pub fn locked_at(&self, at: Point<Pixels>) -> Option<NodeId> {
        let bounds = self.0.bounds.borrow();
        self.0
            .locked
            .borrow()
            .iter()
            .copied()
            .find(|node| bounds.get(node).is_some_and(|drawn| drawn.contains(&at)))
    }
}
