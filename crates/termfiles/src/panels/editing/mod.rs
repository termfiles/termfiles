//! Editing the window's panes and groups on screen
//! (`workspace::ToggleEditMode`).
//!
//! While the window is being edited, each group shown is drawn a little
//! darker, with rows of icon buttons over it: choosing it, its name and
//! icon (and a way to hide it), trading places with the group beside it,
//! its size, and for the tab it shows, moving it into the group beside,
//! splitting, floating and closing it. One bar over the top of the window
//! acts on the groups chosen ([`super::selection`]) and stops editing, as
//! Esc does (see [`super::dragging::escape_lets_go`]).
//!
//! Every control is an action, as a title-bar button is, since the dock's
//! renderer draws the buttons and has no handle on the workspace. So each
//! can be bound to a key too, and run from the palette or `termfiles msg`,
//! on the group or pane with the keyboard. The renderer learns what each
//! group's controls offer from [`super::dock_shared::DockShared`], which
//! the workspace fills as it is drawn, ahead of the dock
//! ([`Workspace::show_edit_controls`]).
//!
//! This is the mode and what each group offers; [`arranging`] is what the
//! controls do to the groups and panes, and [`controls`] draws them.
//!
//! "Beside" is where the groups were drawn: the nearest group in that
//! direction that overlaps this one across it.

mod arranging;
mod controls;

use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{App, Axis, Bounds, Context, EntityId, Pixels, SharedString, div, px};
use gpui_kit::component::dock::NodeId;

use crate::settings::Settings;

use super::docking::{active_panel_of, tab_groups};
use super::workspace::Workspace;

pub(super) use controls::edit_controls;
use controls::selection_bar;

/// How far apart two groups' edges may be and still count as side by side:
/// the frames meet, but rounding can leave them a fraction apart.
const TOUCHING: f32 = 2.0;

/// The priority the controls over each group are drawn at: deferred, to
/// paint after the whole card and its corner notches.
pub(super) const CONTROLS_PRIORITY: usize = 1;

/// `element`, drawn over the controls over the groups: for what is drawn
/// over the window (a floating pane, the notice, the palette, a dialog),
/// which would otherwise be dimmed by them and lose its clicks to them.
/// Under the kit's own popups and tooltips, which are drawn at 100 and up.
pub(super) fn over_edit_controls(element: impl IntoElement) -> gpui::Deferred {
    gpui::deferred(element).with_priority(CONTROLS_PRIORITY + 1)
}

/// A way from a group to the one beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub(super) const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    /// How far `to` is from `from` this way, and how much of them overlaps
    /// across it; `None` when `to` is not this way of `from`, or does not
    /// overlap it across.
    fn measure(self, from: Bounds<Pixels>, to: Bounds<Pixels>) -> Option<(f32, f32)> {
        let f = |pixels: Pixels| f32::from(pixels);
        let (gap, overlap) = match self {
            Self::Left => (
                f(from.left()) - f(to.right()),
                f(from.bottom().min(to.bottom())) - f(from.top().max(to.top())),
            ),
            Self::Right => (
                f(to.left()) - f(from.right()),
                f(from.bottom().min(to.bottom())) - f(from.top().max(to.top())),
            ),
            Self::Up => (
                f(from.top()) - f(to.bottom()),
                f(from.right().min(to.right())) - f(from.left().max(to.left())),
            ),
            Self::Down => (
                f(to.top()) - f(from.bottom()),
                f(from.right().min(to.right())) - f(from.left().max(to.left())),
            ),
        };
        (gap >= -TOUCHING && overlap > 0.0).then_some((gap, overlap))
    }
}

/// What a group's controls offer, as the workspace sees it now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GroupEdit {
    pub(super) name: Option<SharedString>,
    pub(super) icon: Option<SharedString>,
    pub(super) immutable: bool,
    /// The tab it shows, and its title; `None` for a kept group with none.
    pub(super) pane: Option<(EntityId, SharedString)>,
    /// Whether that tab can be split (see `Sends::can_split`).
    pub(super) can_split: bool,
    /// Whether there is a group beside it, each way of [`Direction::ALL`].
    pub(super) beside: [bool; 4],
    /// Whether it can be resized across, then along, the window.
    pub(super) resizable: [bool; 2],
    /// Where it is in the order the groups were chosen, to act on together
    /// (see [`super::selection`]); `None` when it is not chosen.
    pub(super) chosen: Option<usize>,
}

/// The window being edited, with what lasts only as long as that: so
/// leaving the mode lets go of it all.
#[derive(Debug, Default)]
pub(super) struct Editing {
    /// The groups chosen, in the order they were chosen. See
    /// [`super::selection`].
    pub(super) selected: Vec<NodeId>,
}

impl Workspace {
    pub(super) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Start editing the window's panes and groups, or stop.
    pub(super) fn toggle_edit_mode(&mut self, cx: &mut Context<Self>) {
        self.editing = match self.editing {
            Some(_) => None,
            None => Some(Editing::default()),
        };
        cx.notify();
    }

    /// Stop editing, as Esc asks, if the window is being edited and nothing
    /// is open over it: the palette or a dialog takes its own Esc. Whether
    /// it stopped.
    pub(super) fn leave_edit_mode(&mut self, cx: &mut Context<Self>) -> bool {
        let over = self.palette.is_some()
            || self.compress_dialog.is_some()
            || self.settling.is_some()
            || self.asking_password.is_some();
        if !self.is_editing() || over {
            return false;
        }
        self.editing = None;
        cx.notify();
        true
    }

    /// Tell the dock's renderer what each group's controls offer while the
    /// window is being edited, and to draw none while it is not. Done as
    /// the workspace is drawn, ahead of the dock.
    pub(super) fn show_edit_controls(&self, cx: &App) {
        let controls = self.is_editing().then(|| {
            let chosen = self.selection(cx);
            tab_groups(self.dock.read(cx))
                .into_iter()
                .filter(|node| !self.groups.is_hidden(*node))
                .map(|node| {
                    let mut edit = self.group_edit(node, cx);
                    edit.chosen = chosen.iter().position(|each| *each == node);
                    (node, edit)
                })
                .collect::<HashMap<_, _>>()
        });
        self.dock_shared.set_editing(controls);
    }

    /// The bar for the groups chosen, centered over the top of the dock,
    /// while the window is being edited.
    pub(super) fn render_edit_bar(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if !self.is_editing() {
            return None;
        }
        let bar = selection_bar(&self.selection_edit(cx), &Settings::get(cx).theme);
        Some(
            div()
                .absolute()
                .top(px(8.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(bar),
        )
    }

    fn group_edit(&self, node: NodeId, cx: &App) -> GroupEdit {
        let info = self.groups.at(node);
        let pane = active_panel_of(self.dock.read(cx), node)
            .and_then(|panel| self.docked_panel(panel, cx))
            .filter(|panel| !panel.is_empty());
        GroupEdit {
            name: info.and_then(|group| group.name.clone()),
            icon: info.and_then(|group| group.icon.clone()),
            immutable: self.is_immutable(node),
            can_split: pane
                .as_ref()
                .is_some_and(|panel| self.can_split(panel.id())),
            pane: pane.map(|panel| (panel.id(), panel.floating_title(cx).into())),
            beside: Direction::ALL.map(|toward| self.beside(node, toward, cx).is_some()),
            resizable: [Axis::Horizontal, Axis::Vertical]
                .map(|axis| self.slot_along(node, axis, cx).is_some()),
            chosen: None,
        }
    }

    /// The group shown beside `node`, `toward` that way: the nearest one
    /// that overlaps it across, the one overlapping most of those as near.
    pub(super) fn beside(&self, node: NodeId, toward: Direction, cx: &App) -> Option<NodeId> {
        let from = self.dock_shared.bounds(node)?;
        tab_groups(self.dock.read(cx))
            .into_iter()
            .filter(|other| *other != node && !self.groups.is_hidden(*other))
            .filter_map(|other| {
                let (gap, overlap) = toward.measure(from, self.dock_shared.bounds(other)?)?;
                Some((other, gap, overlap))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)))
            .map(|(other, ..)| other)
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    #[test]
    fn beside_is_the_nearest_group_overlapping_across() {
        let at = |x, y, w, h| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)));
        let left = at(0.0, 0.0, 100.0, 200.0);
        let right_top = at(100.0, 0.0, 100.0, 100.0);
        let right_bottom = at(100.0, 100.0, 100.0, 100.0);
        assert!(Direction::Right.measure(left, right_top).is_some());
        assert!(Direction::Left.measure(right_top, left).is_some());
        assert!(Direction::Down.measure(right_top, right_bottom).is_some());
        assert!(Direction::Up.measure(right_top, right_bottom).is_none());
        assert!(
            Direction::Down.measure(left, right_bottom).is_none(),
            "beside it, not below"
        );
    }
}
