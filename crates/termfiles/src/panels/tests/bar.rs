//! The bar along the window's bottom: a button for each group with an
//! icon, at the end of the bar its group is on, hiding and showing it.

use super::*;

/// A group with an icon at each side, and one between them with none; the
/// right one starts hidden, with no name: its button is what shows it.
const SIDES: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "25%", name = "files_side", icon = "folder", tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/" } }] },
      { size = "25%", icon = "square-terminal", hidden = true, tabs = [{ terminal = { shell = "@cat@" } }] },
    ]
"#;

/// The groups with an icon, as the workspace has them: node and hidden.
fn with_icons(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(NodeId, String, bool)> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .groups
            .iter()
            .filter_map(|group| Some((group.node, group.icon.as_ref()?.to_string(), group.hidden)))
            .collect()
    })
}

/// Where the button of the group `node` is drawn.
fn button(node: NodeId, cx: &mut VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(format!("bar-{node:?}").leak())
}

#[gpui::test]
fn each_group_with_an_icon_has_a_button_on_its_side(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDES);
    let groups = with_icons(&workspace, cx);
    assert_eq!(groups.len(), 2, "only those with an icon: {groups:?}");
    let (left, right) = (groups[0].0, groups[1].0);
    assert!(groups[1].2, "the right one starts hidden");
    let width = cx.update(|window, _| f32::from(window.viewport_size().width));
    let at = |node, cx: &mut VisualTestContext| {
        f32::from(button(node, cx).expect("its button").center().x)
    };
    assert!(at(left, cx) < width / 2.0, "the left group's at the left");
    assert!(
        at(right, cx) > width / 2.0,
        "the right group's at the right"
    );

    // Its button shows the hidden group, and hides it again.
    let center = button(right, cx).unwrap().center();
    cx.simulate_click(center, Modifiers::none());
    cx.run_until_parked();
    assert!(!with_icons(&workspace, cx)[1].2, "shown");
    let center = button(right, cx).unwrap().center();
    cx.simulate_click(center, Modifiers::none());
    cx.run_until_parked();
    assert!(with_icons(&workspace, cx)[1].2, "hidden again");
    assert!(button(right, cx).is_some(), "its button stays");
}

/// A layout with no icon has no bar.
#[gpui::test]
fn no_icon_no_bar(cx: &mut TestAppContext) {
    let layout = r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/" } }]
    "#;
    let (workspace, _, cx) = workspace_from(cx, layout);
    let drawn = cx.update(|_, cx| workspace.read(cx).render_bar_shown(cx));
    assert!(!drawn);
}
