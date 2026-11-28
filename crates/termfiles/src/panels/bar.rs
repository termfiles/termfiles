//! The bar along the window's bottom, as Zed has: a button for each tab
//! group whose layout gives it an `icon`, which hides the group and shows
//! it again, as `workspace::ToggleGroup` does. A button is lit while its
//! group is shown; one whose group hides itself while empty (`hide-empty`)
//! is off while there is nothing in it to show.
//!
//! A group in the window's left half has its button at the bar's left, one
//! in the right half at its right, in the order the dock has them. Which
//! half is read from the dock's tree, not from where the group is drawn, so
//! a hidden group, drawn nowhere, keeps its side: it is the first split of
//! groups side by side on the way down to it that says, by which of its
//! halves the group is in. A group in the middle one of an odd number, or
//! in no such split, is the left's.
//!
//! The bar is drawn only while a group has a button.

use gpui::prelude::*;
use gpui::{AssetSource as _, Axis, Context, SharedString, Window, div, px, rgb};
use gpui_kit::base::{Disableable as _, Selectable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{DockPlacement, NodeId, PaneNode, PaneRef};
use gpui_kit::component::{Icon, Sizable as _};

use crate::settings::Settings;

use super::groups::GroupInfo;
use super::workspace::Workspace;

/// Whether Lucide (as gpui-kit embeds it) has an icon of `name`.
pub(crate) fn is_icon(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && gpui_kit::assets::AllAssets
            .load(&icon_path(name))
            .is_ok_and(|found| found.is_some())
}

/// Where the icon `name` is among the assets.
fn icon_path(name: &str) -> String {
    format!("icons/{name}.svg")
}

/// Which end of the bar a group's button is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Left,
    Right,
}

/// Which end `node`'s button goes at, from where it is under `root` (see
/// the module).
pub(super) fn end_of(root: &PaneNode, node: NodeId) -> End {
    let mut at = root;
    loop {
        let PaneRef::Split { axis, children, .. } = at.kind() else {
            return End::Left;
        };
        let Some(ix) = children.iter().position(|child| contains(child, node)) else {
            return End::Left;
        };
        if axis == Axis::Horizontal {
            let half = children.len() / 2;
            if children.len() % 2 == 0 || ix != half {
                return if ix < half { End::Left } else { End::Right };
            }
        }
        at = &children[ix];
    }
}

/// Whether `node` is `under` or in it.
fn contains(under: &PaneNode, node: NodeId) -> bool {
    under.id() == node
        || match under.kind() {
            PaneRef::Split { children, .. } => children.iter().any(|child| contains(child, node)),
            PaneRef::Tabs { .. } => false,
        }
}

/// A group's button, as the bar draws it.
struct Shown {
    node: NodeId,
    icon: SharedString,
    /// What the tooltip calls it: its name, or else its icon's.
    label: SharedString,
    hidden: bool,
    /// Nothing in it to show (an empty `hide-empty` group).
    off: bool,
    end: End,
}

impl Workspace {
    /// Hide `group`, or show it, as its key or its button asks; a group that
    /// hides itself while empty is not shown while it is.
    pub(super) fn toggle_group_info(
        &mut self,
        group: &GroupInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if group.hidden && group.hide_empty && self.holds_only_empty(group.node, cx) {
            return;
        }
        self.set_group_hidden(group.node, !group.hidden, window, cx);
    }

    /// The groups with a button, as the bar shows them now: those the dock
    /// still has.
    fn bar_buttons(&self, cx: &gpui::App) -> Vec<Shown> {
        let dock = self.dock.read(cx);
        let Some(tree) = dock.layout(DockPlacement::Center) else {
            return Vec::new();
        };
        self.groups
            .iter()
            .filter(|group| self.group_contents(group.node, cx).is_some())
            .filter_map(|group| {
                let icon = group.icon.clone()?;
                Some(Shown {
                    node: group.node,
                    label: group.name.clone().unwrap_or_else(|| icon.clone()),
                    icon,
                    hidden: group.hidden,
                    off: group.hidden && group.hide_empty && self.holds_only_empty(group.node, cx),
                    end: end_of(tree.root(), group.node),
                })
            })
            .collect()
    }

    /// Whether the bar is drawn now.
    #[cfg(test)]
    pub(super) fn render_bar_shown(&self, cx: &gpui::App) -> bool {
        !self.bar_buttons(cx).is_empty()
    }

    /// The bar, while a group has a button.
    pub(super) fn render_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let buttons = self.bar_buttons(cx);
        if buttons.is_empty() {
            return None;
        }
        let (border, background) = {
            let theme = &Settings::get(cx).theme;
            (theme.pane_border, theme.title_background)
        };
        let side = |end: End, cx: &mut Context<Self>| {
            buttons.iter().filter(|shown| shown.end == end).fold(
                div().flex().flex_row().gap(px(2.0)).items_center(),
                |row, shown| {
                    let node = shown.node;
                    let tooltip = if shown.hidden {
                        format!("Show {}", shown.label)
                    } else {
                        format!("Hide {}", shown.label)
                    };
                    row.child(
                        Button::new(SharedString::from(format!("bar-group-{node:?}")))
                            .icon(Icon::default().path(icon_path(&shown.icon)))
                            .ghost()
                            .small()
                            .selected(!shown.hidden)
                            .disabled(shown.off)
                            .tooltip(tooltip)
                            .debug_selector(move || format!("bar-{node:?}"))
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                let group = workspace
                                    .groups
                                    .iter()
                                    .find(|group| group.node == node)
                                    .cloned();
                                if let Some(group) = group {
                                    workspace.toggle_group_info(&group, window, cx);
                                }
                            })),
                    )
                },
            )
        };
        let left = side(End::Left, cx);
        let right = side(End::Right, cx);
        Some(
            div()
                .id("bar")
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(30.0))
                .px(px(6.0))
                .border_t_1()
                .border_color(rgb(border))
                .bg(rgb(background))
                .child(left)
                .child(right),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lucide_names_are_icons_and_others_are_not() {
        assert!(is_icon("square-terminal"));
        assert!(is_icon("bot"), "beyond the kit's own 101");
        assert!(!is_icon("no-such-icon"));
        assert!(!is_icon("../square-terminal"));
        assert!(!is_icon(""));
    }
}
