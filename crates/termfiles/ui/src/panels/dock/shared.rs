//! What the workspace and the dock's renderer share, since the dock keeps
//! where it drew each node to itself and the renderer has no handle on the
//! workspace: [`DockShared`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Pixels, Point};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{InsertTarget, NodeId, PanelId};

use super::super::editing::GroupEdit;
use super::super::pane_cards::PaneCard;

/// A tab being dragged.
pub struct TabDrag {
    /// The groups of the dock it is in.
    pub home: Vec<NodeId>,
    /// The groups in it, when it is a combined tab.
    pub within: Vec<NodeId>,
}

/// Where the pane of the group `node`, drawn `over`, shows a drop would go.
#[derive(Clone, Copy)]
struct ShownDrop {
    node: NodeId,
    over: Bounds<Pixels>,
    placement: Option<Placement>,
}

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
    /// The tab being dragged, while one is.
    drag: RefCell<Option<TabDrag>>,
    /// Where the pane of a group shows that a dragged tab would go, as last
    /// drawn.
    shown_drop: Cell<Option<ShownDrop>>,
    /// The drop of a tab on the tabs of another dock's group, until the
    /// workspace makes it.
    landed: Cell<Option<(PanelId, InsertTarget)>>,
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

    /// Note the tab being dragged; `None` once none is.
    pub fn set_drag(&self, drag: Option<TabDrag>) {
        if drag.is_none() {
            self.0.shown_drop.set(None);
        }
        *self.0.drag.borrow_mut() = drag;
    }

    /// Whether the group `node` takes the drag under way: not one in the
    /// combined tab being dragged, which does not go into itself.
    pub fn takes_drag(&self, node: NodeId) -> bool {
        let drag = self.0.drag.borrow();
        { drag.as_ref() }.is_none_or(|drag| !drag.within.contains(&node))
    }

    /// Whether the group `node` is in another dock than the tab being dragged,
    /// which the dock then takes no drop of (gpui-base 0.7.3).
    pub fn is_crossing(&self, node: NodeId) -> bool {
        let drag = self.0.drag.borrow();
        { drag.as_ref() }.is_some_and(|drag| !drag.home.contains(&node))
    }

    /// Note where the group `node` shows a dragged tab would go; `None` as it
    /// is drawn anew, showing nothing yet.
    pub fn show_drop(&self, node: NodeId, shown: Option<(Bounds<Pixels>, Option<Placement>)>) {
        if let Some((over, placement)) = shown {
            self.0.shown_drop.set(Some(ShownDrop {
                node,
                over,
                placement,
            }));
        } else if self
            .0
            .shown_drop
            .get()
            .is_some_and(|shown| shown.node == node)
        {
            self.0.shown_drop.set(None);
        }
    }

    /// Where a tab let go at `at` was shown to go, and on which side of the
    /// group there, if it was over the pane of one.
    pub fn shown_drop(&self, at: Point<Pixels>) -> Option<(NodeId, Option<Placement>)> {
        let shown = self.0.shown_drop.get()?;
        (shown.over.contains(&at)).then_some((shown.node, shown.placement))
    }

    /// A tab was dropped on the tabs of a group of another dock.
    pub fn land(&self, panel: PanelId, target: InsertTarget) {
        self.0.landed.set(Some((panel, target)));
    }

    /// That drop, once.
    pub fn take_landed(&self) -> Option<(PanelId, InsertTarget)> {
        self.0.landed.take()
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
