//! What every pane's right-click menu ends with, a terminal's, a file
//! pane's and a places pane's alike: panes opened from it (linked, a
//! places pane for it, or a split), how it goes with others (its feeds, its attachments), its group zoomed in or out,
//! and made immutable or mutable, and the combined tab it is in duplicated
//! or taken apart.

use gpui::prelude::*;
use gpui::{Action, Context, EntityId, WeakEntity, Window};
use gpui_kit::component::dock::PanelId;
use gpui_kit::component::menu::PopupMenu;

use crate::actions::workspace::{
    AttachTo, DuplicateCombinedTab, FeedCursor, FeedDirectory, LinkWith, OpenLinkedFiles,
    OpenLinkedTerminal, OpenPlaces, SeparateCombinedTab, ShowAttachments, ShowFeeds, SplitPane,
    SplitPaneInTab, ToggleImmutableGroup, ToggleZoomGroup, Unlink,
};

use super::feeds::Feed;
use super::panel::PaneKind;
use super::workspace::Workspace;

/// `menu` with the items every pane's has, for `pane`, after a separator.
/// Built as the menu opens: whether a split is allowed depends on what
/// feeds the pane, and the group's lock on the group as it is, both of
/// which the workspace keeps. Feed holds what a pane of its `kind` can feed
/// (see [`PaneKind::feeds`]), and Show Feeds, which is off for a pane no feed
/// joins to another, as Show Attachments is for one no attachment does and
/// Unlink for one that is not linked.
pub fn pane_items(
    menu: PopupMenu,
    pane: EntityId,
    kind: PaneKind,
    workspace: &WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let workspace = workspace.upgrade();
    let workspace = workspace.as_ref().map(|workspace| workspace.read(cx));
    let can_split = workspace.is_some_and(|workspace| workspace.can_split(pane));
    let can_split_in_tab = workspace.is_some_and(|workspace| workspace.can_split_in_tab(pane, cx));
    let has_feeds = workspace.is_some_and(|workspace| workspace.feeds.has_any(pane));
    let linked = workspace.is_some_and(|workspace| {
        { workspace.panel(pane, cx).and_then(|pane| pane.member()) }
            .is_some_and(|member| member.link_id(cx).is_some())
    });
    let attached = workspace.is_some_and(|workspace| workspace.attachments.has_any(pane));
    let group_lock = workspace.and_then(|workspace| {
        let node = workspace.group_of(PanelId::from(pane), cx)?;
        let zoomed = workspace.is_zoomed(node, cx);
        let combined = { !workspace.around_group(node, cx).is_empty() }
            .then(|| workspace.can_duplicate(node, cx));
        Some((node, workspace.is_immutable(node, cx), zoomed, combined))
    });
    menu.separator()
        // Linked with one in no directory, they would follow nothing, and it
        // would go to no folder of a places pane's.
        .when(kind.follows(), |menu| {
            menu.menu(
                "Open Linked Terminal",
                Box::new(OpenLinkedTerminal(pane.into())),
            )
            .menu(
                "Open Linked File Pane",
                Box::new(OpenLinkedFiles(pane.into())),
            )
            .menu("Link With…", Box::new(LinkWith(pane.into())))
            .menu_with_disabled("Unlink", Box::new(Unlink(pane.into())), !linked)
            .menu("Open Places Pane", Box::new(OpenPlaces(pane.into())))
        })
        .menu_with_disabled("Split", Box::new(SplitPane(pane.into())), !can_split)
        .menu_with_disabled(
            "Split in New Tab",
            Box::new(SplitPaneInTab(pane.into())),
            !can_split_in_tab,
        )
        .separator()
        .when(Feed::ALL.iter().any(|what| kind.feeds(*what)), |menu| {
            menu.submenu("Feed", window, cx, move |menu, _window, _cx| {
                Feed::ALL
                    .into_iter()
                    .filter(|what| kind.feeds(*what))
                    .fold(menu, |menu, what| {
                        let (label, action): (_, Box<dyn Action>) = match what {
                            Feed::Dir => ("Directory To…", Box::new(FeedDirectory(pane.into()))),
                            Feed::Cursor => {
                                ("Entry Under Cursor To…", Box::new(FeedCursor(pane.into())))
                            }
                        };
                        menu.menu(label, action)
                    })
                    .menu_with_disabled("Show Feeds", Box::new(ShowFeeds(pane.into())), !has_feeds)
            })
        })
        .menu("Attach To…", Box::new(AttachTo(pane.into())))
        .menu_with_disabled(
            "Show Attachments",
            Box::new(ShowAttachments(pane.into())),
            !attached,
        )
        .when_some(group_lock, |menu, (node, immutable, zoomed, combined)| {
            menu.separator()
                .menu(
                    if zoomed { "Zoom Out" } else { "Zoom In" },
                    Box::new(ToggleZoomGroup(node.into())),
                )
                .menu(
                    lock_label(immutable),
                    Box::new(ToggleImmutableGroup(node.into())),
                )
                .when_some(combined, |menu, can_duplicate| {
                    menu.menu_with_disabled(
                        "Duplicate Combined Tab",
                        Box::new(DuplicateCombinedTab(node.into())),
                        !can_duplicate,
                    )
                    .menu_with_disabled(
                        "Separate Combined Tab",
                        Box::new(SeparateCombinedTab(node.into())),
                        immutable,
                    )
                })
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
