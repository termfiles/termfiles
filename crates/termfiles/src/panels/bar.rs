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
//! A tab dropped on the bar puts its group in it, with `[bar]
//! default-icon` (see [`crate::settings::BarSettings`]); a button's
//! right-click menu changes its icon, from every one there is, or takes it
//! out of the bar. Those it has are saved with the layout, as `icon`.
//!
//! The bar is drawn while a group has a button, and while a tab is being
//! dragged, to be dropped on.

use gpui::prelude::*;
use gpui::{AssetSource as _, Axis, Context, SharedString, Window, div, px, rgb};
use gpui_kit::base::{Disableable as _, Selectable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{DockPlacement, DragPanel, NodeId, PaneNode, PaneRef, PanelId};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::{Icon, Sizable as _};

use crate::actions::workspace::{ChangeBarIcon, RemoveFromBar, ToggleImmutableGroup};
use crate::palette::{Palette, RowIcon};
use crate::settings::Settings;

use super::groups::GroupInfo;
use super::prompts::Pick;
use super::workspace::Workspace;

/// The bar's height, which the groups along the window's bottom leave
/// empty under their cards while it is shown (see [`super::bar_room`]).
pub(super) const BAR_HEIGHT: f32 = 30.0;

/// Whether Lucide (as gpui-kit embeds it) has an icon of `name`.
pub(super) fn is_icon(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && gpui_kit::assets::AllAssets
            .load(&icon_path(name))
            .is_ok_and(|found| found.is_some())
}

/// `name`, given as the key `at` of a config or layout file, checked to be
/// one of Lucide's icons.
pub(crate) fn check_icon(name: &str, at: &str) -> Result<(), String> {
    if is_icon(name) {
        return Ok(());
    }
    Err(format!(
        "`{at}`: {name:?} is not one of Lucide's icons (lucide.dev/icons names them, as \
         \"square-terminal\")"
    ))
}

/// Where the icon `name` is among the assets.
pub(super) fn icon_path(name: &str) -> String {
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
    immutable: bool,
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

    /// Put the group the tab `panel` is in into the bar, with `[bar]
    /// default-icon`, as a tab dropped on the bar does. One there already
    /// stays as it is.
    pub(super) fn add_to_bar(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        let Some(node) = self
            .dock
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(panel))
        else {
            return;
        };
        if self.is_immutable(node) {
            self.refuse_immutable(cx);
            return;
        }
        if self
            .groups
            .at(node)
            .is_some_and(|group| group.icon.is_some())
        {
            let _ = self.show_notice(Ok("Its group is in the bar already".into()), cx);
            return;
        }
        let icon = Settings::get(cx).bar.default_icon.clone();
        self.groups.set_icon(node, Some(icon.into()));
        cx.notify();
    }

    /// Ask a new icon for the button of the group `node`: every icon there
    /// is, the one it has first. A group with no button yet gets one with
    /// the icon chosen.
    pub(super) fn ask_bar_icon(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_immutable(node) {
            self.refuse_immutable(cx);
            return;
        }
        let now = self.groups.at(node).and_then(|group| group.icon.clone());
        let mut icons = all_icons();
        if let Some(now) = &now {
            icons.retain(|icon| *icon != now.as_ref());
            icons.insert(0, now.to_string());
        }
        let rows = icons
            .iter()
            .map(|icon| {
                let title = if now.as_deref() == Some(icon.as_str()) {
                    format!("{icon} (now)")
                } else {
                    icon.clone()
                };
                (title, Some(RowIcon::Svg(icon_path(icon).into())))
            })
            .collect();
        self.open_palette(
            Palette::pick_with_icons("Icon for the button", rows, window, cx),
            Some(Pick::BarIcon { node, icons }),
            cx,
        );
    }

    /// The icon chosen for the button of the group `node`.
    pub(super) fn bar_icon_picked(
        &mut self,
        node: NodeId,
        icons: &[String],
        ix: usize,
        cx: &mut Context<Self>,
    ) {
        if self.is_immutable(node) {
            self.refuse_immutable(cx);
            return;
        }
        if let Some(icon) = icons.get(ix) {
            self.groups.set_icon(node, Some(icon.clone().into()));
            cx.notify();
        }
    }

    /// Take the button of the group `node` out of the bar. A hidden group
    /// with no name is shown first: nothing else could show it again.
    pub(super) fn remove_from_bar(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.groups.at(node).cloned() else {
            return;
        };
        if group.immutable {
            self.refuse_immutable(cx);
            return;
        }
        if group.hidden && group.name.is_none() {
            self.set_group_hidden(node, false, window, cx);
        }
        self.groups.set_icon(node, None);
        cx.notify();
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
                    immutable: group.immutable,
                    end: end_of(tree.root(), group.node),
                })
            })
            .collect()
    }

    /// Whether the bar is drawn now.
    pub(super) fn bar_shown(&self, cx: &gpui::App) -> bool {
        !self.bar_buttons(cx).is_empty() || self.drag.tab.is_some()
    }

    /// The bar, drawn straight on the window's background (it has none of its own):
    /// while a group has a button, or a tab is being dragged, to be
    /// dropped on it. It lies over the dock's bottom edge, in the room the
    /// groups along the bottom leave it (see [`super::bar_room`]).
    pub(super) fn render_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let buttons = self.bar_buttons(cx);
        if buttons.is_empty() && self.drag.tab.is_none() {
            return None;
        }
        let (muted, over) = {
            let theme = &Settings::get(cx).theme;
            (theme.files_text_muted, theme.files_selection)
        };
        let side = |end: End, cx: &mut Context<Self>| {
            buttons.iter().filter(|shown| shown.end == end).fold(
                div().flex().flex_row().gap(px(2.0)).items_center(),
                |row, shown| row.child(bar_button(shown, cx)),
            )
        };
        let left = side(End::Left, cx);
        let right = side(End::Right, cx);
        let hint = buttons.is_empty().then(|| {
            div()
                .text_xs()
                .text_color(rgb(muted))
                .child("Drop a tab here to put its group in the bar")
        });
        Some(
            div()
                .id("bar")
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(px(BAR_HEIGHT))
                .px(px(6.0))
                .drag_over::<DragPanel>(move |style, _, _, _| style.bg(rgb(over)))
                .on_drop(cx.listener(|workspace, drag: &DragPanel, _window, cx| {
                    workspace.add_to_bar(drag.panel(), cx);
                }))
                .debug_selector(|| "bar".to_string())
                .child(left)
                .children(hint)
                .child(right),
        )
    }
}

/// A group's button, with its right-click menu: another icon, or out of
/// the bar.
fn bar_button(shown: &Shown, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let (node, immutable) = (shown.node, shown.immutable);
    let tooltip = if shown.hidden {
        format!("Show {}", shown.label)
    } else {
        format!("Hide {}", shown.label)
    };
    let button = Button::new(SharedString::from(format!("bar-group-{node:?}")))
        .icon(Icon::default().path(icon_path(&shown.icon)))
        .ghost()
        .small()
        .selected(!shown.hidden)
        .disabled(shown.off)
        .tooltip(tooltip)
        .debug_selector(move || format!("bar-{node:?}"))
        .on_click(cx.listener(move |workspace, _, window, cx| {
            let group = workspace.groups.at(node).cloned();
            if let Some(group) = group {
                workspace.toggle_group_info(&group, window, cx);
            }
        }));
    div()
        .id(SharedString::from(format!("bar-menu-{node:?}")))
        .child(button)
        .context_menu(move |menu, _window, _cx| {
            let lock = if immutable {
                "Make Group Mutable"
            } else {
                "Make Group Immutable"
            };
            menu.menu_with_disabled(
                "Change Icon…",
                Box::new(ChangeBarIcon(node.into())),
                immutable,
            )
            .menu_with_disabled(
                "Remove from Bar",
                Box::new(RemoveFromBar(node.into())),
                immutable,
            )
            .separator()
            .menu(lock, Box::new(ToggleImmutableGroup(node.into())))
        })
}

/// Every icon there is, by name, in order.
fn all_icons() -> Vec<String> {
    let mut icons: Vec<String> = gpui_kit::assets::AllAssets
        .list("icons/")
        .unwrap_or_default()
        .iter()
        .filter_map(|path| {
            path.strip_prefix("icons/")?
                .strip_suffix(".svg")
                .map(str::to_string)
        })
        .collect();
    icons.sort();
    icons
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
