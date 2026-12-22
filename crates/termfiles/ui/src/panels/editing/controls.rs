//! Drawing the edit controls: the strips of icon buttons over each group,
//! and the one bar over the window for the groups chosen. Every button is
//! a [`Control`], which names and describes itself in a tooltip.

use gpui::prelude::*;
use gpui::{Action, EntityId, FontWeight, MouseButton, SharedString, div, px, rgb, rgba, svg};
use gpui_kit::base::Disableable as _;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::NodeId;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};

use crate::actions::workspace::{
    ChangeBarIcon, ClearGroupSelection, ClosePanel, CloseSelectedGroups, CombineSelectedGroups,
    EqualizeSelectedGroups, FloatPanel, HeightenGroup, HideGroup, HideSelectedGroups,
    MergeSelectedGroups, MovePaneDown, MovePaneLeft, MovePaneRight, MovePaneUp, NarrowGroup,
    RenameGroup, SeparateCombinedTab, ShortenGroup, SplitPane, SwapGroupDown, SwapGroupLeft,
    SwapGroupRight, SwapGroupUp, SwapSelectedGroups, ToggleEditMode, ToggleGroupSelection,
    ToggleSelectedImmutable, WidenGroup,
};
use crate::settings::Theme;

use super::super::bar::icon_path;
use super::super::selection::SelectionEdit;
use super::{Direction, GroupEdit};

impl Direction {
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

/// Every icon the controls draw, for a test to find each among the assets.
#[cfg(test)]
const CONTROL_ICONS: &[&str] = &[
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
    "combine",
    "ungroup",
    "lock",
    "lock-open",
    "circle-x",
    "list-x",
    "check",
];

/// One button of the edit controls: its icon, the name and the
/// description its tooltip shows, whether it can be used now, and the
/// action it runs, if it has one now.
struct Control {
    /// What the tests find it by.
    what: String,
    icon: &'static str,
    name: SharedString,
    about: SharedString,
    on: bool,
    action: Option<Box<dyn Action>>,
}

impl Control {
    fn new(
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
            action: Some(action),
        }
    }

    /// A button with nothing to run now, greyed.
    fn idle(
        what: impl Into<String>,
        icon: &'static str,
        name: impl Into<SharedString>,
        about: impl Into<SharedString>,
    ) -> Self {
        Self {
            what: what.into(),
            icon,
            name: name.into(),
            about: about.into(),
            on: false,
            action: None,
        }
    }

    /// The button running `action`, and so not greyed.
    fn runs(self, action: Box<dyn Action>) -> Self {
        Self {
            on: true,
            action: Some(action),
            ..self
        }
    }

    /// The button, `selected` drawn lit. The tests find it as
    /// `edit-{what}`, followed by the group it is for, if any.
    ///
    /// Its tooltip is the wrapper's, not the button's: the kit's button
    /// takes only a line of text, and the tooltip here is the name over the
    /// description, with the key bound to the action, if one is. A greyed
    /// button shows it too, saying what it would do.
    fn button(self, of: Option<NodeId>, selected: bool) -> impl IntoElement {
        let id = match of {
            Some(node) => format!("edit-{} {node:?}", self.what),
            None => format!("edit-{}", self.what),
        };
        let action = self.action;
        let (name, about) = (self.name, self.about);
        let tip_action = action.as_ref().map(|action| action.boxed_clone());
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
                if let Some(action) = &action {
                    window.dispatch_action(action.boxed_clone(), cx);
                }
            });
        div()
            .id(SharedString::from(format!("{id} tip")))
            .tooltip(move |window, cx| {
                let (name, about) = (name.clone(), about.clone());
                let tip = Tooltip::element(move |_, _| {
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
                });
                match &tip_action {
                    Some(action) => tip.action(action.as_ref(), None),
                    None => tip,
                }
                .build(window, cx)
            })
            .child(button)
    }
}

/// A strip for buttons that go together: a pill of the pane's color.
fn strip(theme: &Theme) -> gpui::Div {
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

/// The buttons for the group itself: choosing it, naming it, its icon,
/// hiding it, and taking the combined tab it is in apart.
fn group_controls(node: NodeId, edit: &GroupEdit) -> Vec<Control> {
    let selected = edit.chosen.is_some();
    let mutable = !edit.immutable;
    let separate = edit.in_combined.then(|| {
        Control::new(
            "separate",
            "ungroup",
            "Separate combined tab",
            "Take the combined tab the group is in apart: its groups go where the tab \
             was, or beside the other tabs of its group.",
            mutable,
            Box::new(SeparateCombinedTab(node.into())),
        )
    });
    let mut controls = vec![
        if selected {
            Control::new(
                "select",
                "square-check",
                "Chosen",
                "Deselect the group. A click on the group, off its buttons, does too.",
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
    ];
    controls.extend(separate);
    controls
}

/// The buttons trading places with the group beside, each way.
fn swap_controls(node: NodeId, edit: &GroupEdit) -> Vec<Control> {
    let mutable = !edit.immutable;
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
        .collect()
}

/// The buttons making the group wider, narrower, taller and shorter.
fn size_controls(node: NodeId, edit: &GroupEdit) -> Vec<Control> {
    let [across, along] = edit.resizable;
    let step = "a tenth of its split at a time";
    vec![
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
    ]
}

/// The buttons for the tab the group shows: moving it into the group
/// beside, splitting, floating and closing it; none for a kept group
/// showing nothing.
fn pane_controls(edit: &GroupEdit) -> Option<Vec<Control>> {
    let mutable = !edit.immutable;
    edit.pane.clone().map(|(panel, title)| {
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
                     in the feeds."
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
        controls
    })
}

/// Over the buttons: where the group is in the order chosen, its name and
/// icon, and a lock if it is immutable; `None` for a group with none of
/// them.
fn group_label(node: NodeId, edit: &GroupEdit, theme: &Theme) -> Option<gpui::Div> {
    let selected = edit.chosen.is_some();
    let shown = selected || edit.name.is_some() || edit.icon.is_some() || edit.immutable;
    shown.then(|| {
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
                        .bg(rgb(theme.accent))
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
    })
}

/// What is drawn over the group `node` while the window is being edited:
/// the group a little darker, and over it rows of icon buttons offering
/// what `edit` says, each naming and describing what it does when the
/// pointer rests on it. A chosen group is drawn in the accent color
/// instead, outlined in it and numbered in the order chosen, so which are
/// chosen shows at a glance; a click on the group, off its buttons,
/// chooses it or deselects it. What is done to the groups chosen is in
/// one bar over the window ([`selection_bar`]).
pub fn edit_controls(node: NodeId, edit: &GroupEdit, theme: &Theme) -> impl IntoElement {
    let selected = edit.chosen.is_some();
    // The group's buttons, in a strip.
    let buttons = |controls: Vec<Control>| {
        controls.into_iter().fold(strip(theme), |pill, control| {
            let lit = control.what == "select" && selected;
            pill.child(control.button(Some(node), lit))
        })
    };
    let group = buttons(group_controls(node, edit));
    let swap = buttons(swap_controls(node, edit));
    let size = buttons(size_controls(node, edit));
    let pane = pane_controls(edit).map(buttons);
    let label = group_label(node, edit, theme);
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
    let accent = theme.accent;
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

/// The one bar over the window, at its top, while it is being edited: what
/// is done to the groups chosen, how many are, and a button to stop
/// editing. Its buttons are found by the tests as `edit-{what}`.
pub fn selection_bar(chosen: &SelectionEdit, theme: &Theme) -> impl IntoElement + use<> {
    let lock = if chosen.all_immutable {
        Control::new(
            "lock-chosen",
            "lock-open",
            "Unlock chosen",
            "Make the groups chosen mutable again.",
            true,
            Box::new(ToggleSelectedImmutable),
        )
    } else {
        Control::new(
            "lock-chosen",
            "lock",
            "Lock chosen",
            "Make the groups chosen immutable: their tabs and buttons stay as they are.",
            chosen.count > 0,
            Box::new(ToggleSelectedImmutable),
        )
    };
    let merge = Control::idle(
        "merge",
        "merge",
        "Merge chosen",
        "Move every tab of the groups chosen into the one chosen first, numbered 1; the \
         groups emptied go.",
    );
    // Into the one chosen first, once there is another.
    let merge = match chosen.first.filter(|_| chosen.count >= 2) {
        Some(first) => merge.runs(Box::new(MergeSelectedGroups(first.into()))),
        None => merge,
    };
    let controls = vec![
        Control::new(
            "equalize",
            "equal",
            "Equalize chosen",
            "In each split, the places holding a chosen group share their room out evenly.",
            chosen.can_equalize,
            Box::new(EqualizeSelectedGroups),
        ),
        Control::new(
            "swap-chosen",
            "arrow-left-right",
            "Swap chosen",
            "Trade the places of the two groups chosen, wherever they are.",
            chosen.count == 2,
            Box::new(SwapSelectedGroups),
        ),
        merge,
        Control::new(
            "combine",
            "combine",
            "Combine chosen",
            "Put the groups chosen together into one tab, arranged as they are, where the \
             first of them is.",
            chosen.can_combine,
            Box::new(CombineSelectedGroups),
        ),
        Control::new(
            "hide-chosen",
            "eye-off",
            "Hide chosen",
            "Hide the groups chosen that a button or a key can show again.",
            chosen.any_hideable,
            Box::new(HideSelectedGroups),
        ),
        lock,
        Control::new(
            "close-chosen",
            "circle-x",
            "Close chosen…",
            "Close every pane in the groups chosen, asked first.",
            chosen.count > 0 && !chosen.all_immutable,
            Box::new(CloseSelectedGroups),
        ),
        Control::new(
            "clear-chosen",
            "list-x",
            "Deselect chosen",
            "Deselect every group chosen.",
            chosen.count > 0,
            Box::new(ClearGroupSelection),
        ),
    ];
    let said = match chosen.count {
        0 => "Click groups to choose them".to_string(),
        count => format!("{count} chosen"),
    };
    let done = Control::new(
        "done",
        "check",
        "Done",
        "Stop editing the window. Esc does too.",
        true,
        Box::new(ToggleEditMode),
    );
    div()
        .debug_selector(|| "edit-bar".to_string())
        .flex()
        .items_center()
        .gap(px(6.0))
        // Its own clicks, off its buttons too: not the group's under it.
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            controls
                .into_iter()
                .fold(strip(theme), |pill, control| {
                    pill.child(control.button(None, false))
                })
                .child(
                    div()
                        .debug_selector(|| "edit-chosen-count".to_string())
                        .px(px(6.0))
                        .text_xs()
                        .text_color(rgb(if chosen.count > 0 {
                            theme.accent
                        } else {
                            theme.title_text
                        }))
                        .child(said),
                ),
        )
        .child(strip(theme).child(done.button(None, false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_icon_is_among_the_assets() {
        for icon in CONTROL_ICONS {
            assert!(
                crate::panels::bar::is_icon(icon),
                "{icon} is not one of the assets"
            );
        }
    }
}
