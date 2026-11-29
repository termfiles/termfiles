//! What a pane's or a group's action acts on, given a target in place of
//! the panel a menu was used on: the pane with the keyboard, a pane the
//! layout named, the tab a named group shows, a named group; and what one
//! naming nothing there says.

use super::file_drops::notice;
use super::*;
use crate::actions::workspace::{
    ClosePanel, FloatPanel, GroupTarget, NewFilesTab, ToggleGroup, ToggleImmutableGroup,
};
use crate::panels::docking::active_panel_of;

/// A group "side" of a named file pane and a named terminal, beside a
/// file pane of no name.
const NAMED: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { name = "side", tabs = [
          { files = { dir = "/", name = "left" } },
          { terminal = { shell = "@cat@", name = "shell" } },
      ] },
      { tabs = [{ files = { dir = "/tmp" } }] },
    ]
"#;

/// Every pane open, docked or floating.
fn open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<EntityId> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .iter()
            .map(|panel| panel.id())
            .collect()
    })
}

/// The pane the layout named `name`.
fn named(workspace: &Entity<Workspace>, name: &str, cx: &mut VisualTestContext) -> EntityId {
    cx.update(|_, cx| workspace.read(cx).pane_names.panel(name))
        .expect("a pane of that name")
}

/// The group named "side", and the tab it shows.
fn side(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (NodeId, EntityId) {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = workspace.named_group("side", cx).expect("side").node;
        let shown = active_panel_of(workspace.dock.read(cx), node).expect("a tab");
        let shown = workspace.docked_panel(shown, cx).expect("a panel").id();
        (node, shown)
    })
}

/// The window built from `NAMED`, the keyboard in the file pane of no
/// name.
fn start(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (workspace, _, cx) = workspace_from(cx, NAMED);
    let other = *open(&workspace, cx).last().expect("a pane");
    focus(&workspace, other, cx);
    (workspace, cx)
}

fn focus(workspace: &Entity<Workspace>, panel: EntityId, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let panel = workspace.read(cx).panel(panel, cx).expect("open");
        panel.focus(cx).focus(window, cx);
    });
    cx.run_until_parked();
}

fn dispatch(action: impl gpui::Action, cx: &mut VisualTestContext) {
    cx.dispatch_action(action);
    cx.run_until_parked();
}

#[gpui::test]
fn a_named_pane_is_the_one_acted_on(cx: &mut TestAppContext) {
    let (workspace, cx) = start(cx);
    let shell = named(&workspace, "shell", cx);
    let before = open(&workspace, cx).len();

    dispatch(ClosePanel(PaneTarget::Named("shell".into())), cx);
    let after = open(&workspace, cx);
    assert_eq!(after.len(), before - 1);
    assert!(!after.contains(&shell), "the terminal named shell closed");

    // Gone, its name names nothing.
    dispatch(ClosePanel(PaneTarget::Named("shell".into())), cx);
    assert_eq!(
        open(&workspace, cx).len(),
        before - 1,
        "nothing more closed"
    );
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no pane is named"), "{said}");
}

#[gpui::test]
fn a_groups_shown_tab_is_the_one_acted_on(cx: &mut TestAppContext) {
    let (workspace, cx) = start(cx);
    let (_, shown) = side(&workspace, cx);
    let before = open(&workspace, cx).len();

    dispatch(ClosePanel(PaneTarget::ShownIn("side".into())), cx);
    let after = open(&workspace, cx);
    assert_eq!(after.len(), before - 1);
    assert!(!after.contains(&shown), "the tab side showed closed");

    // A hidden group shows no tab.
    dispatch(
        ToggleGroup {
            group: "side".into(),
        },
        cx,
    );
    dispatch(ClosePanel(PaneTarget::ShownIn("side".into())), cx);
    assert_eq!(
        open(&workspace, cx).len(),
        before - 1,
        "nothing more closed"
    );
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("hidden"), "{said}");

    // Opening a tab there needs none: it goes into the group, hidden too.
    let (node, _) = side(&workspace, cx);
    let count =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).tab_count(node, cx));
    let tabs = count(cx);
    dispatch(NewFilesTab(PaneTarget::ShownIn("side".into())), cx);
    assert_eq!(count(cx), tabs.map(|tabs| tabs + 1), "a tab more in side");
}

#[gpui::test]
fn with_no_target_the_pane_with_the_keyboard_is_acted_on(cx: &mut TestAppContext) {
    let (workspace, cx) = start(cx);
    let left = named(&workspace, "left", cx);
    focus(&workspace, left, cx);

    dispatch(ClosePanel(PaneTarget::Focused), cx);
    assert!(
        !open(&workspace, cx).contains(&left),
        "the focused pane closed"
    );
}

#[gpui::test]
fn a_group_is_named_or_the_keyboards(cx: &mut TestAppContext) {
    let (workspace, cx) = start(cx);
    let (node, _) = side(&workspace, cx);
    let immutable =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).is_immutable(node));

    dispatch(ToggleImmutableGroup(GroupTarget::Named("side".into())), cx);
    assert!(immutable(cx), "side by its name");

    // The keyboard in side, its group is side.
    let left = named(&workspace, "left", cx);
    focus(&workspace, left, cx);
    dispatch(ToggleImmutableGroup(GroupTarget::Focused), cx);
    assert!(!immutable(cx), "side as the keyboard's group");

    dispatch(
        ToggleImmutableGroup(GroupTarget::Named("nowhere".into())),
        cx,
    );
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no tab group is named"), "{said}");
}

/// A floating pane is in no group, for a group's action to act on.
#[gpui::test]
fn a_floating_pane_has_no_group(cx: &mut TestAppContext) {
    let (workspace, cx) = start(cx);
    let left = named(&workspace, "left", cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.float_panel(left, window, cx));
    });
    cx.run_until_parked();
    focus(&workspace, left, cx);

    dispatch(ToggleImmutableGroup(GroupTarget::Focused), cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("floats"), "{said}");
}

/// The keyboard starts on a tab a group shows: the first terminal of the
/// layout is behind another tab here, so it goes to a shown one, where the
/// window's keys and messages reach the workspace.
#[gpui::test]
fn the_keyboard_starts_on_a_shown_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, NAMED);
    let (focused, shown) = cx.update(|window, cx| {
        let workspace = workspace.read(cx);
        let focused = workspace.focused_panel(window, cx).map(|panel| panel.id());
        let shown: Vec<EntityId> = tab_groups(workspace.dock.read(cx))
            .into_iter()
            .filter_map(|node| active_panel_of(workspace.dock.read(cx), node))
            .filter_map(|panel| workspace.docked_panel(panel, cx))
            .map(|panel| panel.id())
            .collect();
        (focused, shown)
    });
    let focused = focused.expect("a pane has the keyboard");
    assert!(shown.contains(&focused), "{focused:?} is shown");

    dispatch(FloatPanel(PaneTarget::Named("left".into())), cx);
    let floats = cx.update(|_, cx| {
        let left = workspace.read(cx).pane_names.panel("left").unwrap();
        workspace.read(cx).floating_index(left).is_some()
    });
    assert!(floats, "the action reached the workspace");
}

/// A layout says which tab a group shows and which group takes the
/// keyboard; a save says so again.
#[gpui::test]
fn a_layout_chooses_the_shown_tabs_and_the_keyboards_group(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { shell = "@cat@" } }] },
          { name = "side", focus = true, tabs = [
              { files = { dir = "/" } },
              { files = { dir = "/tmp", name = "picked", shown = true } },
          ] },
        ]
        "#,
    );
    let picked = named(&workspace, "picked", cx);
    let (_, shown) = side(&workspace, cx);
    assert_eq!(shown, picked, "side shows its second tab");
    let focused = cx.update(|window, cx| {
        workspace
            .read(cx)
            .focused_panel(window, cx)
            .map(|panel| panel.id())
    });
    assert_eq!(focused, Some(picked), "the keyboard starts in side, on it");

    let root = cx
        .update(|_, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let crate::layout::Node::Split { children, .. } = root else {
        panic!("a split");
    };
    let crate::layout::Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!((group.shown, group.focus), (1, true), "saved again");
}
