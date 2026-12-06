//! What every pane's right-click menu ends with, a terminal's and a file
//! pane's alike: panes opened from it (linked, or a split), how it goes
//! with others (its sends, its attachments), and its group made immutable
//! or mutable.

use gpui::prelude::*;
use gpui::{App, EntityId, WeakEntity};
use gpui_kit::component::dock::PanelId;
use gpui_kit::component::menu::PopupMenu;

use crate::actions::workspace::{
    AttachTo, OpenLinkedFiles, OpenLinkedTerminal, SendMovesTo, SplitPane, ToggleImmutableGroup,
};

use super::workspace::Workspace;

/// `menu` with the items every pane's has, for `pane`, after a separator.
/// Built as the menu opens: whether a split is allowed depends on what
/// sends to the pane, and the group's lock on the group as it is, both of
/// which the workspace keeps.
pub(super) fn pane_items(
    menu: PopupMenu,
    pane: EntityId,
    workspace: &WeakEntity<Workspace>,
    cx: &App,
) -> PopupMenu {
    let workspace = workspace.upgrade();
    let workspace = workspace.as_ref().map(|workspace| workspace.read(cx));
    let can_split = workspace.is_some_and(|workspace| workspace.can_split(pane));
    let group_lock = workspace.and_then(|workspace| {
        let node = workspace.group_of(PanelId::from(pane), cx)?;
        Some((node, workspace.is_immutable(node)))
    });
    menu.separator()
        .menu(
            "Open Linked Terminal",
            Box::new(OpenLinkedTerminal(pane.into())),
        )
        .menu(
            "Open Linked File Pane",
            Box::new(OpenLinkedFiles(pane.into())),
        )
        .menu_with_disabled("Split", Box::new(SplitPane(pane.into())), !can_split)
        .separator()
        .menu("Send Moves To…", Box::new(SendMovesTo(pane.into())))
        .menu("Attach To…", Box::new(AttachTo(pane.into())))
        .when_some(group_lock, |menu, (node, immutable)| {
            menu.separator().menu(
                lock_label(immutable),
                Box::new(ToggleImmutableGroup(node.into())),
            )
        })
}

/// The menu item that makes a group the other of `immutable`.
fn lock_label(immutable: bool) -> &'static str {
    if immutable {
        "Make Group Mutable"
    } else {
        "Make Group Immutable"
    }
}
