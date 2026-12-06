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
//! renderer draws the buttons and has no handle on the workspace. So each can
//! be bound to a key too, and run from the palette or `termfiles msg`, on
//! the group or pane with the keyboard. The renderer learns what each group's
//! controls offer from [`super::wide_drop::DropZones`], which the workspace fills as
//! it is drawn, ahead of the dock ([`Workspace::show_edit_controls`]).
//!
//! "Beside" is where the groups were drawn: the nearest group in that
//! direction that overlaps this one across it.

use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{
    Action, App, Axis, Bounds, Context, EntityId, FontWeight, Pixels, SharedString, Window, div,
    px, rgb, rgba, svg,
};
use gpui_kit::base::Disableable as _;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{DockPlacement, InsertTarget, NodeId, PaneNode, PaneRef, PanelId};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};

use crate::actions::workspace::{
    ChangeBarIcon, ClosePanel, FloatPanel, HeightenGroup, HideGroup, MovePaneDown, MovePaneLeft,
    MovePaneRight, MovePaneUp, NarrowGroup, RenameGroup, ShortenGroup, SplitPane, SwapGroupDown,
    SwapGroupLeft, SwapGroupRight, SwapGroupUp, ToggleGroupSelection, WidenGroup,
};

use crate::layout;
use crate::palette::Palette;
use crate::settings::{Settings, Theme};

use super::bar::icon_path;
use super::docking::{DropLanding, active_panel_of, insert_panel, tab_groups};
use super::panel::Panel;
use super::prompts::Pick;
use super::selection::selection_bar;
use super::shares::Shares;
use super::workspace::Workspace;

/// How much a group grows or shrinks at a time: this share of the split it
/// is in.
const STEP_SHARE: f32 = 0.1;

/// The least a slot is made by a resize.
const MIN_SLOT: Pixels = px(80.0);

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

    /// The icon for trading places with the group this way.
    fn swap_icon(self) -> &'static str {
        match self {
            Self::Left => "chevrons-left",
            Self::Right => "chevrons-right",
            Self::Up => "chevrons-up",
            Self::Down => "chevrons-down",
        }
    }

    /// The icon for moving a pane into the group this way.
    fn move_icon(self) -> &'static str {
        match self {
            Self::Left => "arrow-left",
            Self::Right => "arrow-right",
            Self::Up => "arrow-up",
            Self::Down => "arrow-down",
        }
    }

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

    fn swap_action(self, node: NodeId) -> Box<dyn Action> {
        match self {
            Self::Left => Box::new(SwapGroupLeft(node.into())),
            Self::Right => Box::new(SwapGroupRight(node.into())),
            Self::Up => Box::new(SwapGroupUp(node.into())),
            Self::Down => Box::new(SwapGroupDown(node.into())),
        }
    }

    fn move_action(self, panel: EntityId) -> Box<dyn Action> {
        match self {
            Self::Left => Box::new(MovePaneLeft(panel.into())),
            Self::Right => Box::new(MovePaneRight(panel.into())),
            Self::Up => Box::new(MovePaneUp(panel.into())),
            Self::Down => Box::new(MovePaneDown(panel.into())),
        }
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

impl Workspace {
    /// Start editing the window's panes and groups, or stop.
    pub(super) fn toggle_edit_mode(&mut self, cx: &mut Context<Self>) {
        self.editing = !self.editing;
        self.selected.clear();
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
        if !self.editing || over {
            return false;
        }
        self.editing = false;
        self.selected.clear();
        cx.notify();
        true
    }

    /// Tell the dock's renderer what each group's controls offer while the
    /// window is being edited, and to draw none while it is not. Done as
    /// the workspace is drawn, ahead of the dock.
    pub(super) fn show_edit_controls(&self, cx: &App) {
        let controls = self.editing.then(|| {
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
        self.drop_zones.set_editing(controls);
    }

    /// The bar for the groups chosen, centered over the top of the dock,
    /// while the window is being edited.
    pub(super) fn render_edit_bar(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if !self.editing {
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
        let from = self.drop_zones.bounds(node)?;
        tab_groups(self.dock.read(cx))
            .into_iter()
            .filter(|other| *other != node && !self.groups.is_hidden(*other))
            .filter_map(|other| {
                let (gap, overlap) = toward.measure(from, self.drop_zones.bounds(other)?)?;
                Some((other, gap, overlap))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)))
            .map(|(other, ..)| other)
    }

    /// The split that resizes `node` along `axis`, the nearest one round
    /// it that lays its children out that way, and which of its slots
    /// `node` is in.
    fn slot_along(&self, node: NodeId, axis: Axis, cx: &App) -> Option<(NodeId, usize)> {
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
    pub(super) fn resize_group(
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
    pub(super) fn swap_group(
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
    pub(super) fn swap_groups(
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
    pub(super) fn move_pane(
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
    pub(super) fn ask_group_name(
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
        self.palette = Some(Palette::ask_text(
            "Name for the group: letters, digits and _",
            "Name the group",
            &now,
            redraw,
            window,
            cx,
        ));
        self.pick = Some(Pick::GroupName(node));
        cx.notify();
    }

    /// The name typed for the group `node`: given it, unless it is not a
    /// group's name, or another group has it.
    pub(super) fn group_named(&mut self, node: NodeId, name: String, cx: &mut Context<Self>) {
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
    pub(super) fn hide_group(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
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
pub(super) fn resized(sizes: &[Pixels], ix: usize, grow: bool) -> Option<Vec<Pixels>> {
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

/// Every icon the controls draw, for a test to find each among the assets.
#[cfg(test)]
pub(super) const CONTROL_ICONS: &[&str] = &[
    "square",
    "square-check",
    "pencil",
    "image",
    "eye-off",
    "chevrons-left",
    "chevrons-right",
    "chevrons-up",
    "chevrons-down",
    "unfold-horizontal",
    "fold-horizontal",
    "unfold-vertical",
    "fold-vertical",
    "arrow-left",
    "arrow-right",
    "arrow-up",
    "arrow-down",
    "columns-2",
    "picture-in-picture-2",
    "x",
    "equal",
    "arrow-left-right",
    "merge",
    "lock",
    "lock-open",
    "circle-x",
    "list-x",
    "check",
];

/// One button of the edit controls: its icon, the name and the
/// description its tooltip shows, whether it can be used now, and the
/// action it runs.
pub(super) struct Control {
    /// What the tests find it by.
    what: String,
    icon: &'static str,
    name: SharedString,
    about: SharedString,
    on: bool,
    action: Box<dyn Action>,
}

impl Control {
    pub(super) fn new(
        what: impl Into<String>,
        icon: &'static str,
        name: impl Into<SharedString>,
        about: impl Into<SharedString>,
        on: bool,
        action: Box<dyn Action>,
    ) -> Self {
        Self {
            what: what.into(),
            icon,
            name: name.into(),
            about: about.into(),
            on,
            action,
        }
    }

    /// The button, `selected` drawn lit. The tests find it as
    /// `edit-{what}`, followed by the group it is for, if any.
    ///
    /// Its tooltip is the wrapper's, not the button's: the kit's button
    /// takes only a line of text, and the tooltip here is the name over the
    /// description, with the key bound to the action, if one is. A greyed
    /// button shows it too, saying what it would do.
    pub(super) fn button(self, of: Option<NodeId>, selected: bool) -> impl IntoElement {
        let id = match of {
            Some(node) => format!("edit-{} {node:?}", self.what),
            None => format!("edit-{}", self.what),
        };
        let action = self.action;
        let (name, about) = (self.name, self.about);
        let tip_action = action.boxed_clone();
        let button = Button::new(SharedString::from(id.clone()))
            .icon(Icon::default().path(icon_path(self.icon)))
            .small()
            .ghost()
            .selected(selected)
            .disabled(!self.on)
            .debug_selector({
                let id = id.clone();
                move || id.clone()
            })
            // Through the window, as a title-bar button does: dispatched
            // from inside the click, the app's form is refused.
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                window.dispatch_action(action.boxed_clone(), cx);
            });
        div()
            .id(SharedString::from(format!("{id} tip")))
            .tooltip(move |window, cx| {
                let (name, about) = (name.clone(), about.clone());
                Tooltip::element(move |_, _| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .py(px(2.0))
                        .max_w(px(280.0))
                        .child(
                            div()
                                .debug_selector({
                                    let name = name.clone();
                                    move || format!("edit-tip {name}")
                                })
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .debug_selector({
                                    let about = about.clone();
                                    move || format!("edit-tip-about {about}")
                                })
                                .text_xs()
                                .opacity(0.75)
                                .child(about.clone()),
                        )
                })
                .action(tip_action.as_ref(), None)
                .build(window, cx)
            })
            .child(button)
    }
}

/// A strip for buttons that go together: a pill of the pane's color.
pub(super) fn strip(theme: &Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(1.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme.pane_border))
        .bg(rgb(theme.pane_background))
}

/// What is drawn over the group `node` while the window is being edited:
/// the group a little darker, and over it rows of icon buttons offering
/// what `edit` says, each naming and describing what it does when the
/// pointer rests on it. A chosen group is drawn in the accent color
/// instead, outlined in it and numbered in the order chosen, so which are
/// chosen shows at a glance; a click on the group, off its buttons,
/// chooses it or lets go of it. What is done to the groups chosen is in
/// one bar over the window ([`super::selection::selection_bar`]).
pub(super) fn edit_controls(node: NodeId, edit: &GroupEdit, theme: &Theme) -> impl IntoElement {
    let selected = edit.chosen.is_some();
    let strip = |controls: Vec<Control>| {
        controls.into_iter().fold(strip(theme), |strip, control| {
            let lit = control.what == "select" && selected;
            strip.child(control.button(Some(node), lit))
        })
    };
    let mutable = !edit.immutable;

    let group = strip(vec![
        if selected {
            Control::new(
                "select",
                "square-check",
                "Chosen",
                "Let go of the group. A click on the group, off its buttons, does too.",
                true,
                Box::new(ToggleGroupSelection(node.into())),
            )
        } else {
            Control::new(
                "select",
                "square",
                "Choose",
                "Choose the group, to act on together with other groups chosen. A click on \
                 the group, off its buttons, does too.",
                true,
                Box::new(ToggleGroupSelection(node.into())),
            )
        },
        Control::new(
            "rename",
            "pencil",
            "Rename",
            "Name the group, for a key binding and a condition to find it by: letters, \
             digits and _.",
            true,
            Box::new(RenameGroup(node.into())),
        ),
        Control::new(
            "icon",
            "image",
            "Icon",
            "Choose the icon of the group's button in the bar, giving it a button if it \
             has none.",
            mutable,
            Box::new(ChangeBarIcon(node.into())),
        ),
        Control::new(
            "hide",
            "eye-off",
            "Hide",
            "Hide the group. Its button in the bar, or a key naming it, shows it again; \
             with neither, it cannot be hidden.",
            edit.icon.is_some() || edit.name.is_some(),
            Box::new(HideGroup(node.into())),
        ),
    ]);
    let swap = strip(
        Direction::ALL
            .iter()
            .zip(edit.beside)
            .map(|(toward, beside)| {
                Control::new(
                    format!("swap-{}", toward.name()),
                    toward.swap_icon(),
                    format!("Swap {}", toward.name()),
                    format!(
                        "Trade places with the group {}: tabs, name and icon go along, each \
                         place keeps its size.",
                        toward.name()
                    ),
                    beside && mutable,
                    toward.swap_action(node),
                )
            })
            .collect(),
    );
    let [across, along] = edit.resizable;
    let step = "a tenth of its split at a time";
    let size = strip(vec![
        Control::new(
            "widen",
            "unfold-horizontal",
            "Wider",
            format!("Make the group wider, by {step}, taken from the group beside it."),
            across,
            Box::new(WidenGroup(node.into())),
        ),
        Control::new(
            "narrow",
            "fold-horizontal",
            "Narrower",
            format!("Make the group narrower, by {step}, given to the group beside it."),
            across,
            Box::new(NarrowGroup(node.into())),
        ),
        Control::new(
            "heighten",
            "unfold-vertical",
            "Taller",
            format!("Make the group taller, by {step}, taken from the group above or below."),
            along,
            Box::new(HeightenGroup(node.into())),
        ),
        Control::new(
            "shorten",
            "fold-vertical",
            "Shorter",
            format!("Make the group shorter, by {step}, given to the group above or below."),
            along,
            Box::new(ShortenGroup(node.into())),
        ),
    ]);
    let pane = edit.pane.clone().map(|(panel, title)| {
        let mut controls: Vec<Control> = Direction::ALL
            .iter()
            .zip(edit.beside)
            .map(|(toward, beside)| {
                Control::new(
                    format!("move-{}", toward.name()),
                    toward.move_icon(),
                    format!("Move pane {}", toward.name()),
                    format!(
                        "Move {title}, the tab shown, into the group {}, as a tab there.",
                        toward.name()
                    ),
                    beside && mutable,
                    toward.move_action(panel),
                )
            })
            .collect();
        controls.extend([
            Control::new(
                "split",
                "columns-2",
                "Split pane",
                format!(
                    "Open another pane like {title} beside it, in its directory, in its place \
                     in the sends."
                ),
                edit.can_split,
                Box::new(SplitPane(panel.into())),
            ),
            Control::new(
                "float",
                "picture-in-picture-2",
                "Float pane",
                format!("Lift {title} out of the dock, to float over the others."),
                mutable,
                Box::new(FloatPanel(panel.into())),
            ),
            Control::new(
                "close",
                "x",
                "Close pane",
                format!("Close {title}."),
                mutable,
                Box::new(ClosePanel(panel.into())),
            ),
        ]);
        strip(controls)
    });
    // Where it is in the order chosen, the group's name and icon, and
    // whether it is immutable, over the buttons; a group with none of them
    // shows nothing there.
    let shown = selected || edit.name.is_some() || edit.icon.is_some() || edit.immutable;
    let label = shown.then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .bg(rgb(theme.pane_background))
            .text_xs()
            .text_color(rgb(theme.title_text))
            .when_some(edit.chosen, |label, ix| {
                label.child(
                    div()
                        .debug_selector(move || format!("edit-order {node:?}"))
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .bg(rgb(theme.cursor))
                        .text_color(rgb(theme.pane_background))
                        .font_weight(FontWeight::BOLD)
                        .child((ix + 1).to_string()),
                )
            })
            .when_some(edit.icon.clone(), |label, icon| {
                label.child(
                    svg()
                        .path(icon_path(&icon))
                        .size(px(12.0))
                        .text_color(rgb(theme.title_text)),
                )
            })
            .when_some(edit.name.clone(), |label, name| {
                label.child(
                    div()
                        .debug_selector(move || format!("edit-title {node:?}"))
                        .child(name),
                )
            })
            .when(edit.immutable, |label| {
                label.child(
                    svg()
                        .path(icon_path("lock"))
                        .size(px(12.0))
                        .text_color(rgb(theme.button_text)),
                )
            })
    });
    let controls = div()
        .debug_selector(move || format!("edit-card {node:?}"))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .max_w_full()
        .children(label)
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(6.0))
                .child(group)
                .child(swap)
                .child(size),
        )
        .children(pane);
    // Over the whole group, tab bar and all, taking every click: while the
    // window is edited, a group is a thing to edit, not to use.
    let accent = theme.cursor;
    div()
        .id(SharedString::from(format!("edit-over-{node:?}")))
        .debug_selector(move || format!("edit-over {node:?}"))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(theme.pane_radius))
        .cursor_pointer()
        .map(|over| {
            if selected {
                over.bg(rgba((accent << 8) | 0x40))
                    .border_2()
                    .border_color(rgb(accent))
            } else {
                over.bg(rgba(0x0000_0059))
            }
        })
        .occlude()
        .on_click(move |_, window, cx| {
            window.dispatch_action(Box::new(ToggleGroupSelection(node.into())), cx);
        })
        .child(controls)
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn every_control_icon_is_among_the_assets() {
        for icon in CONTROL_ICONS {
            assert!(
                super::super::bar::is_icon(icon),
                "{icon} is not one of the assets"
            );
        }
    }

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
