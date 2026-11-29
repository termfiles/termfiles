//! Immutable groups: what would change what a layout saves of one is
//! refused (a tab closed, opened beside, floated, dragged out or in, its
//! icon), hiding it still works, its lock makes it mutable again, and a
//! terminal in it whose shell ends starts another in place.

use super::file_drops::notice;
use super::*;
use crate::actions::workspace::{
    ChangeBarIcon, ClosePanel, FloatPanel, NewFilesTab, ToggleGroup, ToggleImmutable,
    ToggleImmutableGroup,
};

/// A file pane in an immutable group with a button in the bar, named
/// "side", beside a terminal.
const LOCKED: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { name = "side", icon = "folder", immutable = true, tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ terminal = { shell = "@cat@" } }] },
    ]
"#;

/// The node of the immutable group, and its panel.
fn the_locked(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (NodeId, EntityId) {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = workspace
            .groups
            .iter()
            .find(|group| group.immutable)
            .expect("an immutable group")
            .node;
        let panel = workspace.group_contents(node, cx).unwrap()[0];
        let id = workspace
            .dock
            .read(cx)
            .panel(panel)
            .unwrap()
            .view()
            .entity_id();
        (node, id)
    })
}

/// How many tabs each group has.
fn tabs(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<usize> {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        tab_groups(workspace.dock.read(cx))
            .into_iter()
            .map(|node| {
                workspace
                    .group_contents(node, cx)
                    .map_or(0, |panels| panels.len())
            })
            .collect()
    })
}

fn refused(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    notice(workspace, cx).is_some_and(|said| said.contains("immutable"))
}

#[gpui::test]
fn an_immutable_group_keeps_its_tabs_and_its_button(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, LOCKED);
    let (node, panel) = the_locked(&workspace, cx);
    assert_eq!(tabs(&workspace, cx), [1, 1]);

    for action in [
        Box::new(ClosePanel(panel.into())) as Box<dyn gpui::Action>,
        Box::new(NewFilesTab(panel.into())),
        Box::new(FloatPanel(panel.into())),
        Box::new(ChangeBarIcon(node.into())),
    ] {
        cx.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
        cx.run_until_parked();
        assert_eq!(tabs(&workspace, cx), [1, 1], "{action:?}");
        assert!(refused(&workspace, cx), "{action:?} says why");
    }
    let palette = cx.update(|_, cx| workspace.read(cx).palette.is_some());
    assert!(!palette, "no icons offered");

    // Hiding and showing it still work.
    cx.dispatch_action(ToggleGroup {
        group: "side".into(),
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| workspace.read(cx).groups.at(node).unwrap().hidden));
    cx.dispatch_action(ToggleGroup {
        group: "side".into(),
    });
    cx.run_until_parked();

    // Mutable again, its tab can float out.
    cx.dispatch_action(ToggleImmutableGroup(node.into()));
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| workspace.read(cx).is_immutable(node)));
    cx.update(|window, cx| window.dispatch_action(Box::new(FloatPanel(panel.into())), cx));
    cx.run_until_parked();
    assert_eq!(tabs(&workspace, cx), [1], "floated out");
}

/// A tab dragged out of the immutable group, or into it, is dropped
/// nowhere.
#[gpui::test]
fn a_drag_out_of_it_or_into_it_is_refused(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, LOCKED);
    let (node, _) = the_locked(&workspace, cx);
    let (locked, other) = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let nodes = tab_groups(workspace.dock.read(cx));
        let other = *nodes.iter().find(|each| **each != node).unwrap();
        (
            workspace.drop_zones.bounds(node).expect("drawn"),
            workspace.drop_zones.bounds(other).expect("drawn"),
        )
    });
    // A tab's grab point: its group's top left, into its tab row.
    let grab =
        |bounds: gpui::Bounds<gpui::Pixels>| bounds.origin + gpui::Point::new(px(24.0), px(14.0));

    drag_and_release(cx, grab(locked), other.center(), Modifiers::none());
    assert_eq!(tabs(&workspace, cx), [1, 1], "not dragged out");
    assert!(refused(&workspace, cx));

    drag_and_release(cx, grab(other), locked.center(), Modifiers::none());
    assert_eq!(tabs(&workspace, cx), [1, 1], "not dropped in");
    assert!(refused(&workspace, cx));

    // The same drag moves the tab once the group is mutable: the drags
    // above were real ones.
    cx.dispatch_action(ToggleImmutableGroup(node.into()));
    cx.run_until_parked();
    drag_and_release(cx, grab(other), locked.center(), Modifiers::none());
    assert_eq!(tabs(&workspace, cx), [2], "dropped in");
}

/// Its title bar shows a lock in place of `+`, `⇱` and `×`; clicked, the
/// group is mutable again. The palette's command makes the group with
/// the keyboard immutable again.
#[gpui::test]
fn its_lock_makes_it_mutable_and_the_command_immutable(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, LOCKED);
    let (node, panel) = the_locked(&workspace, cx);
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let lock = cx.debug_bounds("title-lock").expect("a lock drawn");
    cx.simulate_click(lock.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(
        !cx.update(|_, cx| workspace.read(cx).is_immutable(node)),
        "mutable"
    );

    let focus = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        workspace.panel(panel, cx).unwrap().focus(cx)
    });
    cx.update(|window, cx| focus.focus(window, cx));
    cx.run_until_parked();
    cx.dispatch_action(ToggleImmutable);
    cx.run_until_parked();
    assert!(
        cx.update(|_, cx| workspace.read(cx).is_immutable(node)),
        "immutable again"
    );
}

/// A terminal in an immutable group whose shell ends starts another in
/// place: the same panel, with a new shell running.
#[gpui::test]
fn a_shell_that_ends_starts_again_in_place(cx: &mut TestAppContext) {
    // Read by hand, not by the terminal's loop: see `READ_BY_HAND`.
    super::super::terminal::READ_BY_HAND.set(true);
    let layout = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { immutable = true, tabs = [{ terminal = { shell = "@cat@" } }] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, layout);
    let terminal = terminals(&workspace, cx).remove(0);
    let before = cx.update(|_, cx| terminal.read(cx).pane.entity_id());
    cx.update(|_, cx| terminal.update(cx, |_, cx| cx.emit(super::super::terminal::TerminalExited)));
    cx.run_until_parked();
    let still = terminals(&workspace, cx);
    assert_eq!(still.len(), 1, "the tab stays");
    assert_eq!(still[0].entity_id(), terminal.entity_id(), "the same panel");
    let (after, running) = cx.update(|_, cx| {
        let pane = &terminal.read(cx).pane;
        (pane.entity_id(), pane.read(cx).is_running())
    });
    assert_ne!(after, before, "a new shell");
    assert!(running);
}
