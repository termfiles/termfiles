//! The room the bar takes, from the groups along the window's bottom.
//!
//! The bar is drawn over the dock's bottom edge, not under the dock: the
//! dock keeps the window's height whether or not the bar is shown, and
//! the groups along the bottom, those the bar is drawn against, leave its
//! height empty under their cards (the dock's renderer pads them, see
//! [`super::chrome`]). Every other group keeps its height.
//!
//! The dock is never made shorter because a split that changes size has
//! gpui-base's `ResizableState` rescale every slot in proportion, which
//! would shrink a group at the window's top as much as the one by the bar.
//! Setting the slots right after the fact cannot avoid a frame drawn that
//! way: the dock scales sizes it is given to the height it had last frame,
//! and learns the new one only while that frame is drawn.

use gpui::{Axis, px};
use gpui_kit::component::dock::{DockPlacement, NodeId, PaneNode, PaneRef};

use super::workspace::Workspace;

/// The bar's height.
pub(super) const BAR_HEIGHT: f32 = 30.0;

impl Workspace {
    /// Tell the dock's renderer which nodes reach the bottom, to leave the
    /// bar's height under, while the bar is `shown`; none while it is not.
    /// Done as the workspace is drawn, ahead of the dock.
    pub(super) fn make_room_for_bar(&self, shown: bool, cx: &gpui::App) {
        let mut under = Vec::new();
        if shown && let Some(tree) = self.dock.read(cx).layout(DockPlacement::Center) {
            let hidden = |node: NodeId| self.groups.at(node).is_some_and(|group| group.hidden);
            along_bottom(tree.root(), &hidden, &mut under);
        }
        self.drop_zones.set_under_bar(under, px(BAR_HEIGHT));
    }
}

/// `node`, which reaches the bottom, and every node in it that does too:
/// a vertical split's last shown slot, and every slot of a horizontal one.
fn along_bottom(node: &PaneNode, hidden: &impl Fn(NodeId) -> bool, under: &mut Vec<NodeId>) {
    under.push(node.id());
    let PaneRef::Split { axis, children, .. } = node.kind() else {
        return;
    };
    let shown = |child: &PaneNode| {
        let mut shown = false;
        child.walk(&mut |inner| {
            shown |= matches!(inner.kind(), PaneRef::Tabs { .. }) && !hidden(inner.id());
        });
        shown
    };
    match axis {
        Axis::Vertical => {
            if let Some(bottom) = children.iter().rposition(shown) {
                along_bottom(&children[bottom], hidden, under);
            }
        }
        Axis::Horizontal => {
            for child in children {
                along_bottom(child, hidden, under);
            }
        }
    }
}
